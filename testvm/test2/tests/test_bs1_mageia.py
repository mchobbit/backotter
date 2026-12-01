"""BackShot1 on Mageia (docs/design/mageia.md, M8): bs1-adopt's Mageia arms
(urpmi from an online medium, the MAGEIA column, shorewall's rules file,
msec's PermitRootLogin value, /etc/sysconfig/network's HOSTNAME=),
bs1-luks's /boot/initrd-K.img, and mageia-bootstrap.sh's own checks (its
arguments, the passphrase file's shape, the wired interfaces, the
passphrase read only by path).  No root, no Mageia: each function runs from
the script's own text, its absolute paths moved under a temporary
directory, with fakes for the tools it calls.  Most of it runs on macOS's
bash 3.2; what needs bash 4 says so and runs on a farm host."""

import os
import re
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # These run BackShot1's scripts against fakes.  As root, on a real
    # machine, one slip reaches its disks, its firmware or its reboot.
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
REALWORLD = TESTS.parent.parent / "realworld"
BS1 = REALWORLD / "backshot1"
ADOPT = BS1 / "bs1-adopt"
LUKS = BS1 / "bs1-luks"
BOOTSTRAP = REALWORLD / "mageia-bootstrap.sh"
REHEARSAL = REALWORLD / "mageia-bootstrap-qemu.sh"
BASH = shutil.which("bash")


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


def function(path, name, moves=()):
    """NAME's text from a bash file (one line `NAME() { ...; }`, or from
    `NAME() {`, a comment after it allowed, to the first `}` alone on a
    line), each (old, new) of MOVES replaced; every old must be in it."""
    text = Path(path).read_text()
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name} in {path}"
    body = m.group(0)
    for old, new in moves:
        assert old in body, f"{old} isn't in {name}"
        body = body.replace(old, new)
    return body


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


class Base(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-mga-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        self.log = self.t / "log"

    def bash(self, script, shell=None, timeout=30):
        return subprocess.run([shell or BASH, "-c", "set -euo pipefail\n" + script], capture_output=True, text=True,
                              timeout=timeout, env={"PATH": f"{self.bin}:/usr/bin:/bin:/usr/sbin:/sbin",
                                                    "LC_ALL": "C", "HOME": str(self.t)})

    def logged(self):
        return self.log.read_text().splitlines() if self.log.exists() else []


@unittest.skipUnless(BASH, "needs bash")
class PkgInstall(Base):
    """pkg_install's 12th column is Mageia's, by os-release, through urpmi_add
    (ahead of apt-get and dnf: Mageia has dnf5 with no repos of its own)."""

    def test_mageia_goes_to_urpmi_add(self):
        exe(self.bin / "dnf", f"#!/bin/sh\necho dnf >>{self.log}\n")
        r = self.bash(f"""distro=mageia
urpmi_add() {{ echo "urpmi_add $*"; }}
{function(ADOPT, 'pkg_install')}
pkg_install a b c d e f g h i j k "openssh-server avahi"
""")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.strip(), "urpmi_add openssh-server avahi")
        self.assertEqual(self.logged(), [])

    def test_mageia_names_at_each_call(self):
        text = ADOPT.read_text().replace("\\\n", " ")
        calls = [l for l in text.splitlines() if re.search(r"(^\s*|\|\| *)pkg_install ", l) and "pkg_install()" not in l]
        self.assertGreaterEqual(len(calls), 4)
        last = {re.search(r"pkg_install (\S+)", l).group(1): l.split()[-1] for l in calls}
        self.assertEqual(last, {"openssh-server": "openssh-server", "python3": "python3",
                                "util-linux": "util-linux", "avahi-daemon": "avahi"})

    def test_efibootmgr_arm(self):
        body = function(ADOPT, "install_tools")
        self.assertIn("mageia) urpmi_add efibootmgr ;;", body)


