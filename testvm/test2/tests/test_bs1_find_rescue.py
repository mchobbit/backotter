"""`backshot1 find-rescue` from either controller: the user's Mac or a Linux
machine (Bigfoot, linux-og).

On 2026-12-12, driven from Bigfoot, it first said "needs arp" (net-tools'
arp is in /usr/sbin, off user m's PATH on Debian), then hung: macOS's
`ping -W 700 -t 1` is a 700 ms wait and a 1 s timeout, but on Linux -W is
seconds (700 s an address) and -t the TTL.  These check the ping arguments
each controller gets, and the ARP cache read from macOS's arp (leading zeros
dropped), net-tools' arp and iproute2's ip neigh.

No network: ping, arp, ip, uname and ssh are fakes."""

import os
import re
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
BS1 = TESTS.parent.parent / "realworld" / "backshot1"
BASH = shutil.which("bash")

# The laptop's MACs as backshot1 has them: the first USB adapter's, and the
# A100's onboard port's.
USB = "00:e0:4c:68:23:c3"
A100 = "1c:83:41:e8:f7:38"

MAC_ARP = """\
? (192.0.2.1) at 0:11:22:33:44:55 on en0 ifscope [ethernet]
? (192.0.2.40) at 0:e0:4c:68:23:c3 on en0 ifscope [ethernet]
? (192.0.2.41) at (incomplete) on en0 ifscope [ethernet]
? (192.0.2.54) at 1c:83:41:e8:f7:38 on en0 ifscope [ethernet]
? (192.0.2.255) at ff:ff:ff:ff:ff:ff on en0 ifscope [ethernet]
"""
LINUX_ARP = """\
? (192.0.2.1) at 00:11:22:33:44:55 [ether] on enp1s0
? (192.0.2.40) at 00:e0:4c:68:23:c3 [ether] on enp1s0
? (192.0.2.41) at <incomplete> on enp1s0
? (192.0.2.54) at 1c:83:41:e8:f7:38 [ether] on enp1s0
"""
IP_NEIGH = """\
192.0.2.1 dev enp1s0 lladdr 00:11:22:33:44:55 STALE
192.0.2.40 dev enp1s0 lladdr 00:e0:4c:68:23:c3 REACHABLE
192.0.2.41 dev enp1s0  FAILED
192.0.2.42 dev enp1s0  INCOMPLETE
192.0.2.54 dev enp1s0 lladdr 1c:83:41:e8:f7:38 STALE
"""
TABLE = ["192.0.2.1 00:11:22:33:44:55", f"192.0.2.40 {USB}", f"192.0.2.54 {A100}"]


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def function(name):
    m = re.search(rf"^{re.escape(name)}\(\) {{.*?\n^}}\n", (BS1 / "backshot1").read_text(), re.M | re.S)
    assert m, f"no function {name} in backshot1"
    return m.group(0)


