"""tuxedo-bootstrap.sh (testvm/realworld: TUXEDO OS on the
A100, from the rescue stick, laid out as its tux-install.sh does the
encrypted whole-disk install: parted, LUKS2, LVM system/root ext4, rsync of
the live system, Calamares's OEM modules) and its QEMU rehearsal: the
arguments, the disk-serial checks (Kubuntu's, unchanged), and the
installer's rules as the script's own functions run them from its text:
tux-install.sh's partition names, parted and rsync words, fllclean's
/etc/fstab and /etc/crypttab to the byte (against fllclean's own printf
lines, copied here from the ISO), the users module's /etc/hosts, systemd's
EnvironmentFile= reading of /etc/default/distro, fll_locales' patch, the
stand-in for Calamares's Python API, the passphrase file's shape.  The
rehearsal's BackShot1 phase: what it stages (`backshot1 stage`'s scripts),
and bs1-luks's family D on the installer's own crypttab line (crypt_dev_
naming, two tabs, "none    luks,discard") in a fake root, against what the
rehearsal then checks on the guest (want_crypttab, want_record).  No root,
no disk: the script stops at its root check.  Only that bs1-luks run needs
bash 4 (it is skipped without one); the rest runs on bash 3.2."""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("tuxedo-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "tuxedo-bootstrap.sh"
QEMU = TESTVM / "realworld" / "tuxedo-bootstrap-qemu.sh"
KUBUNTU = TESTVM / "realworld" / "kubuntu-bootstrap.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
UUID = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0"
MAP = "crypt_dev_nvme0n1p3"

# fllclean's lines (TUXEDO-OS-202610191505.iso, /usr/sbin/fllclean, sha256
# FLLCLEAN_SHA256) that write /etc/fstab and /etc/crypttab, verbatim but for
# the redirections (to stdout here); fs is ext4, so not the btrfs branch.
FLLCLEAN_TABS = r'''
    printf "UUID=$sysid         /               $fs            defaults,noatime        0  1\n"
printf "UUID=$bootid                /boot           ext3            defaults,noatime        0  2\n"
printf "UUID=$efiid                 /boot/efi       vfat            umask=007               0  0\n"
echo ===
printf "crypt_dev_$cryptdev		UUID="$cryptid"		none    luks,discard\n"
'''
# tux-install.sh's rsync_task line, verbatim.
TUX_RSYNC = r'''rsync -aAXv / --exclude={"/dev/*","/proc/*","/sys/*","/tmp/*","/run/*","/mnt/*","/media/*","/lost+found","/boot/efi","/fll"} /mnt'''
# The image's /etc/default/distro (FLL), as systemd's EnvironmentFile= reads it.
DISTRO = '''FLL_DISTRO_CODENAME="tuxedo"
FLL_DISTRO_NAME="TUXEDO-OS"
FLL_IMAGE_DIR="tuxedo"
FLL_IMAGE_FILE="tuxedo.amd64"
FLL_IMAGE_LOCATION="$FLL_IMAGE_DIR/$FLL_IMAGE_FILE"
FLL_LIVE_USER="tux"
FLL_LIVE_USER_GROUPS="dialout dip fuse cdrom audio video plugdev users floppy netdev powerdev lpadmin scanner systemd-journal vboxusers kvm lp"
FLL_MOUNTPOINT="/fll/tuxedo"
FLL_DISTRO_MODE="$([ -d "$FLL_MOUNTPOINT" ] && echo live || echo installed)"
'''
# fll_locales' lines the patch changes, with their neighbours (the image's
# indentation: tabs).
FLL_LOCALES = '''		# update the system clock a'la /lib/udev/rules.d/85-hwclock.rules
		/sbin/hwclock --rtc=/dev/rtc0 --systz
		/sbin/hwclock --rtc=/dev/rtc0 --hctosys
	fi
#	setupcon --save-only
	setupcon --save

	udevadm trigger --property-match=ID_INPUT_KEYBOARD=1
}
'''


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name, text=TEXT):
    m = re.search(rf"^{name}=(\S+)$", text, re.M)
    assert m, f"no {name}= in tuxedo-bootstrap.sh"
    return m.group(1)


FUNCTIONS = ["die", "check_passphrase", "tux_part", "parted_args", "rsync_args", "fstab_text", "crypttab_text",
             "hosts_text", "env_file_vars", "fll_locales_patch"]