@unittest.skipUnless(BASH, "needs bash")
class UrpmiAdd(Base):
    """urpmi_add: an online medium first (a DVD install made offline has only
    its "(Installer)" ones), then urpmi --auto, and once more after
    urpmi.update -a if that fails."""

    def fakes(self, media, urpmi_fails=0):
        exe(self.bin / "urpmq", f"#!/bin/sh\necho \"urpmq $*\" >>{self.log}\nprintf '%s' '{media}'\n")
        n = self.t / "n"
        n.write_text("0")
        exe(self.bin / "urpmi", f"""#!/bin/sh
echo "urpmi $*" >>{self.log}
c=$(cat {n}); echo $((c + 1)) >{n}
[ "$c" -ge {urpmi_fails} ]
""")
        exe(self.bin / "urpmi.update", f"#!/bin/sh\necho \"urpmi.update $*\" >>{self.log}\n")

    def run_add(self):
        lib = function(ADOPT, "mageia_media") + function(ADOPT, "urpmi_add")
        return self.bash(f"{lib}\nurpmi_add avahi python3\n")

    def test_online_media_install(self):
        self.fakes("Core Release\nCore Updates\n")
        r = self.run_add()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.logged(), ["urpmq --list-media active", "urpmi --auto avahi python3"])

    def test_retry_after_update(self):
        self.fakes("Core Release\nCore Updates\n", urpmi_fails=1)
        r = self.run_add()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.logged()[1:], ["urpmi --auto avahi python3", "urpmi.update -a", "urpmi --auto avahi python3"])
        self.assertIn("updating the media's index first", r.stderr)

    def test_installer_media_only_stops(self):
        self.fakes("Core Release (Installer)\n")
        r = self.run_add()
        self.assertEqual(r.returncode, 1)
        self.assertEqual(self.logged(), ["urpmq --list-media active"])
        self.assertIn("urpmi.addmedia --distrib --mirrorlist '$MIRRORLIST'", r.stderr)

    def test_no_media_stops(self):
        self.fakes("")
        r = self.run_add()
        self.assertEqual(r.returncode, 1)
        self.assertIn("no online medium", r.stderr)


@unittest.skipUnless(BASH, "needs bash")
class Shorewall(Base):
    """shorewall_open: rules.backshot1 (22/tcp and 5353/udp from each zone of
    the interfaces to the firewall zone), INCLUDEd once from rules, then
    check and restart, only when something changed; rules.drakx untouched."""

    DRAKX_RULES = "#\n# Shorewall -- /etc/shorewall/rules\n#\nINCLUDE rules.drakx"   # no final newline

    def setUp(self):
        super().setUp()
        self.d = self.t / "etc" / "shorewall"
        self.d.mkdir(parents=True)
        (self.d / "zones").write_text("#ZONE TYPE\nfw firewall\nnet ipv4\n")
        (self.d / "interfaces").write_text("?FORMAT 1\n#ZONE INTERFACE BROADCAST\nnet enp0s2 detect\n")
        (self.d / "rules").write_text(self.DRAKX_RULES)
        (self.d / "rules.drakx").write_text("ACCEPT net fw tcp 22 -\n")

    def run_open(self, check_rc=0):
        exe(self.bin / "shorewall", f"""#!/bin/sh
echo "shorewall $*" >>{self.log}
[ "$1" != check ] || exit {check_rc}
""")
        lib = function(ADOPT, "shorewall_open")
        return self.bash(f'SOURCE_HOST=thinkpad\nSHOREWALL_ETC="{self.t}/etc"\n{lib}\nshorewall_open shorewall\n')

    def test_first_and_second(self):
        r = self.run_open()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.d / "rules.backshot1").read_text(),
                         "# BackShot1 (bs1-adopt): ssh, and the mDNS answers for thinkpad.local\n"
                         "ACCEPT net fw tcp 22\nACCEPT net fw udp 5353\n")
        self.assertEqual(stat.S_IMODE((self.d / "rules.backshot1").stat().st_mode), 0o600)
        self.assertEqual((self.d / "rules").read_text(), self.DRAKX_RULES + "\nINCLUDE rules.backshot1\n")
        self.assertEqual((self.d / "rules.drakx").read_text(), "ACCEPT net fw tcp 22 -\n")
        self.assertEqual(self.logged(), ["shorewall check", "shorewall restart"])
        self.assertIn("allowed from net to fw", r.stdout)
        self.log.unlink()
        r = self.run_open()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.logged(), [])
        self.assertIn("allowed already", r.stdout)
        self.assertEqual((self.d / "rules").read_text().count("INCLUDE rules.backshot1"), 1)

    def test_zones_by_name(self):
        (self.d / "zones").write_text("me firewall\nnet ipv4\nloc ipv4\n")
        (self.d / "interfaces").write_text("net enp1s0 detect\nloc enp2s0 detect\n- lo\n")
        r = self.run_open()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.d / "rules.backshot1").read_text().splitlines()[1:],
                         ["ACCEPT loc me tcp 22", "ACCEPT loc me udp 5353", "ACCEPT net me tcp 22", "ACCEPT net me udp 5353"])

    def test_failed_check_stops_before_restart(self):
        r = self.run_open(check_rc=1)
        self.assertEqual(r.returncode, 1)
        self.assertEqual(self.logged(), ["shorewall check"])
        self.assertIn('"shorewall check" fails', r.stderr)

    def test_open_firewall_runs_it_when_active(self):
        body = function(ADOPT, "open_firewall")
        self.assertIn('shorewall_open "$f" || return 1', body)
        self.assertIn("for f in shorewall shorewall6; do", body)


