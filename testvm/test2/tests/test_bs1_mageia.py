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
import signal
import stat
import subprocess
import sys
import tempfile
import time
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

sys.path.insert(0, str(TESTS))
import shtools  # noqa: E402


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
        return self.bash(f'SOURCE_HOST=a100\nSHOREWALL_ETC="{self.t}/etc"\n{lib}\nshorewall_open shorewall\n')

    def test_first_and_second(self):
        r = self.run_open()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.d / "rules.backshot1").read_text(),
                         "# BackShot1 (bs1-adopt): ssh, and the mDNS answers for a100.local\n"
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
    """sysconfig_hostname: an /etc/sysconfig/network HOSTNAME= gets the name too;
    no such line, or another distro, is left alone."""

    def run_it(self, distro, text):
        f = self.t / "network"
        f.write_text(text)
        r = self.bash(f'distro={distro}\nSOURCE_HOST=a100\nSYSCONFIG_NETWORK="{f}"\n{function(ADOPT, "sysconfig_hostname")}\nsysconfig_hostname\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        return f.read_text()

    def test_rewritten(self):
        self.assertEqual(self.run_it("mageia", "NETWORKING=yes\nHOSTNAME=localhost\n"), "NETWORKING=yes\nHOSTNAME=a100\n")

    def test_left_alone(self):
        self.assertEqual(self.run_it("mageia", "NETWORKING=yes\n"), "NETWORKING=yes\n")
        self.assertEqual(self.run_it("fedora", "HOSTNAME=x\n"), "HOSTNAME=x\n")

    def test_called_after_hostnamectl(self):
        self.assertIn("hostnamectl set-hostname \"$SOURCE_HOST\"\n        sysconfig_hostname", function(ADOPT, "set_hostname"))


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
        # Not KaOS (whose image lk_current_image takes first, LK_BOOT's).
        r = self.bash(f"lk_sdbootutil() {{ return 1; }}\nlk_kaos() {{ return 1; }}\nLK_BOOT=/boot\n{lib}\nlk_current_image\n")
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

    def test_rehearsal_runs_the_a100_line(self):
        text = REHEARSAL.read_text()
        self.assertIn('bash $G/mageia-bootstrap.sh $lflag --detach $SERIAL $G $KD $HOST', text)
        self.assertIn("SERIAL=BKOMGATEST", text)

    def test_rehearsal_sshd_T_apart_and_case_blind(self):
        # sshd -T's line in a file of its own, matched in any case: in the
        # file with sshd_config's first lines, a case-blind match could take
        # adopt's own "PermitRootLogin without-password" line.
        text = REHEARSAL.read_text()
        self.assertIn("""on root 'sshd -T | grep -i "^permitrootlogin"' >"$W/$n-sshd.txt" 2>&1 || true""", text)
        self.assertIn("""grep -qix 'permitrootlogin without-password' '$W/$n-sshd.txt'""", text)
        cap = next(x for x in text.splitlines() if '>"$W/$n-adopted.txt"' in x)
        self.assertNotIn("sshd -T", cap)

    def test_rehearsal_stops_a_run_first(self):
        text = REHEARSAL.read_text()
        self.assertLess(text.index("couldn't seed the oldos"), text.index('kill "\\$(cat /run/bko-mageia/pid)"'))
        self.assertLess(text.index("^exit 143 after "), text.index('>"$W/detach.txt"'))


@unittest.skipUnless(BASH, "needs bash")
class Stopped(Base):
    """mageia-bootstrap.sh stopped by a signal while it installs: the install
    and what it started are ended and gone before the cleanup and the exit
    file, whose status is 128 and the signal's number."""

    # The script from its state to its traps, then install_steps (STEPS).
    def script(self, steps):
        text = BOOTSTRAP.read_text()
        a, b = text.index('DISK="" R=$MNT/root'), text.index("# --- Where we are")
        return (f'die() {{ echo "bootstrap: $*" >&2; exit 1; }}\nSTATE="{self.t}/state" MNT="{self.t}/state/mnt" INPUTS="{self.t}/inputs" ISO=x.iso\n'
                f'{text[a:b]}\ninstall_steps() {{\n{steps}\n}}\nrun_steps\necho went-on\n')

    def start(self, steps):
        for d in ("state", "inputs"):
            (self.t / d).mkdir(exist_ok=True)
        (self.t / "state/install.log").write_text("log\n")
        for tool in ("findmnt", "losetup"):      # (macOS has none)
            exe(self.bin / tool, "#!/bin/sh\nexit 1\n")
        p = subprocess.Popen([BASH, "-c", "set -euo pipefail\n" + self.script(steps)], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                             start_new_session=True, env={"PATH": f"{self.bin}:/usr/bin:/bin:/usr/sbin:/sbin", "LC_ALL": "C", "HOME": str(self.t)})
        self.addCleanup(p.stdout.close)
        self.addCleanup(lambda: p.poll() is None and p.kill())
        return p

    def wait_for(self, name):
        for _ in range(300):
            if (self.t / name).exists():
                return
            time.sleep(0.1)
        self.fail(f"no {name}")

    def gone(self, name):
        pid = int((self.t / name).read_text())
        for _ in range(200):
            try:
                os.kill(pid, 0)
            except ProcessLookupError:
                return
            time.sleep(0.1)
        self.fail(f"{name} runs on")

    # A foreground pipeline (urpmi's place), whose end takes a second.
    def steps(self):
        (self.t / "urpmi.sh").write_text(
            f"trap 'sleep 1; echo cleanup >>\"{self.t}/order\"; if [ -e \"{self.t}/state/exit\" ]; then echo late >>\"{self.t}/order\"; fi' EXIT\n"
            "trap 'exit 143' TERM\n"
            f"echo $$ >\"{self.t}/urpmi\"; sleep 300 & echo $! >\"{self.t}/child\"; touch \"{self.t}/up\"; wait\n"
            f"echo finished >>\"{self.t}/order\"\n")
        return f'{BASH} "{self.t}/urpmi.sh" | cat\necho next >>"{self.t}/order"'

    def test_signals(self):
        for sig, rc in ((signal.SIGTERM, 143), (signal.SIGHUP, 129), (signal.SIGINT, 130)):
            with self.subTest(sig=sig):
                for name in ("up", "order", "state/exit"):
                    (self.t / name).unlink(missing_ok=True)
                p = self.start(self.steps())
                self.wait_for("up")
                os.kill(p.pid, sig)
                out = p.communicate(timeout=90)[0]
                self.assertEqual(p.returncode, rc, out)
                self.assertIn("mageia-bootstrap: stopping the install", out)
                self.assertIn(f"mageia-bootstrap: FAILED (exit {rc})", out)
                self.assertNotIn("went-on", out)
                self.assertEqual((self.t / "state/exit").read_text(), f"{rc}\n")
                self.assertEqual((self.t / "order").read_text(), "cleanup\n", "ended before the exit file, and nothing after it ran")
                self.assertTrue(list((self.t / "inputs").glob(f"install-*-exit{rc}.log")))
                self.gone("urpmi")
                self.gone("child")

    def test_a_group_of_its_own_for_all_of_it(self):
        # kill -TERM -STEPS_PID reaches pipelines, substitutions and subshells.
        p = self.start(f'ps -o pgid= -p $$ | tr -d " "\n{BASH} -c \'ps -o pgid= -p $$\' | tr -d " "\nx=$({BASH} -c \'ps -o pgid= -p $$\'); echo $x\n'
                       f'({BASH} -c \'ps -o pgid= -p $$\'; true) | tr -d " "\n')
        own, *rest = p.communicate(timeout=90)[0].split()[:-1]
        self.assertEqual(len(rest), 3)
        self.assertEqual(len(set(rest)), 1, rest)
        self.assertNotEqual(own, rest[0])

    def test_a_failure_keeps_its_status_and_takes_what_it_left(self):
        for steps, rc in (("exit 1", 1), (f"{BASH} -c 'exit 5'\necho not-reached", 5), (f"x=$({BASH} -c 'exit 6')\necho not-reached", 6)):
            with self.subTest(steps=steps):
                p = self.start(f"sleep 300 </dev/null >/dev/null 2>&1 &\necho $! >\"{self.t}/child\"\n{steps}")
                out = p.communicate(timeout=90)[0]
                self.assertEqual(p.returncode, rc, out)
                self.assertIn(f"FAILED (exit {rc})", out)
                self.assertNotRegex(out, "not-reached|went-on")
                self.assertEqual((self.t / "state/exit").read_text(), f"{rc}\n")
                self.gone("child")

    def test_success_goes_on(self):
        p = self.start("true")
        out = p.communicate(timeout=90)[0]
        self.assertEqual((p.returncode, out), (0, "went-on\n"))
        self.assertEqual((self.t / "state/exit").read_text(), "0\n")

    def test_all_that_writes_is_in_it(self):
        text = BOOTSTRAP.read_text()
        self.assertTrue(text.endswith('echo "BKO-MAGEIA-INSTALL-OK"\n}\n\nrun_steps\n'))
        steps = text.index("\ninstall_steps() {\n")
        self.assertLess(text.index("trap 'exit 143' TERM"), steps)
        for what in ("mount -o loop,ro", "wipefs -aq", "dd if=/dev/zero", "luksFormat", "live urpmi --urpmi-root", "efibootmgr -q -b"):
            self.assertGreater(text.index(what), steps, what)


@unittest.skipUnless(BASH, "needs bash")
class LuksGuest(Base):
    """The mageia10-luks guest (F11 route 1): make-mageia-luks.sh around the
    rehearsal's MAGEIA_GUEST mode, which a rehearsal never enters."""

    TESTVM = REALWORLD.parent
    MAKE = TESTVM / "make-mageia-luks.sh"

    def qemu_argv(self, guest, what="rescue"):
        """vm()'s QEMU command line, the rehearsal's head run for real with GUEST."""
        text = REHEARSAL.read_text()
        head = re.search(r"^SERIAL=BKOMGATEST.*?^fi\n", text, re.M | re.S).group(0)
        exe(self.bin / "qemu-system-x86_64", f"#!/bin/sh\nprintf '%s\\n' \"$@\" >{self.log}\n")
        r = self.bash(f"""LUKS=yes W={self.t} OVMF=/o BIG=big PORT=2993 INTERNAL=/i.qcow2
{f'MAGEIA_GUEST={guest}' if guest else ''}
{head}
{function(REHEARSAL, 'vm')}
vm rescue {what}
wait
echo "$HOST $TDEV $SIZE"
""")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip(), self.logged()

    @staticmethod
    def devices(argv):
        return [b for a, b in zip(argv, argv[1:]) if a in ("-device", "-netdev")]

    def test_rehearsal_unchanged(self):
        names, argv = self.qemu_argv("")
        self.assertEqual(names, "mgatest nvme0n1 40G")
        self.assertEqual(self.devices(argv), [
            "qemu-xhci,id=usb", "virtio-rng-pci", "nvme,drive=internal,serial=BKOMGATEST",
            "usb-storage,bus=usb.0,drive=stick,bootindex=1", "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512",
            "user,id=n,hostfwd=tcp:127.0.0.1:2993-:22", "virtio-net-pci,netdev=n"])

    def test_guest_hardware(self):
        names, argv = self.qemu_argv("mageia10-luks")
        self.assertEqual(names, "mageia10-luks vda 32G")
        self.assertEqual(self.devices(argv)[:5], [
            "user,id=n,hostfwd=tcp:127.0.0.1:2993-:22", "virtio-net-pci,netdev=n,addr=0x2",
            "qemu-xhci,id=usb", "virtio-rng-pci", "virtio-blk-pci,drive=internal,serial=BKOMGATEST"])

    def test_guest_mode_stops_before_the_boots(self):
        text = REHEARSAL.read_text()
        stop = text.index("    echo INSTALLED\n    exit 0\nfi\n")
        self.assertLess(stop, text.index("\nadopt() {"))
        self.assertLess(stop, text.index("== mageia-typed"))
        self.assertIn('kargs="console=tty0 console=ttyS0,115200n8 plymouth.enable=0 rd.plymouth=0"', text)
        self.assertIn("MAGEIA_GUEST goes with --luks", text)

    def test_guest_mode_needs_luks(self):
        text = REHEARSAL.read_text()
        head = re.search(r"^SERIAL=BKOMGATEST.*?^fi\n", text, re.M | re.S).group(0)
        r = self.bash(f"LUKS=no MAGEIA_GUEST=mageia10-luks\n{head}")
        self.assertEqual(r.returncode, 2, r.stderr)

    def test_builder_parses(self):
        for f in (self.MAKE, REHEARSAL, self.TESTVM / "rebuild-one.sh"):
            r = subprocess.run([BASH, "-n", str(f)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)

    def test_builder_refuses(self):
        for args, why in ((["mageia10", "/x", "/y", "/z"], "NAME is mageia10-luks"),
                          (["mageia10-luks", "/nonexistent.iso", "/y", "/z"], "no such ISO"),
                          (["mageia10-luks"], "usage:")):
            r = subprocess.run([BASH, str(self.MAKE), *args], capture_output=True, text=True)
            self.assertEqual(r.returncode, 1)
            self.assertIn(why, r.stderr)

    def test_rebuild_one(self):
        r = subprocess.run([BASH, str(self.TESTVM / "rebuild-one.sh"), "--inputs", "mageia10-luks"],
                           capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stdout.split("\n")[:-1]),
                         (0, ["own mageia10-luks", "own mageia10", "uses mageia10-rescue"]), r.stderr)

    def test_the_prompt_is_one_console_boot_answers(self):
        src = (self.TESTVM / "console-boot.py").read_text()
        pat = re.search(r'PROMPT = re\.compile\(rb"(.*)"\)', src).group(1)
        self.assertRegex("Please enter passphrase for disk QEMU (crypt_root): (press TAB for no echo) ", pat)

    GOOD = r"""+ exec
+ systemctl is-system-running --wait
degraded
+ systemctl --failed --no-legend --plain
mdmonitor.service loaded failed failed Software RAID
+ uname -r
6.18.60-desktop-1.mga10
+ cat /proc/cmdline
BOOT_IMAGE=/vmlinuz root=UUID=1 ro rd.luks.uuid=ab-1 noiswmd console=tty0 console=ttyS0,115200n8 plymouth.enable=0 rd.plymouth=0
+ hostname
mageia10-luks
+ efibootmgr -v
BootCurrent: 0004
BootOrder: 0004,0000
Boot0000* UiApp	FvVol(7cb8)
Boot0004* mageia	HD(1,GPT,ab,0x800,0x96000)/File(\EFI\mageia\grubx64.efi)
+ findmnt -nvo SOURCE,FSTYPE /
/dev/mapper/crypt_root ext4
+ findmnt -nvo SOURCE,FSTYPE /boot
/dev/vda2 ext4
+ findmnt -nvo SOURCE,FSTYPE /boot/EFI
/dev/vda1 vfat
+ cryptsetup status crypt_root
/dev/mapper/crypt_root is active and is in use.
  type:    LUKS2
  device:  /dev/vda3
+ cat /etc/crypttab
crypt_root UUID=ab-1 none luks
++ uname -r
+ lsinitrd -m /boot/initrd-6.18.60-desktop-1.mga10.img
dracut modules:
systemd
crypt
+ systemctl get-default
multi-user.target
+ urpmq --list-media active
Core Release
Core Updates
+ sed -nE 's/^((root|tester):.{3}).*/\1/p' /etc/shadow
root:$6$
tester:$6$
"""

    def judge(self, text):
        f = self.t / "check-boot.txt"
        f.write_text(text)
        r = subprocess.run(["python3", "-I", str(self.TESTVM / "mageia" / "check_luks_boot.py"), str(f)],
                           capture_output=True, text=True)
        return r.returncode, r.stderr

    def test_check_boot(self):
        self.assertEqual(self.judge(self.GOOD), (0, ""))

    def test_check_boot_failures(self):
        for old, new, why in (("mdmonitor.service", "sshd.service", "failed units: sshd.service"),
                              ("BootCurrent: 0004", "BootCurrent: 0000", "not booted through"),
                              ("crypt_root UUID=ab-1 none luks", "luks-ab UUID=ab-1 none luks", "crypttab has no"),
                              ("\nsystemd\n", "\n", "no systemd module"), ("\ncrypt\n", "\n", "no crypt module"),
                              ("type:    LUKS2", "type:    LUKS1", "vda3's LUKS2"),
                              ("rd.luks.uuid=ab-1 ", "", "no rd.luks.uuid="),
                              ("root:$6$", "root:*", "root has no password"),
                              ("\ndegraded\n", "\nstarting\n", "didn't finish"),
                              ("Core Updates\n", "", "no online medium Core Updates")):
            self.assertIn(old, self.GOOD)
            rc, err = self.judge(self.GOOD.replace(old, new))
            self.assertEqual(rc, 1, why)
            self.assertIn(why, err)
        self.assertEqual(self.judge("")[0], 1)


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


@unittest.skipUnless(BASH, "needs bash")
class SecureBoot(shtools.SecureBootRead, unittest.TestCase):
    """mageia-bootstrap.sh's Secure Boot refusal (secure_boot_on, run on the
    rescue stick, whose od is uutils'): fails closed; the variable under
    EFI_GLOBAL_VARIABLE's GUID (a wrong one hid it before); checked once
    efivarfs is mounted, before the disk is erased."""
    SB_TEXT = BOOTSTRAP.read_text()
    SB_ASSIGN = "SECURE_BOOT_VAR="
    SB_CALL = 'if secure_boot_on "$SECURE_BOOT_VAR"; then\n    die "Secure Boot is on'
    SB_AFTER = ("findmnt -rn /sys/firmware/efi/efivars >/dev/null || mount -t efivarfs",)
    SB_BEFORE = ('say "erasing $DISK"',)

    def sb_body(self):
        return function(BOOTSTRAP, "secure_boot_on")

    def sb_run(self, v, first):
        return shtools.sb_check(function(BOOTSTRAP, "die") + self.sb_body(), v, first, bash=BASH)


if __name__ == "__main__":
    unittest.main()