@unittest.skipUnless(BASH, "needs bash")
class Functions(unittest.TestCase):
    """controller_os and neigh_table on their own, PATH the fakes and /usr/bin:/bin
    (neither has arp, so the fakes alone say whether there is one)."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-fr-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        (self.t / "bin").mkdir()
        exe(self.t / "bin/uname", '#!/bin/sh\necho "$FAKE_UNAME"\n')
        self.path = f"{self.t}/bin:/usr/bin:/bin"

    def run_fn(self, script, **env):
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30,
                           env={"PATH": self.path, **env})
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def os_says(self, uname):
        out = self.run_fn(function("controller_os") + 'controller_os; echo "${PING[*]}"; echo "$PATH"', FAKE_UNAME=uname)
        ping, path = out.splitlines()
        return ping, path

    def test_macos_ping_is_as_it_was(self):
        ping, path = self.os_says("Darwin")
        self.assertEqual(ping, "ping -c 1 -W 700 -t 1")
        self.assertEqual(path, self.path)

    def test_linux_ping_waits_seconds_not_ttl(self):
        ping, path = self.os_says("Linux")
        self.assertEqual(ping, "ping -c 1 -W 1 -w 1")
        self.assertNotIn("-t", ping.split())
        self.assertNotIn("700", ping.split())
        # net-tools' arp, in /usr/sbin, comes after anything already on PATH.
        self.assertEqual(path, self.path + ":/usr/sbin:/sbin")

    def table(self, arp=None, neigh=None, uname=""):
        if arp is not None:
            (self.t / "arp.out").write_text(arp)
            exe(self.t / "bin/arp", '#!/bin/sh\n[ "$*" = -an ] || exit 2\ncat "$T/arp.out"\n')
        if neigh is not None:
            (self.t / "neigh.out").write_text(neigh)
            exe(self.t / "bin/ip", '#!/bin/sh\n[ "$*" = "-4 neigh show" ] || exit 2\ncat "$T/neigh.out"\n')
        return self.run_fn(function("arp_an") + function("neigh_table") + "neigh_table", T=str(self.t),
                           FAKE_UNAME=uname, TMPDIR=str(self.t)).splitlines()

    def test_macos_arp_gets_its_zeros_back(self):
        self.assertEqual(self.table(arp=MAC_ARP), TABLE + ["192.0.2.255 ff:ff:ff:ff:ff:ff"])

    def test_linux_arp(self):
        self.assertEqual(self.table(arp=LINUX_ARP), TABLE)

    def test_ip_neigh_where_there_is_no_arp(self):
        self.assertEqual(self.table(neigh=IP_NEIGH), TABLE)

    def test_arp_first_where_there_are_both(self):
        self.assertEqual(self.table(arp=LINUX_ARP, neigh="192.0.2.9 dev enp1s0 lladdr 00:e0:4c:68:23:c3 STALE\n"), TABLE)

    def launchd(self, arp):
        """launchctl: bootstrap writes arp.out in the job's directory (its last
        argument) from $T/launchd.out, and logs what it was asked."""
        (self.t / "launchd.out").write_text(arp)
        exe(self.t / "bin/launchctl", r"""#!/bin/sh
echo "$1 $2" >>"$T/launchctl"
case $1 in bootstrap)
    d=$(sed -n 's|.*<string>\(/[^<]*\)</string></array>.*|\1|p' "$3")
    [ -s "$T/launchd.out" ] || exit 5
    cp "$T/launchd.out" "$d/arp.out" ;;