class Base(unittest.TestCase):
    def sh(self, body, stdin=None):
        script = "set -euo pipefail\n" + "".join(function(f) for f in FUNCTIONS) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, input=stdin, timeout=30)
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
        iso = "/mnt/bs1-backup/backshot1/tuxedo/TUXEDO-OS-202610191505.iso"
        self.accepted("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "a100")
        self.accepted("BKOTUXTEST", iso, "/mnt/bs1-backup/backshot1/keys", "tuxtest")

    def test_bad_command_lines(self):
        iso, keys = "/x/t.iso", "/x/keys"
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", iso, keys)
        self.refused("usage:", "S7XMNF0Y787118", iso, keys, "a100", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", iso, keys, "a100")
        self.refused("isn't a plain serial number", "S7X;rm", iso, keys, "a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "A100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "-a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "think.pad")
        self.refused("absolute paths", "S7XMNF0Y787118", "t.iso", keys, "a100")
        self.refused("absolute paths", "S7XMNF0Y787118", iso, "keys", "a100")


class Safety(unittest.TestCase):
    def test_serial_checks_are_kubuntus(self):
        """The disk by serial, not USB, not the ISO's, the keys' or the
        stick's, nothing mounted, its partitions' names: Kubuntu's lines."""
        def block(text):
            i = text.index("holder() { lsblk -snlpo NAME,TYPE")
            j = text.index("part() { case $DISK in *[0-9])")
            return text[i:text.index("\n", j) + 1]
        self.assertEqual(block(TEXT), block(KUBUNTU.read_text()))
        self.assertLess(TEXT.index('[[ $EUID -eq 0 ]] || die "run it as root"'), TEXT.index("holder() {"))
        # Nothing is written to a disk before those checks.
        checks = TEXT.index("part() { case $DISK in")
        for word in ("xargs wipefs -aq", 'dd if=/dev/zero of="$DISK"', "live parted --script", "live cryptsetup -q luksFormat"):
            self.assertLess(checks, TEXT.index(word), word)

    def test_uts_namespace_after_the_root_check(self):
        self.assertLess(TEXT.index('[[ $EUID -eq 0 ]] || die "run it as root"'),
                        TEXT.index('exec env BKO_TUXEDO_UTS=1 unshare --uts -- bash "$0" "$@"'))
        self.assertIn('echo "$LIVE_HOST" >/proc/sys/kernel/hostname', TEXT)


class Pins(unittest.TestCase):
    def test_iso_and_installer_pins(self):
        self.assertEqual(pinned("ISO_SHA256"), "25d5db9daceea96d332fea826f166890615abfd5f93b943019330e911bd19f26")
        self.assertEqual(pinned("KVER"), "7.0.0-113038-tuxedo")
        self.assertEqual((pinned("VG"), pinned("LV"), pinned("FS")), ("system", "root", "ext4"))
        self.assertEqual(pinned("FLLCLEAN_SHA256"), "41521eaae09d316e8e0ade15962860db6e5b7fcb38b99c3344d3493d9e07c933")
        self.assertEqual(pinned("TUX_INSTALL_SHA256"), "7a2cd1ce8c2bf3d92a3b71e973416029c47e66765990f73c16a5705b15729f3e")
        for n in ("FLLREMOVEVIRT_SHA256", "CALAMARES_WRAPPER_SHA256", "FLL_LOCALES_SHA256", "OEM_SETTINGS_SHA256"):
            self.assertRegex(pinned(n), r"^[0-9a-f]{64}$")
        self.assertEqual((pinned("USERNAME"), pinned("SESSION"), pinned("LIVE_HOST")), ("tester", "kwin-wayland", "TUXEDO-LIVE"))
        self.assertEqual(pinned("USER_GROUPS"), "adm,audio,bluetooth,cdrom,dip,kvm,lpadmin,netdev,plugdev,sudo,"
                                                "systemd-journal,vboxusers,video")

    def test_live_command_line(self):
        # The ISO's kernels.cfg: its first entry's words, then the cheat codes.
        line = re.search(r'^LIVE_CMDLINE="(.*)"$', TEXT, re.M).group(1)
        self.assertEqual(line, "BOOT_IMAGE=/boot/vmlinuz-$KVER boot=fll rootwait quiet splash loglevel=3 rd.loglevel=3 "
                               "systemd.show_status=false modprobe.blacklist=nouveau,nvidiafb,nv lang=en-us tz=Europe/Paris")

    def test_exec_sequence(self):
        self.assertEqual(re.search(r'^EXEC_MODULES="(.*)"$', TEXT, re.M).group(1).split(), [
            "fllexclusions", "fllfixetc", "fllfixhome", "removeuser", "machineid", "users", "displaymanager", "networkcfg",
            "hwclock", "services-systemd", "fllremovevirt", "packages", "session", "fllcleanup"])
        # Run in that order: the Python ones through the stand-in, the C++
        # ones as their commands.
        order = [TEXT.index(s) for s in (
            "for m in fllexclusions fllfixetc fllfixhome; do cala $m; done", 'step "module removeuser"',
            'step "module machineid"', 'step "module users:',
            "for m in displaymanager networkcfg hwclock services-systemd fllremovevirt packages session fllcleanup; do cala $m; done")]
        self.assertEqual(order, sorted(order))

    def test_installer_commands(self):
        self.assertIn('{ cat "$KEY"; echo; } | live cryptsetup -q luksFormat "$CRYPTP"', TEXT)
        self.assertIn('{ cat "$KEY"; echo; } | live cryptsetup -q luksOpen "$CRYPTP" "$MAP"', TEXT)
        for c in ('live pvcreate "/dev/mapper/$MAP"', 'live vgcreate "$VG" "/dev/mapper/$MAP"',
                  'live lvcreate -n "$LV" -l 100%FREE "$VG"', 'live "mkfs.$FS" "/dev/$VG/$LV"',
                  'live mkfs.ext3 "$BOOTP" -L BOOT <<<y', 'live mkfs.vfat "$EFIP" -n EFI', "MAP=crypt_dev_$CRYPTN",
                  "in_root rm -r /etc/calamares", "in_root ln -s /usr/share/tuxedo/calamares-oem /etc/calamares",
                  "in_root userdel -f -r tux", "in_root useradd -m -U -s /bin/bash -c \"$USERNAME\" \"$USERNAME\"",
                  "in_root usermod -p '!' root", "in_root pvscan --cache -aay"):
            self.assertIn(c, TEXT)
        # The passphrase only ever on cryptsetup's stdin.
        for line in TEXT.splitlines():
            if re.search(r"\$KEY\b", line) and not line.lstrip().startswith("#"):
                self.assertTrue(re.search(r'\{ cat "\$KEY"; echo; \} \| live cryptsetup|check_passphrase "\$KEY"|'
                                          r'grep -rlaF -f "\$KEY"|^KEY=', line.strip()), line)

    def test_no_family_d_hook(self):
        # A stock installer-made system: BackShot1's unlock comes later.
        self.assertNotIn("keyscript=", TEXT)
        self.assertNotIn("unlock-key", TEXT)


class Layout(Base):
    def test_partition_names(self):
        out = self.out("for d in nvme0n1 sda vda mmcblk0; do echo \"$(tux_part $d 1) $(tux_part $d 3)\"; done")
        # The installer's rule (p only for nvm): mmcblk0 comes out wrong,
        # which the script refuses (part() names it mmcblk0p3).
        self.assertEqual(out.splitlines(), ["nvme0n1p1 nvme0n1p3", "sda1 sda3", "vda1 vda3", "mmcblk01 mmcblk03"])
        self.assertIn('die "the installer would name $DISK\'s partition $n', TEXT)

    def test_parted(self):
        self.assertEqual(self.out("parted_args").split("\n")[:-1], (
            "mklabel gpt mkpart primary ext3 1MiB 2049MiB mkpart primary fat32 2049MiB 2561MiB mkpart primary "
            "2561MiB 100% name 1 BOOT name 2 EFI name 3 CRYPT set 2 esp on print quit").split())

    def test_rsync_words_are_the_installers(self):
        r = subprocess.run([BASH, "-c", "printf '%s\\n' " + TUX_RSYNC.split(" ", 1)[1]], capture_output=True, text=True)
        self.assertEqual(self.out("rsync_args"), r.stdout)
        self.assertIn("--exclude=/fll\n/mnt\n", r.stdout)


class Tabs(Base):
    def fllclean(self, sysid, bootid, efiid, cryptdev, cryptid):
        r = subprocess.run([BASH, "-c", f"sysid={sysid} bootid={bootid} efiid={efiid} fs=ext4 cryptdev={cryptdev} "
                                        f"cryptid={cryptid}\n" + FLLCLEAN_TABS], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.split("===\n")

    def test_fstab_and_crypttab_are_fllcleans(self):
        sysid, bootid, efiid = "11111111-2222-3333-4444-555555555555", "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee", "ABCD-1234"
        fstab, crypttab = self.fllclean(sysid, bootid, efiid, "nvme0n1p3", UUID)
        self.assertEqual(self.out(f"fstab_text {sysid} {bootid} {efiid} ext4"), fstab)
        self.assertEqual(self.out(f"crypttab_text nvme0n1p3 {UUID}"), crypttab)
        self.assertEqual(crypttab, f"{MAP}\t\tUUID={UUID}\t\tnone    luks,discard\n")
        self.assertEqual(len(fstab.splitlines()), 3)

    def test_rehearsal_reads_the_same_line(self):
        r = subprocess.run([BASH, "-c", "TDEV=nvme0n1\nCRYPT=crypt_dev_${TDEV}p3\n" + function("installer_crypttab", QTEXT) +
                            f"installer_crypttab {UUID}"], capture_output=True, text=True)
        self.assertEqual(r.stdout, self.out(f"crypttab_text nvme0n1p3 {UUID}"))
        # And its python check: fllclean's three fstab lines, as above.
        py = QTEXT[QTEXT.index("want_fstab = ("):QTEXT.index("want_crypttab = ")]
        for f in ('"UUID=%s         /               ext4            defaults,noatime        0  1\\n"',
                  '"UUID=%s                /boot           ext3            defaults,noatime        0  2\\n"',
                  '"UUID=%s                 /boot/efi       vfat            umask=007               0  0\\n"'):
            self.assertIn(f, py)

    def test_hosts(self):
        self.assertEqual(self.out("hosts_text a100"),
                         "# Standard host addresses\n127.0.0.1  localhost\n::1        localhost ip6-localhost ip6-loopback\n"
                         "ff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n# This host address\n127.0.1.1  a100\n")


class LiveBoot(Base):
    def test_environment_file(self):
        with tempfile.NamedTemporaryFile("w", delete=False) as f:
            f.write(DISTRO + "# a comment\nBROKEN=\"x\n")
        self.addCleanup(os.unlink, f.name)
        out = self.out(f"env_file_vars {f.name}").splitlines()
        self.assertIn("FLL_LIVE_USER=tux", out)
        self.assertIn("FLL_DISTRO_NAME=TUXEDO-OS", out)
        # Nothing expanded, as systemd's.
        self.assertIn("FLL_IMAGE_LOCATION=$FLL_IMAGE_DIR/$FLL_IMAGE_FILE", out)
        self.assertIn('FLL_DISTRO_MODE=$([ -d "$FLL_MOUNTPOINT" ] && echo live || echo installed)', out)
        self.assertEqual(len(out), len(DISTRO.splitlines()))

    def test_fll_locales_patch(self):
        with tempfile.NamedTemporaryFile("w", delete=False) as f:
            f.write(FLL_LOCALES)
        self.addCleanup(os.unlink, f.name)
        out = self.out(f"fll_locales_patch {f.name}")
        self.assertEqual(out, FLL_LOCALES.replace("\t\t/sbin/hwclock", "\t\t: /sbin/hwclock")
                         .replace("\tsetupcon --save\n", "\tsetupcon --save-only\n")
                         .replace("\tudevadm trigger", "\t: udevadm trigger"))
        # Not the file it was read for: refused.
        with open(f.name, "w") as g:
            g.write(FLL_LOCALES.replace("\tsetupcon --save\n", "\tsetupcon\n"))
        rc, _, err = self.sh(f"fll_locales_patch {f.name}")
        self.assertEqual(rc, 1)
        self.assertIn("setupcon 0", err)

    def test_boot_units_in_order(self):
        order = [TEXT.index(s) for s in (
            "/usr/share/fll-live-initscripts/fll_live_cmdline", "make-ssl-cert generate-default-snakeoil",
            "/usr/share/fll-live-initscripts/fll_live_adduser", "boot_unit /tmp/bko-fll_locales start",
            "/usr/share/tuxedo-common-livesettings/common-cheatcodes start", "/usr/share/fll-live-initscripts/fll_xdm",
            "/usr/share/tuxedo-kde-settings/kde-cheatcodes start", "tux-install.sh: check_crypt")]
        self.assertEqual(order, sorted(order))
        # The copy is of that state: the boot before rsync, policy-rc.d gone first.
        self.assertLess(TEXT.index('rm -f "$L/usr/sbin/policy-rc.d"'), TEXT.index('live rsync "${rargs[@]}"'))
        self.assertIn('mount --bind "$W/cmdline" "$L/proc/cmdline"', TEXT)
        self.assertIn('mount --bind "$W/cmdline" "$T/proc/cmdline"', TEXT)


class CalamaresStandIn(unittest.TestCase):
    """cala_runner, the stand-in for Calamares's Python job runner, on a
    fake module."""

    def setUp(self):
        # Resolved: the module asserts its cwd (os.getcwd(), a real path) is its file's
        # directory, and a Mac's TMPDIR is under /var, a link to /private/var.
        self.t = Path(tempfile.mkdtemp(prefix="tux-cala-")).resolve()
        self.addCleanup(shutil.rmtree, self.t, True)
        r = subprocess.run([BASH, "-c", function("cala_runner") + "cala_runner"], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('moddir = "/usr/lib/x86_64-linux-gnu/calamares/modules/" + name', r.stdout)
        (self.t / "runmod.py").write_text(r.stdout.replace("/usr/lib/x86_64-linux-gnu/calamares/modules/", f"{self.t}/"))
        self.state = self.t / "state.json"
        self.state.write_text(json.dumps({"config": {"mod": {"key": "v"}},
                                          "globalstorage": {"rootMountPoint": "/", "username": "tester"}}))

    def run_module(self, main):
        (self.t / "mod").mkdir(exist_ok=True)
        (self.t / "mod" / "main.py").write_text(textwrap.dedent(main))
        return subprocess.run([sys.executable, "-I", str(self.t / "runmod.py"), "mod", str(self.state)],
                              capture_output=True, text=True, timeout=30, stdin=subprocess.DEVNULL)

    def test_api(self):
        r = self.run_module("""\
            import os, subprocess
            import libcalamares
            from libcalamares.utils import check_target_env_call, target_env_call

            def run():
                assert os.getcwd() == os.path.dirname(os.path.abspath(__file__))
                assert libcalamares.job.configuration["key"] == "v"
                assert libcalamares.globalstorage.value("username") == "tester"
                assert libcalamares.globalstorage.value("nothing") is None
                assert target_env_call(["sh", "-c", "exit 3"]) == 3
                assert target_env_call(["/no/such/command"]) == -1
                assert target_env_call(["sh", "-c", "read x; echo \\"got $x\\""], "in") == 0
                try:
                    check_target_env_call(["false"])
                    raise AssertionError("no CalledProcessError")
                except subprocess.CalledProcessError as e:
                    assert e.returncode == 1
                lines = []
                libcalamares.utils.target_env_process_output(["sh", "-c", "echo a; echo b >&2"], lines)
                assert lines == ["a", "b"], lines
                libcalamares.globalstorage.insert("displayManagers", ["sddm"])
                libcalamares.utils.debug("done")
            """)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("got in", r.stdout)
        self.assertIn("[mod] debug: done", r.stdout)
        self.assertEqual(json.loads(self.state.read_text())["globalstorage"]["displayManagers"], ["sddm"])

    def test_children_lose_the_coerced_locale(self):
        r = self.run_module("""\
            import libcalamares
            def run():
                libcalamares.utils.target_env_call(["sh", "-c", "echo ctype=${LC_CTYPE-unset}"])
            """)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("ctype=unset", r.stdout)

    def test_error_return_and_exception_stop_it(self):
        r = self.run_module("""\
            def run():
                return ("Package Manager error", "it failed")
            """)
        self.assertEqual(r.returncode, 1)
        self.assertIn("Package Manager error", r.stdout)
        r = self.run_module("""\
            def run():
                raise RuntimeError("boom")
            """)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("boom", r.stderr)


class Passphrase(Base):
    def check(self, data):
        with tempfile.NamedTemporaryFile("wb", delete=False) as f:
            f.write(data)
        self.addCleanup(os.unlink, f.name)
        rc, out, err = self.sh(f"check_passphrase {f.name}; echo good")
        return rc, out + err

    def test_good(self):
        for p in (b"abcdefgh", b"correct horse battery staple", b"x" * 512, b"~!@#$%^&*()_+ {}"):
            rc, out = self.check(p)
            self.assertEqual((rc, out), (0, "good\n"), p)

    def test_bad(self):
        for p, want in ((b"short", "8 to 512"), (b"x" * 513, "8 to 512"), (b"abcdefgh\n", "ends with a newline"),
                        (b"abcd\nefgh", "newline or CR"), (b"abcd\refgh", "newline or CR"),
                        ("abcdéfgh".encode(), "printable ASCII"), (b"abcd\tefgh", "printable ASCII"),
                        (b"abcd\x00efgh", "printable ASCII")):
            rc, out = self.check(p)
            self.assertEqual(rc, 1, p)
            self.assertIn(want, out)
            self.assertNotIn(p.decode("latin-1"), out.replace("tuxedo-bootstrap:", ""))


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: tuxedo-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_drive_layout(self):
        self.assertIn("P=$B/backshot1/tuxedo", QTEXT)
        self.assertIn("KD=$B/backshot1/keys", QTEXT)
        self.assertIn("tuxedo-bootstrap.sh $SERIAL", QTEXT)
        self.assertIn("SERIAL=BKOTUXTEST HOST=tuxtest", QTEXT)
        self.assertIn("PORT=${4:-3015}", QTEXT)
        self.assertIn("BKO-TUXEDO-INSTALL-OK", QTEXT)
        self.assertIn("BKO-TUXEDO-INSTALL-OK", TEXT)
        self.assertIn('echo "efi-id: $EFI_ID"', TEXT)
        self.assertIn("EFI_ID=$(sed -n 's/^efi-id: //p' \"$W/bootstrap.log\" | tail -n 1)", QTEXT)


class RehearsalBs1(unittest.TestCase):
    """The rehearsal's BackShot1 phases, as text: the fake mybig512, the
    scripts `backshot1 stage` puts on the drive, the four boots."""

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
        self.assertNotIn("mkfs.ext4", QTEXT)

    def test_four_boots(self):
        for want in ("vm rescue rescue", "vm tuxedo drive", "vm tuxedo-drive drive", "vm tuxedo-nodrive\n",
                     "adopt tuxedo\n", "bs1-verify --unlock", "UNLOCK=drive", "UNLOCK=attended",
                     "no_leak /etc /root /var/log /boot"):
            self.assertIn(want, QTEXT)
        drive = QTEXT[QTEXT.index("vm tuxedo-drive drive"):QTEXT.index("vm tuxedo-nodrive")]
        self.assertNotIn("typer ", drive)
        delays = re.search(r"^    typer tuxedo-nodrive ((?:\d+ ?)+)$", QTEXT, re.M)
        self.assertTrue(delays)
        self.assertGreaterEqual(min(int(d) for d in delays.group(1).split()), 60)

    def test_record_fields(self):
        names = re.search(r"(?m)^case \$TDEV in \*nvm\*\).*\n^CRYPT=crypt_dev_\$P3 .*\n", QTEXT)
        self.assertTrue(names, "no P1-P3 and CRYPT lines")
        r = subprocess.run([BASH, "-c", "BIG=mybig512 TDEV=nvme0n1\n" + names.group(0) +
                            f"{function('want_record', QTEXT)}want_record {UUID}"],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.stdout, f"family=D generator=initramfs-tools volumes={MAP}:{UUID}:D label=mybig512 "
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


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


@unittest.skipUnless(BASH4, "bs1-luks needs bash 4 or newer")
class AdoptFamilyD(unittest.TestCase):
    """bs1-luks's luks_adopt, rerun and luks_off on a fake TUXEDO OS as
    tuxedo-bootstrap.sh leaves it: systemd, initramfs-tools, the root's LV
    on the LUKS2 volume crypt_dev_nvme0n1p3 opened by cryptroot, and
    fllclean's crypttab (crypttab_text: no comments, "crypt_dev_nvme0n1p3",
    two tabs, "UUID=UUID", two tabs, "none    luks,discard").  Family D:
    BackShot1's keyscript after luks,discard, the key field none kept; the
    rehearsal's want_crypttab and want_record are what this writes."""

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="tux-adopt-"))
        self.addCleanup(shutil.rmtree, t, True)
        self.bin = t / "bin"
        self.bin.mkdir()
        self.here = t / "drive/backshot1"
        (self.here / "keys").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-unlock-key", self.here / "bs1-unlock-key")
        (self.here / "keys/disk-passphrase").write_text("s3cretpassphrase")
        for d in ("boot", "etc/initramfs-tools/hooks"):
            (t / d).mkdir(parents=True)
        (t / "proc-cmdline").write_text("BOOT_IMAGE=/vmlinuz-7.0.0-113038-tuxedo root=/dev/mapper/system-root ro quiet splash\n")
        r = subprocess.run([BASH, "-c", function("crypttab_text") + f"crypttab_text nvme0n1p3 {UUID}"],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.tab = r.stdout
        self.assertEqual(self.tab, f"{MAP}\t\tUUID={UUID}\t\tnone    luks,discard\n")
        (t / "crypttab").write_text(self.tab)
        exe(self.bin / "findmnt", textwrap.dedent(f"""\
            #!/bin/sh
            if [ "$3" = -T ]; then echo /; exit 0; fi
            case "$2" in TARGET) echo "{t}/drive" ;; SOURCE) echo /dev/sdb1 ;; FSTYPE) echo xfs ;; esac
            """))
        exe(self.bin / "blkid", "#!/bin/sh\necho mybig512\n")
        exe(self.bin / "cryptsetup", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "modinfo", "#!/bin/sh\nexit 0\n")
        # bs1-luks sleeps after the stamp its new images must be newer than: the fake one lets the
        # file clock's tick (up to 10 ms) pass, or a fake remake is as old as the stamp.
        exe(self.bin / "sleep", f"#!/bin/sh\nexec {shutil.which('sleep')} 0.02\n")
        rel = str(t).lstrip("/")
        exe(self.bin / "lsinitramfs", textwrap.dedent(f"""\
            #!/bin/sh
            echo usr/lib/modules/7.0.0-113038-tuxedo/kernel/drivers/usb/storage/usb-storage.ko.zst
            if grep -q "keyscript={t}/usr/local/lib/backshot1/unlock-key" "{t}/crypttab"; then
                echo "{rel}/usr/local/lib/backshot1/unlock-key"
                echo "{rel}/etc/backshot1/luks-unlock"
            fi
            """))

    def adopt(self, what="luks_adopt"):
        t = self.t
        script = textwrap.dedent(f"""\
            set -uo pipefail
            . "{BS1}/bs1-luks"
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/etc/backshot1/luks-unlock"
            LK_CMDLINE="{t}/proc-cmdline" LK_CRYPTTAB="{t}/crypttab" LK_IMG_DIRS="{t}/boot"
            LK_ITH_HOOK="{t}/etc/initramfs-tools/hooks/backshot1" UNLOCK_KEY="{t}/usr/local/lib/backshot1/unlock-key"
            here="{self.here}" init=systemd BACKUP_LABEL=mybig512 INTERNAL_SERIAL=BKOTUXTEST
            internal_disk() {{ echo nvme0n1; }}
            is_abroot() {{ false; }}
            lk_generator() {{ echo initramfs-tools; }}
            lk_luks_volumes() {{ echo "/dev/nvme0n1p3 {UUID} {MAP}"; }}
            lk_early() {{ [[ $1 == {MAP} ]]; }}
            lk_remake() {{ echo "$1" >>"{t}/remakes"; date >"{t}/boot/initrd.img-7.0.0-113038-tuxedo"; }}
            {what}
            """)
        r = subprocess.run([BASH4, "-c", script], capture_output=True, text=True, timeout=60,
                           env={**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}"})
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn("command not found", r.stderr)
        return r.stdout + r.stderr

    def remakes(self):
        p = self.t / "remakes"
        return len(p.read_text().splitlines()) if p.exists() else 0

    def rehearsal(self, body):
        r = subprocess.run([BASH, "-c", "BIG=mybig512 TDEV=nvme0n1\nCRYPT=crypt_dev_${TDEV}p3\n" +
                            function("want_crypttab", QTEXT) + function("want_record", QTEXT) + body],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_adopt_rerun_and_off(self):
        t = self.t
        ks = f"{t}/usr/local/lib/backshot1/unlock-key"
        out = self.adopt()
        self.assertIn(f"family D (initramfs: initramfs-tools): {MAP}:{UUID}:D", out)
        want = self.rehearsal(f"want_crypttab {UUID}").replace("/usr/local/lib/backshot1/unlock-key", ks)
        self.assertEqual(want, f"{MAP}\tUUID={UUID}\tnone\tluks,discard,keyscript={ks}\n")
        self.assertEqual((t / "crypttab").read_text(), want)
        self.assertEqual((t / f"etc/backshot1/orig/{str(t / 'crypttab').replace('/', '%')}").read_text(), self.tab)
        fields = re.search(r"^REC_FIELDS='(.*)'$", QTEXT, re.M).group(1)
        r = subprocess.run([BASH, "-c", f'. "{t}/etc/backshot1/luks-unlock" && {fields}'], capture_output=True, text=True)
        self.assertEqual(r.stdout, self.rehearsal(f"want_record {UUID}"))
        self.assertEqual(Path(ks).read_text(), (BS1 / "bs1-unlock-key").read_text())
        hook = (t / "etc/initramfs-tools/hooks/backshot1").read_text()
        self.assertIn("manual_add_modules", hook)
        self.assertRegex(hook, r"for m in [^;]*\bxfs\b")
        self.assertEqual(self.remakes(), 1)

        out = self.adopt()
        self.assertIn(f"{MAP}:{UUID}:D", out)
        self.assertIn("unchanged; the initramfs isn't remade", out)
        self.assertEqual(self.remakes(), 1)
        self.assertEqual((t / "crypttab").read_text(), want)

        self.adopt("luks_off")
        self.assertEqual((t / "crypttab").read_text(), self.tab, "--luks-off brings fllclean's line back, its tabs and spaces too")
        self.assertFalse(Path(ks).exists())
        self.assertFalse((t / "etc/initramfs-tools/hooks/backshot1").exists())
        self.assertFalse((t / "etc/backshot1").exists())
        self.assertEqual(self.remakes(), 2)

    def test_crypttab_line_as_bs1_luks_reads_it(self):
        # fllclean's line: key none, options luks,discard.
        script = f'. "{BS1}/bs1-luks"; lk_tab_line "$1" {MAP} /dev/nvme0n1p3 {UUID}'
        r = subprocess.run([BASH4, "-c", script, "x", str(self.t / "crypttab")], capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout), (0, "none luks,discard\n"), r.stderr)


class Guest(unittest.TestCase):
    """The tuxedo farm guest: make-tuxedo.sh around the rehearsal's
    TUXEDO_GUEST mode, which a rehearsal never enters (its QEMU line, its
    checks and its boots stay as they were); the guest's own hardware (a
    virtio disk, OVMF without Secure Boot, the rescue boot's store kept), its
    partition and mapping names (vda1-vda3, crypt_dev_vda3), the two NVRAM
    checks of its store, its stop before BackShot1's adopt and the drive
    boots, the first boot's setup script (the serial console after the
    installer's GRUB words), the check boot's commands, the builder's
    arguments.  tuxedo-bootstrap.sh itself has no guest case."""

    MAKE = TESTVM / "make-tuxedo.sh"
    HEAD = re.compile(r"^SERIAL=BKOTUXTEST.*?^KD=.*?\n", re.M | re.S)
    # The image's GRUB defaults (holt/src/scenarios/tuxedo.rs, read from the ISO's squashfs).
    GRUB = ("GRUB_DEFAULT=0\nGRUB_TIMEOUT_STYLE=hidden\nGRUB_TIMEOUT=0\n"
            "GRUB_DISTRIBUTOR=`( . /etc/os-release; echo ${NAME:-Ubuntu} ) 2>/dev/null || echo Ubuntu`\n"
            'GRUB_CMDLINE_LINUX_DEFAULT="quiet splash"\nGRUB_CMDLINE_LINUX=""\n')
    GRUB_D = 'GRUB_TERMINAL_OUTPUT=gfxterm\nGRUB_DISTRIBUTOR="TUXEDO OS"\nGRUB_DISABLE_OS_PROBER=false\n#GRUB_DISABLE_SUBMENU=y\n'
    SHIM = "\\EFI\\tuxedo\\shimx64.efi"
    EFIBOOTMGR = ("BootCurrent: 0001\nTimeout: 0 seconds\nBootOrder: {order}\n"
                  "Boot0000* UiApp\tFvVol(7cb8bdc9-f8eb-4f34-aaea-3ee4af6516a1)/FvFile(462caa21-7614-4503-836e-8ab6f4662331)\n"
                  "Boot0001* UEFI QEMU USB HARDDRIVE 1-0000:00:02.0-1\tPciRoot(0x0)/Pci(0x2,0x0)/USB(0x0,0x0)\n"
                  "Boot0002* EFI Internal Shell\tFvVol(7cb8bdc9-f8eb-4f34-aaea-3ee4af6516a1)/FvFile(7c04a583-9e3e-4f1c-ad65-e05268d0b4d1)\n"
                  "Boot0003* TUXEDO OS\tHD(2,GPT,5c0a2d6e-3a1b-4c55-9f0e-1d2c3b4a5f60,0x400800,0x100000)/File(\\EFI\\tuxedo\\shimx64.efi)\n"
                  "{ipxe}")
    IPXE = "Boot0004* iPXE WebFAI (wired LAN required)\tHD(2,GPT,5c0a2d6e-3a1b-4c55-9f0e-1d2c3b4a5f60,0x400800,0x100000)/File(\\EFI\\BOOT\\iPXE.efi)\n"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="tux-guest-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        self.log = self.t / "argv"

    def bash(self, script, env=None):
        return subprocess.run([BASH, "-c", "set -euo pipefail\n" + script], capture_output=True, text=True, timeout=30,
                              env={"PATH": f"{self.bin}:/usr/bin:/bin:/usr/sbin:/sbin", "LC_ALL": "C",
                                   "HOME": str(self.t), **(env or {})})

    def head(self, guest, tail):
        """The rehearsal's head run for real, GUEST set or not, then TAIL."""
        (self.t / "setup.sh").write_text("true\n")
        env = {"TUXEDO_GUEST": guest, "TUXEDO_GUEST_SETUP": str(self.t / "setup.sh")} if guest else {}
        return self.bash(f"W={self.t} OVMF=/o PORT=3015 INTERNAL=/i.qcow2 HERE=/h PASS=/p\n"
                         f"{self.HEAD.search(QTEXT).group(0)}{tail}", env)

    def names(self, guest):
        r = self.head(guest, 'echo "$HOST $TDEV $SIZE $P1 $P2 $P3 $CRYPT"\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip()

    def qemu_argv(self, guest, args):
        """vm()'s QEMU command line."""
        exe(self.bin / "qemu-system-x86_64", f"#!/bin/sh\nprintf '%s\\n' qemu \"$@\" >{self.log}\n")
        exe(self.bin / "ss", "#!/bin/sh\nexit 0\n")
        r = self.head(guest, f"die() {{ echo \"$*\" >&2; exit 1; }}\n{function('vm', QTEXT)}vm {args}\nwait\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        return self.log.read_text().splitlines()

    @staticmethod
    def opts(argv, flag):
        return [b for a, b in zip(argv, argv[1:]) if a == flag]

    def test_rehearsal_unchanged(self):
        self.assertEqual(self.names(""), "tuxtest nvme0n1 40G nvme0n1p1 nvme0n1p2 nvme0n1p3 crypt_dev_nvme0n1p3")
        argv = self.qemu_argv("", "rescue rescue")
        self.assertIn("nvme,drive=internal,serial=BKOTUXTEST", self.opts(argv, "-device"))
        self.assertEqual(self.opts(argv, "-machine"), ["q35,smm=on"])
        self.assertIn("driver=cfi.pflash01,property=secure,value=on", self.opts(argv, "-global"))
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.secboot.fd", self.opts(argv, "-drive"))
        argv = self.qemu_argv("", "tuxedo drive")
        self.assertIn("usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512", self.opts(argv, "-device"))

    def test_guest_hardware(self):
        self.assertEqual(self.names("tuxedo"), "tuxedo vda 32G vda1 vda2 vda3 crypt_dev_vda3")
        argv = self.qemu_argv("tuxedo", "rescue rescue")
        dev = self.opts(argv, "-device")
        self.assertIn("virtio-blk-pci,drive=internal,serial=BKOTUXTEST", dev)
        self.assertNotIn("nvme,drive=internal,serial=BKOTUXTEST", dev)
        self.assertIn("usb-storage,bus=usb.0,drive=stick,bootindex=1", dev)
        self.assertEqual(self.opts(argv, "-machine"), ["q35"])
        self.assertEqual(self.opts(argv, "-global"), [])
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.fd", self.opts(argv, "-drive"))
        self.assertIn(f"if=pflash,format=raw,unit=1,file={self.t}/vars.fd", self.opts(argv, "-drive"))
        # The first boot: the disk alone, on the same store, no bootindex (as vm-run boots it).
        argv = self.qemu_argv("tuxedo", "tuxedo")
        self.assertEqual(self.opts(argv, "-device")[-1], "virtio-net-pci,netdev=n")
        self.assertEqual([d for d in self.opts(argv, "-device") if d.startswith("usb-storage")], [])
        self.assertFalse([a for a in argv if "bootindex" in a], argv)
        self.assertIn(f"if=pflash,format=raw,unit=1,file={self.t}/vars.fd", self.opts(argv, "-drive"))
        # The store is the rescue boot's, never refreshed before the guest's first boot.
        self.assertEqual(QTEXT.count('cp "$OVMF/OVMF_VARS_4M.fd"'), 1)

    def test_guest_mode_needs_its_setup(self):
        r = self.bash(f"TUXEDO_GUEST=tuxedo\n{self.HEAD.search(QTEXT).group(0)}")
        self.assertEqual(r.returncode, 2, r.stderr)
        self.assertIn("TUXEDO_GUEST needs TUXEDO_GUEST_SETUP", r.stderr)

    def nvram(self, func, text, *args):
        f = self.t / "efibootmgr.txt"
        f.write_text(text)
        return self.bash(function(func, QTEXT) + f"{func} {f} " + " ".join(args)).returncode == 0

    def test_nvram_checks(self):
        good = self.EFIBOOTMGR.format(order="0003,0000,0001,0002,0004", ipxe=self.IPXE)
        self.assertTrue(self.nvram("nvram_first", good, "tuxedo"))
        self.assertTrue(self.nvram("nvram_ipxe", good))
        # The shell, or any other entry, first; another loader id; no id at all.
        self.assertFalse(self.nvram("nvram_first", good.replace("BootOrder: 0003,0000,0001,0002", "BootOrder: 0002,0003,0000,0001"), "tuxedo"))
        self.assertFalse(self.nvram("nvram_first", good, "ubuntu"))
        self.assertFalse(self.nvram("nvram_first", good, "''"))
        no_ipxe = self.EFIBOOTMGR.format(order="0003,0000,0001,0002", ipxe="")
        self.assertTrue(self.nvram("nvram_first", no_ipxe, "tuxedo"))
        self.assertFalse(self.nvram("nvram_ipxe", no_ipxe))
        # efibootmgr 18's form, without File(...).
        self.assertTrue(self.nvram("nvram_first", good.replace("/File(\\EFI\\tuxedo\\shimx64.efi)", "/\\EFI\\tuxedo\\shimx64.efi"), "tuxedo"))
        block = QTEXT[QTEXT.index("if [[ -n $GUEST ]]; then\n    # The guest boots on this store"):QTEXT.index('check "the drive unmounts')]
        self.assertIn('nvram_first "$W/efibootmgr-rescue.txt" "$EFI_ID"', block)
        self.assertIn('nvram_ipxe "$W/efibootmgr-rescue.txt"', block)

    def test_guest_mode_stops_before_adopt_and_the_drive_boots(self):
        setup = QTEXT.index("ON_TIMEOUT=1800 on root 'bash -s' <\"$TUXEDO_GUEST_SETUP\"")
        stop = QTEXT.index("    echo INSTALLED\n    exit 0\nfi\n")
        self.assertLess(QTEXT.index("vm rescue rescue"), setup)
        self.assertLess(QTEXT.index("        vm tuxedo\n"), setup)
        self.assertLess(setup, stop)
        self.assertLess(stop, QTEXT.index("vm tuxedo-drive drive"))
        self.assertLess(stop, QTEXT.index("vm tuxedo-nodrive\n"))
        block = QTEXT[QTEXT.index('        if [[ -n $GUEST ]]; then\n            echo "== $GUEST'):stop]
        self.assertIn("        else\n            echo \"== tuxedo: BackShot1's bs1-adopt, twice\"\n            adopt tuxedo\n", block)
        self.assertIn("the passphrase is not in guest-setup.log", block)
        # Five vm lines: the tuxedo boot's is "vm tuxedo" in a guest's install.
        self.assertEqual(len(re.findall(r"^\s*vm \S+", QTEXT, re.M)), 5)
        # Partitions by P1-P3 only: "${TDEV}p" is in the case line that names them, nowhere else.
        self.assertEqual(QTEXT.count("${TDEV}p"), 3)

    def test_the_bootstrap_has_no_guest_case(self):
        for word in ("GUEST", "console=ttyS0"):
            self.assertNotIn(word, TEXT)

    def setup_body(self, grub, grub_d):
        """make-tuxedo.sh's setup script on GRUB and GRUB.d/90-tuxedo.cfg, with
        update-grub writing grub.cfg's linux line from what it reads."""
        text = self.MAKE.read_text()
        consts = "".join(re.search(rf"^{n}=.*\n", text, re.M).group(0) for n in ("USERNAME", "KARGS"))
        r = self.bash(consts + function("setup_script", text) + "setup_script '$6$salt$h4sh/x.y'")
        self.assertEqual(r.returncode, 0, r.stderr)
        s = r.stdout
        g = self.t / "grub"
        g.write_text(grub)
        (self.t / "grub.d").mkdir(exist_ok=True)
        (self.t / "grub.d" / "90-tuxedo.cfg").write_text(grub_d)
        cfg = self.t / "grub.cfg"
        for f in ("rm", "id", "hostname", "systemctl"):
            exe(self.bin / f, "#!/bin/sh\nexit 0\n")
        # It reads its input, as the real one: else printf's SIGPIPE, under pipefail, ends the script (141).
        exe(self.bin / "chpasswd", "#!/bin/sh\ncat >/dev/null\n")
        exe(self.bin / "update-grub", f"#!/bin/bash\n. {g}; for x in {g}.d/*.cfg; do . \"$x\"; done\n"
                                      f"echo \"  linux /vmlinuz root=/dev/mapper/system-root ro $GRUB_CMDLINE_LINUX_DEFAULT\" >{cfg}\n")
        if subprocess.run(["sed", "--version"], capture_output=True).returncode != 0:
            # BSD sed (the Mac's): its -i takes a suffix; the guest's is GNU's.
            exe(self.bin / "sed", '#!/bin/sh\nif [ "$1" = -i ]; then shift; exec /usr/bin/sed -i "" "$@"; fi\nexec /usr/bin/sed "$@"\n')
        return s, s.replace("f=/etc/default/grub", f"f={g}").replace("/boot/grub/grub.cfg", str(cfg)), g, cfg

    def test_setup_script(self):
        s, body, grub, cfg = self.setup_body(self.GRUB, self.GRUB_D)
        self.assertTrue(s.startswith("HASH=") and "set -euo pipefail\n" in s)
        for want in ("chpasswd -e", "rm -f /root/tester-password", "systemctl set-default multi-user.target", "update-grub"):
            self.assertIn(want, s)
        # Twice: the farm's words once, after the installer's.
        for _ in range(2):
            r = self.bash(body)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(grub.read_text(), self.GRUB.replace(
            'GRUB_CMDLINE_LINUX_DEFAULT="quiet splash"',
            'GRUB_CMDLINE_LINUX_DEFAULT="quiet splash console=tty0 console=ttyS0,115200n8 plymouth.enable=0"'))
        self.assertEqual((self.t / "grub.d" / "90-tuxedo.cfg").read_text(), self.GRUB_D)
        self.assertIn("ro quiet splash console=tty0 console=ttyS0,115200n8 plymouth.enable=0\n", cfg.read_text())
        self.assertNotIn("$6$salt", r.stdout + r.stderr)

    def test_setup_script_refuses(self):
        # A grub.d drop-in that sets the words itself would win over /etc/default/grub's.
        _, body, _, _ = self.setup_body(self.GRUB, self.GRUB_D + 'GRUB_CMDLINE_LINUX_DEFAULT="quiet"\n')
        r = self.bash(body)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn('GRUB_CMDLINE_LINUX_DEFAULT is "quiet" after', r.stdout)
        _, body, _, _ = self.setup_body(self.GRUB + 'GRUB_CMDLINE_LINUX_DEFAULT="quiet"\n', self.GRUB_D)
        r = self.bash(body)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("not one GRUB_CMDLINE_LINUX_DEFAULT line", r.stdout)

    def check_cmds(self):
        text = self.MAKE.read_text()
        body = re.search(r"\"\$\{ssh_root\[@\]\}\" '(exec 2>&1; fail=0.*?exit \$fail)' </dev/null >check-boot\.txt",
                         text, re.S).group(1)
        r = subprocess.run([BASH, "-n", "-c", body], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        printed = body.replace('t() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }',
                               't() { printf "%s\\n" "$2"; }')
        printed = "\n".join(line for line in printed.splitlines() if line.lstrip().startswith(("t ", "t() ")))
        return subprocess.run([BASH, "-c", printed], capture_output=True, text=True).stdout.splitlines()

    def test_check_boot_commands(self):
        """The check boot's remote script parses, and each check's command too."""
        cmds = self.check_cmds()
        self.assertEqual(len(cmds), 11, cmds)
        for c in cmds:
            self.assertEqual(subprocess.run([BASH, "-n", "-c", c], capture_output=True).returncode, 0, c)
        joined = "\n".join(cmds)
        self.assertIn('"quiet splash console=tty0 console=ttyS0,115200n8 plymouth.enable=0( |\\$)"', joined)
        self.assertIn("grep -qi EFI.tuxedo.shimx64.efi", joined)
        self.assertIn("grep -qi EFI.BOOT.iPXE.efi", joined)
        self.assertIn('"device: +/dev/vda3\\$"', joined)
        # The crypttab check against the installer's own line (the rehearsal's installer_crypttab, fllclean's printf).
        exe(self.bin / "cryptsetup", f"#!/bin/sh\necho {UUID}\n")
        tab = self.t / "crypttab"
        line = subprocess.run([BASH, "-c", "CRYPT=crypt_dev_vda3\n" + function("installer_crypttab", QTEXT) +
                               f"installer_crypttab {UUID}"], capture_output=True, text=True).stdout
        c = next(c for c in cmds if "/etc/crypttab" in c).replace("/etc/crypttab", str(tab))
        env = {"PATH": f"{self.bin}:/usr/bin:/bin"}
        for text, ok in ((line, True), (line.replace("\t\tnone", " none"), False),
                         (line + "# a second line\n", False), (line.replace("vda3", "nvme0n1p3", 1), False)):
            tab.write_text(text)
            self.assertEqual(subprocess.run([BASH, "-c", c], env=env).returncode == 0, ok, repr(text))
        # The ESP check on a fake ESP: shim as BOOTX64.EFI.
        esp = self.t / "efi" / "EFI"
        for x, data in (("BOOT/BOOTX64.EFI", "shim"), ("BOOT/fbx64.efi", "fb"), ("BOOT/mmx64.efi", "mm"),
                        ("BOOT/iPXE.efi", "ipxe"), ("tuxedo/shimx64.efi", "shim"), ("tuxedo/grubx64.efi", "grub"),
                        ("tuxedo/BOOTX64.CSV", "csv")):
            (esp / x).parent.mkdir(parents=True, exist_ok=True)
            (esp / x).write_text(data)
        c = next(c for c in cmds if "BOOT/iPXE.efi" in c).replace("/boot/efi/EFI", str(esp))
        self.assertEqual(subprocess.run([BASH, "-c", c]).returncode, 0, c)
        (esp / "BOOT/BOOTX64.EFI").write_text("grub")
        self.assertNotEqual(subprocess.run([BASH, "-c", c]).returncode, 0, c)
        (esp / "BOOT/BOOTX64.EFI").write_text("shim")
        (esp / "BOOT/iPXE.efi").unlink()
        self.assertNotEqual(subprocess.run([BASH, "-c", c]).returncode, 0, c)

    def test_serial_prompt_is_console_boots(self):
        """make-tuxedo.sh waits for cryptroot's prompt, which console-boot.py answers."""
        m = re.search(r"^PROMPT = re\.compile\(rb\"(.*)\"\)$", (TESTVM / "console-boot.py").read_text(), re.M)
        self.assertTrue(m)
        prompt = re.compile(m.group(1).encode())
        self.assertTrue(prompt.search(b"\r\nPlease unlock disk crypt_dev_vda3: "))
        self.assertIn("grep -aqi 'please unlock disk crypt_dev_vda3' check-boot-serial.log", self.MAKE.read_text())

    def test_builder_parses_and_refuses(self):
        r = subprocess.run([BASH, "-n", str(self.MAKE)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(os.access(self.MAKE, os.X_OK))
        for args, why in ((["tuxedo24", "/x", "/y", "/z"], "NAME is tuxedo"),
                          (["tuxedo", "/nonexistent.iso", "/y", "/z"], "no such ISO"),
                          (["tuxedo"], "usage:")):
            r = subprocess.run([BASH, str(self.MAKE), *args], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 1)
            self.assertIn(why, r.stderr)
        iso = self.t / "other.iso"
        iso.write_text("x")
        r = subprocess.run([BASH, str(self.MAKE), "tuxedo", str(iso), "/y", str(self.t / "w")],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 1)
        self.assertIn("the ISO should be TUXEDO-OS-202610191505.iso", r.stderr)
        self.assertFalse((self.t / "w").exists())
        iso = self.t / "TUXEDO-OS-202610191505.iso"
        iso.write_text("x")
        r = subprocess.run([BASH, str(self.MAKE), "tuxedo", str(iso), str(self.t / "none.img"), str(self.t / "w")],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 1)
        self.assertIn("no such rescue image", r.stderr)
        self.assertFalse((self.t / "w").exists())
        # A built guest is never overwritten.
        img = self.t / "rescue.img"
        img.write_text("x")
        w = self.t / "w"
        w.mkdir()
        (w / "tuxedo.qcow2").write_text("x")
        exe(self.t / "add-ssh-key.sh", "#!/bin/sh\nexit 0\n")
        r = subprocess.run([BASH, str(self.MAKE), "tuxedo", str(iso), str(img), str(w)], capture_output=True, text=True,
                           timeout=30, env={**os.environ, "ADD_SSH_KEY": str(self.t / "add-ssh-key.sh")})
        self.assertEqual(r.returncode, 1)
        self.assertTrue("already exists; move it away" in r.stderr or "needs " in r.stderr, r.stderr)
        self.assertEqual(sorted(p.name for p in w.iterdir()), ["tuxedo.qcow2"])

    def test_builder_keeps_a_failures_evidence(self):
        text = self.MAKE.read_text()
        keep = function("keep_evidence", text)
        for want in ('"$work"/tq/*.log', '"$work"/tq/*.png', '"$work"/tq/vars.fd', '"$work"/vm-run.log',
                     'install -m 600 "$work/tq/keys/$f"', "failed-$(date"):
            self.assertIn(want, keep)
        # What it copies: never the stick's copy, the fake mybig512 with the ISO or setup.sh.
        copied = "\n".join(line for line in keep.splitlines() if not line.lstrip().startswith("#"))
        for never in ("stick", "mybig512", ".raw", "setup.sh"):
            self.assertNotIn(never, copied)
        self.assertIn("if ((rc != 0)); then keep_evidence || :; fi", function("cleanup", text))
        self.assertIn('echo "Done: $wdir/$DISK', text)

    def test_builder_shellcheck(self):
        sc = shutil.which("shellcheck")
        if not sc:
            self.skipTest("no shellcheck")
        r = subprocess.run([sc, "-S", "warning", str(self.MAKE), str(QEMU)], capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stdout)

    def test_builder_names_what_the_farm_reads(self):
        text = self.MAKE.read_text()
        # --guest-vars: the installer's entries, as the Thinkpad boots through them (ht1.sh's GVARS).
        self.assertIn('RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOTUXTEST --memory 4096"', text)
        self.assertRegex(QTEXT, r"(?m)^SERIAL=BKOTUXTEST ")
        self.assertIn("ISO_NAME=TUXEDO-OS-202610191505.iso", text)
        self.assertIn("(TUXEDO-OS-202610191505.iso)", TEXT)
        for f in ("console-passphrase", "root-password", "id_ed25519", "vm-run-options", 'cp "$work/tq/vars.fd" uefi-vars.fd',
                  "TUXEDO_GUEST=$name", "TUXEDO_GUEST_SETUP=$work/setup.sh", "qemu-img snapshot -c fresh-install",
                  "console-boot.py", "== INSTALLED", "devpath=Partition"):
            self.assertIn(f, text)
        # ht1.sh types a guest's console-passphrase at every boot, boots it on
        # copies of uefi-vars.fd with --no-secure-boot (GVARS), and reads its
        # vm-run-options and id_ed25519 from ~/backotter-work/vms/GUEST.
        ht1 = (TESTVM / "holttest1d" / "ht1.sh").read_text()
        for f in ("console-passphrase", 'gkey=$W/vms/$G/id_ed25519', '$W/vms/$G/vm-run-options', "W=/home/m/backotter-work",
                  '--guest-vars) d=${o[++i]}', "devpath=Partition\\(", '" --no-secure-boot "'):
            self.assertIn(f, ht1)

    def test_rebuild_one(self):
        one = TESTVM / "rebuild-one.sh"
        r = subprocess.run([BASH, str(one), "--inputs", "tuxedo"], capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout.split("\n")[:-1]), (0, ["own tuxedo", "uses tuxedo-rescue"]), r.stderr)
        text = one.read_text()
        self.assertRegex(text, r"\ntuxedo\) cmd=\(asm \$T/make-tuxedo\.sh tuxedo \"\$SRC/TUXEDO-OS-202610191505\.iso\" "
                               r"\$IN/tuxedo-rescue/rescue-test\.img \"\$W\"\) ;;\n")
        self.assertRegex(text, r"\ncase \$G in [^\n]*\|tuxedo[|)]")


if __name__ == "__main__":
    unittest.main()