@unittest.skipUnless(BASH, "needs bash")
class RootLogin(Base):
    """On Mageia, allow_root_key_login writes msec's own value,
    without-password, at the top of the main file (above its Include);
    elsewhere it is as before."""

    MAGEIA = "Include /etc/ssh/sshd_config.d/*.conf\n#PermitRootLogin prohibit-password\nUsePAM yes\n"

    def allow(self, distro, text):
        ssh = self.t / "etc" / "ssh"
        ssh.mkdir(parents=True, exist_ok=True)
        (ssh / "sshd_config").write_text(text)
        lib = function(ADOPT, "allow_root_key_login", moves=[("conf=/etc/ssh/", f"conf={self.t}/etc/ssh/"),
                                                             ("mkdir -p /etc/ssh/", f"mkdir -p {self.t}/etc/ssh/"),
                                                             (">/etc/ssh/", f">{self.t}/etc/ssh/")])
        r = self.bash(f"distro={distro}\n{lib}\nallow_root_key_login\nallow_root_key_login\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        return (ssh / "sshd_config").read_text(), sorted(p.name for p in ssh.rglob("*.conf"))

    def test_mageia_main_file(self):
        text, dropins = self.allow("mageia", self.MAGEIA)
        self.assertEqual(text, "# BackShot1\nPermitRootLogin without-password\n" + self.MAGEIA)
        self.assertEqual(dropins, [])

    def test_others_unchanged(self):
        text, dropins = self.allow("fedora", self.MAGEIA)
        self.assertEqual(text, self.MAGEIA)
        self.assertEqual(dropins, ["00-backshot1.conf"])
        text, _ = self.allow("debian", "UsePAM yes\n")
        self.assertEqual(text, "# BackShot1\nPermitRootLogin prohibit-password\nUsePAM yes\n")


@unittest.skipUnless(BASH, "needs bash")
class Hostname(Base):
    """mageia_hostname: an /etc/sysconfig/network HOSTNAME= gets the name too;
    no such line, or another distro, is left alone."""

    def run_it(self, distro, text):
        f = self.t / "network"
        f.write_text(text)
        r = self.bash(f'distro={distro}\nSOURCE_HOST=thinkpad\nSYSCONFIG_NETWORK="{f}"\n{function(ADOPT, "mageia_hostname")}\nmageia_hostname\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        return f.read_text()

    def test_rewritten(self):
        self.assertEqual(self.run_it("mageia", "NETWORKING=yes\nHOSTNAME=localhost\n"), "NETWORKING=yes\nHOSTNAME=thinkpad\n")

    def test_left_alone(self):
        self.assertEqual(self.run_it("mageia", "NETWORKING=yes\n"), "NETWORKING=yes\n")
        self.assertEqual(self.run_it("fedora", "HOSTNAME=x\n"), "HOSTNAME=x\n")

    def test_called_after_hostnamectl(self):
        self.assertIn("hostnamectl set-hostname \"$SOURCE_HOST\"\n        mageia_hostname", function(ADOPT, "set_hostname"))


@unittest.skipUnless(BASH, "needs bash")
class CurrentImage(Base):
    """lk_current_image finds Mageia's /boot/initrd-K.img."""

    def test_initrd_k_img(self):
        boot = self.t / "boot"
        boot.mkdir()
        (boot / "initrd-6.18.60-desktop-1.mga10.img").write_text("x")
        (boot / "initrd.img").symlink_to("initrd-6.18.60-desktop-1.mga10.img")
        exe(self.bin / "uname", "#!/bin/sh\necho 6.18.60-desktop-1.mga10\n")
        (self.t / "machine-id").write_text("0123456789abcdef0123456789abcdef\n")
        lib = function(LUKS, "lk_current_image", moves=[('"/boot/', f'"{self.t}/boot/'), ("/etc/machine-id", f"{self.t}/machine-id")])
        r = self.bash(f"lk_sdbootutil() {{ return 1; }}\n{lib}\nlk_current_image\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.strip(), f"{self.t}/boot/initrd-6.18.60-desktop-1.mga10.img")


@unittest.skipUnless(BASH, "needs bash")
class Passphrase(Base):
    """mageia-bootstrap.sh's check_passphrase: 8 to 512 printable ASCII bytes,
    no newline anywhere; never echoes the bytes."""

    SECRET = "s3cret-pass phrase"

    def check(self, data):
        f = self.t / "disk-passphrase"
        f.write_bytes(data)
        lib = function(BOOTSTRAP, "die") + function(BOOTSTRAP, "check_passphrase")
        r = self.bash(f'{lib}\ncheck_passphrase "{f}"\necho fine\n')
        self.assertNotIn(self.SECRET, r.stdout + r.stderr)
        return r

    def test_good(self):
        r = self.check(self.SECRET.encode())
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.strip(), "fine")

    def test_refused(self):
        for data, why in [(self.SECRET.encode() + b"\n", "ends with a newline"),
                          (b"s3cret\npass phrase", "newline or CR"),
                          (b"s3cret-p\xc3\xa4ssphrase", "printable ASCII"),
                          (b"short", "8 to 512")]:
            r = self.check(data)
            self.assertEqual(r.returncode, 1, data)
            self.assertIn(why, r.stderr)


@unittest.skipUnless(BASH, "needs bash")
class WiredIfaces(Base):
    """wired_ifaces: Ethernet interfaces with a device behind them, not
    wireless, not virtual."""

    def test_wired_only(self):
        net = self.t / "net"
        for name, typ, dev, extra in [("enp0s2", "1", True, None), ("enx001122", "1", True, None), ("lo", "772", False, None),
                                      ("wlp3s0", "1", True, "wireless"), ("wlan1", "1", True, "phy80211"),
                                      ("virbr0", "1", False, None), ("wwan0", "65534", True, None)]:
            d = net / name
            d.mkdir(parents=True)
            (d / "type").write_text(typ + "\n")
            if dev:
                (d / "device").mkdir()
            if extra:
                (d / extra).mkdir()
        r = self.bash(f'{function(BOOTSTRAP, "wired_ifaces")}\nwired_ifaces "{net}"\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.split(), ["enp0s2", "enx001122"])


@unittest.skipUnless(BASH, "needs bash")
class Bootstrap(Base):
    """mageia-bootstrap.sh and its rehearsal: they parse, the usage is
    refused before anything else, the ISO's pin is M1's, and the passphrase
    file is only ever named, never read into the script."""

    def test_parse(self):
        for f in (BOOTSTRAP, REHEARSAL):
            r = subprocess.run([BASH, "-n", str(f)], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, f"{f.name}: {r.stderr}")
            self.assertTrue(os.access(f, os.X_OK), f.name)

    def test_usage(self):
        for args in ([], ["--luks"], ["SER", "/in", "/keys"], ["--bogus", "SER", "/in", "/keys", "h"],
                     ["SER", "in", "/keys", "h"], ["SER", "/in", "/keys", "Bad_Host"], ["S/R", "/in", "/keys", "h"]):
            r = subprocess.run([BASH, str(BOOTSTRAP), *args], capture_output=True, text=True, timeout=30,
                               env={"PATH": "/usr/bin:/bin", "BKO_MAGEIA_KERNEL_ARGUMENTS": ""})
            self.assertEqual(r.returncode, 1, args)
            self.assertTrue(r.stderr.startswith("mageia-bootstrap: "), (args, r.stderr))
            self.assertNotIn("run it as root", r.stderr, args)

    def test_refuses_odd_environment(self):
        for env in ({"BKO_MAGEIA_KERNEL_ARGUMENTS": "console=ttyS0; reboot"}, {"BKO_MAGEIA_MIRROR": "file:///x"},
                    {"BKO_MAGEIA_MIRRORLIST": "https://x/$(id)"}):
            r = subprocess.run([BASH, str(BOOTSTRAP), "SER", "/in", "/keys", "h"], capture_output=True, text=True,
                               timeout=30, env={"PATH": "/usr/bin:/bin", **env})
            self.assertEqual(r.returncode, 1, env)
            self.assertNotIn("run it as root", r.stderr, env)

    def test_iso_pin(self):
        text = BOOTSTRAP.read_text()
        pin = re.search(r"^ISO_SHA512=([0-9a-f]+)$", text, re.M).group(1)
        self.assertEqual(len(pin), 128)
        self.assertTrue(pin.startswith("11ffc1b2") and pin.endswith("10ca24d1"))   # mageia.md, What M1 found
        self.assertIn("ISO=Mageia-10-Live-Xfce-x86_64.iso", text)
        self.assertIn("SQFS=loopbacks/distrib.sqfs", text)

    def test_key_only_by_path(self):
        uses = [l.strip() for l in BOOTSTRAP.read_text().splitlines()
                if '"$KEY"' in l and not l.strip().startswith("#")]
        self.assertTrue(uses)
        for l in uses:
            self.assertTrue(re.search(r'--key-file "\$KEY"|grep -rlaF -f "\$KEY"|check_passphrase "\$KEY"|\[\[ -s \$KEY \]\]', l), l)
        text = BOOTSTRAP.read_text()
        self.assertNotRegex(text, r'(cat|<) *"?\$KEY')
        self.assertNotRegex(text, r"set -x|bash -x")

    def test_nothing_mounted_on_mnt(self):
        text = BOOTSTRAP.read_text()
        self.assertIn("MNT=$STATE/mnt", text)
        self.assertIn('mount --make-private "$MNT"', text)
        self.assertNotRegex(text, r'mount[^\n]* /mnt(/|\s|$)')

    def test_host_keys_made_at_install(self):
        # The fixed ed25519 key first, then ssh-keygen -A for the rest, so no
        # sshd-keygen@ instance runs at the first boot (they race on Mageia).
        text = BOOTSTRAP.read_text()
        fixed = text.index('install -m 644 "$KEYS/ssh_host_ed25519_key.pub"')
        self.assertGreater(text.index("in_target ssh-keygen -A"), fixed)

    def test_rehearsal_runs_the_thinkpad_line(self):
        text = REHEARSAL.read_text()
        self.assertIn('bash $G/mageia-bootstrap.sh $lflag --detach $SERIAL $G $KD $HOST', text)
        self.assertIn("SERIAL=BKOMGATEST", text)


@unittest.skipUnless(BASH4, "needs bash 4 or newer")
class BootstrapDropin(Base):
    """--luks's dracut drop-in, sourced as dracut sources its configuration
    after Mageia's: systemd out of the omit, systemd and crypt added."""

    def test_dropin(self):
        text = BOOTSTRAP.read_text()
        body = re.search(r"cat >\"\$T\$SYSTEMD_DROPIN\" <<'EOF'\n(.*?)\nEOF\n", text, re.S).group(1)
        f = self.t / "99.conf"
        f.write_text(body + "\n")
        r = self.bash(f'omit_dracutmodules+=" network systemd "\nadd_dracutmodules=""\n. "{f}"\n'
                      'echo "omit=[$(echo $omit_dracutmodules)] add=[$(echo $add_dracutmodules)] items=[$(echo $install_items)]"\n',
                      shell=BASH4)
        self.assertEqual(r.returncode, 0, r.stderr)
        # crypttab by name: Mageia's dracut isn't host-only (rehearsed 2026-12-01).
        self.assertEqual(r.stdout.strip(), "omit=[network] add=[systemd crypt] items=[/etc/crypttab]")


if __name__ == "__main__":
    unittest.main()