esac
""")

    def test_macos_hidden_cache_read_by_launchd(self):
        # Homebrew bash under macOS's Local Network privacy: arp -an prints nothing.
        self.launchd(MAC_ARP)
        self.assertEqual(self.table(arp="", uname="Darwin"), TABLE + ["192.0.2.255 ff:ff:ff:ff:ff:ff"])
        calls = (self.t / "launchctl").read_text().splitlines()
        self.assertEqual([c.split()[0] for c in calls], ["bootstrap", "bootout"])
        self.assertEqual(list(self.t.glob("bko-arp.*")), [])

    def test_macos_launchd_only_when_the_cache_is_hidden(self):
        self.launchd("")
        self.assertEqual(self.table(arp=MAC_ARP, uname="Darwin"), TABLE + ["192.0.2.255 ff:ff:ff:ff:ff:ff"])
        self.assertFalse((self.t / "launchctl").exists())

    def test_macos_launchd_fails_too(self):
        self.launchd("")
        self.assertEqual(self.table(arp="", uname="Darwin"), [])

    def test_linux_empty_cache_no_launchd(self):
        self.launchd(MAC_ARP)
        self.assertEqual(self.table(arp="", uname="Linux"), [])
        self.assertFalse((self.t / "launchctl").exists())

    def test_upper_case(self):
        self.assertEqual(self.table(arp="? (192.0.2.54) at 1C:83:41:E8:F7:38 on en0 ifscope permanent [ethernet]\n"),
                         [f"192.0.2.54 {A100}"])


@unittest.skipUnless(BASH, "needs bash")
class FindRescue(unittest.TestCase):
    """backshot1 find-rescue, whole: the sweep's ping, the cache, the stick's checks."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-fr-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        (self.t / "bin").mkdir()
        (self.t / "keys").mkdir()
        for f in ("id_ed25519", "known_hosts"):
            (self.t / "keys" / f).write_text(f + "\n")
        (self.t / "state").mkdir()
        self.conf = self.t / "c.conf"
        self.conf.write_text("SOURCE_HOST=a100\nINTERNAL_SERIAL=S\nBACKUP_LABEL=mybig512\n")
        exe(self.t / "bin/uname", '#!/bin/sh\necho "$FAKE_UNAME"\n')
        # ping: logs its arguments, for the whole sweep (the other tests' is shtools.short_sweep's).
        exe(self.t / "bin/ping", '#!/bin/sh\necho "$*" >>"$T/ping"\nexit 1\n')
        exe(self.t / "bin/arp", '#!/bin/sh\ncat "$T/arp.out"\n')
        # ssh: the installed system is down (net_cidr falls back to BS1_PREFIX);
        # the address in $T/stick is the stick, every check passes there.
        exe(self.t / "bin/ssh", r"""#!/bin/sh
ip=
for a; do case $a in root@*) exit 255 ;; backotter@*) ip=${a#backotter@} ;; esac; done
echo "$ip" >>"$T/ssh"
[ "$ip" = "$(cat "$T/stick" 2>/dev/null)" ]
""")

    def run_it(self, uname, arp, stick=None):
        (self.t / "arp.out").write_text(arp)
        if stick:
            (self.t / "stick").write_text(stick + "\n")
        r = subprocess.run([BASH, str(BS1 / "backshot1"), "find-rescue"], capture_output=True, text=True, timeout=60,
                           stdin=subprocess.DEVNULL,
                           env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "T": str(self.t), "BS1_CONF": str(self.conf),
                                # (The testbed's claim: here, never on Chopin.)
                                "FARM_CLAIM_HOST": "local", "FARM_CLAIM_ID": "test", "TESTBED_CLAIM_DIR": str(self.t / "claims"),
                                "BS1_KEYS": str(self.t / "keys"), "BS1_STATE": str(self.t / "state"), "HOME": str(self.t),
                                "TMPDIR": str(self.t), "BS1_PREFIX": "192.0.2", "FAKE_UNAME": uname})
        ping = (self.t / "ping").read_text().splitlines() if (self.t / "ping").exists() else []
        ping.sort(key=lambda x: int(x.rsplit(".", 1)[1]))
        ssh = (self.t / "ssh").read_text().splitlines() if (self.t / "ssh").exists() else []
        return r, ping, ssh

    def test_from_the_mac(self):
        r, ping, ssh = self.run_it("Darwin", MAC_ARP, stick="192.0.2.54")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(ping, [f"-c 1 -W 700 -t 1 192.0.2.{i}" for i in range(1, 255)])
        self.assertIn("RESCUE=192.0.2.54", r.stdout)
        self.assertEqual((self.t / "state/rescue-ip").read_text(), "192.0.2.54\n")
        # MACS's order: the USB adapter's address is tried first.
        self.assertEqual(ssh[0], "192.0.2.40")
        self.assertNotIn("192.0.2.1", ssh)

    def test_from_linux(self):
        r, ping, ssh = self.run_it("Linux", LINUX_ARP, stick="192.0.2.40")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(ping, [f"-c 1 -W 1 -w 1 192.0.2.{i}" for i in range(1, 255)])
        self.assertIn("RESCUE=192.0.2.40", r.stdout)
        self.assertEqual((self.t / "state/rescue-ip").read_text(), "192.0.2.40\n")
        self.assertNotIn("192.0.2.1", ssh)

    def test_no_stick_among_them(self):
        r, _, ssh = self.run_it("Linux", LINUX_ARP)
        self.assertEqual(r.returncode, 1)
        self.assertIn("no rescue stick among the laptop's addresses: 192.0.2.40 (not an unlocked rescue stick)", r.stderr)
        self.assertEqual(sorted(set(ssh)), ["192.0.2.40", "192.0.2.54"])
        self.assertFalse((self.t / "state/rescue-ip").exists())

    def test_no_answer(self):
        r, _, ssh = self.run_it("Linux", "? (192.0.2.1) at 00:11:22:33:44:55 [ether] on enp1s0\n")
        self.assertEqual(r.returncode, 1)
        self.assertIn("no answer from the laptop's wired adapters on 192.0.2.0/24", r.stderr)
        self.assertEqual(ssh, [])


if __name__ == "__main__":
    unittest.main()
