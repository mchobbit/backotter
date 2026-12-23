"""testvm/farm-monitor on a farm host: the panic sysctls install-sender.sh writes and
--uninstall puts back.

install-sender.sh runs whole, from a copy of its directory whose absolute paths lead into a
temporary root, with systemctl, sysctl and the like stubbed; nothing of this machine's is
read or changed."""

import os
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

MONITOR = Path(__file__).resolve().parents[2] / "farm-monitor"
BASH = shtools.bash()

KEYS = ("panic", "softlockup_panic", "hardlockup_panic", "panic_on_oops")
# What a host with nothing else setting them gets, fresh or upgraded (testvm/farm-monitor/
# README.md): the same bytes, so that a host set by hand can be compared with it.
PANIC = """\
# bko-farm (testvm/farm-monitor/install-sender.sh): a lockup or an oops
# panics, a panic reboots after 10 s; netconsole carries the panic out first.
kernel.panic = 10
kernel.softlockup_panic = 1
kernel.hardlockup_panic = 1
kernel.panic_on_oops = 1
"""
# The file of an install before 2026-12-23 (Chopin's, Cinqcent's and Copland's).
OLD_PANIC = """\
# bko-farm (testvm/farm-monitor/install-sender.sh): a lockup panics,
# a panic reboots after 10 s; netconsole carries the panic out first.
kernel.panic = 10
kernel.softlockup_panic = 1
kernel.hardlockup_panic = 1
"""

# sysctl -p FILE and -w K=V into the root's /proc/sys.
SYSCTL = """\
#!/bin/sh
[ "$1" = -q ] && shift
case $1 in
    -w) echo "$2" ;;
    -p) grep -v '^#' "$2" ;;
esac | while IFS='=' read -r k v; do
    k=$(echo $k) v=$(echo $v)
    echo "$v" >"@ROOT@/proc/sys/$(echo "$k" | tr . /)"
done
"""


@unittest.skipUnless(BASH, "needs bash 4.4 or newer")
class Sender(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix="t2farmmon-"))
        self.addCleanup(shutil.rmtree, self.root, True)
        for d in ("etc/default", "etc/sysctl.d", "etc/systemd/system", "proc/sys/kernel", "usr/local/sbin",
                  "usr/lib/sysctl.d", "var/lib/systemd/journal-upload", "bin"):
            (self.root / d).mkdir(parents=True)
        (self.root / "var/lib/systemd/journal-upload/state").touch()    # (not a first install)
        self.kernel(panic=0, softlockup_panic=0, hardlockup_panic=0, panic_on_oops=0)
        self.log = self.root / "systemctl.log"
        self.stub("id", "echo 0")
        self.stub("dpkg-query", "printf installed")
        self.stub("getent", "echo 192.0.2.1 STREAM bigfoot.local")
        self.stub("systemctl", f'echo "$*" >>"{self.log}"')
        self.stub("timeout", "exit 1")          # (the collector's port isn't asked)
        p = self.root / "bin/sysctl"
        p.write_text(SYSCTL.replace("@ROOT@", str(self.root)))
        p.chmod(0o755)
        self.src = self.root / "farm-monitor"
        shutil.copytree(MONITOR, self.src)
        sh = self.src / "install-sender.sh"
        text, n = re.subn(r"(?m)^PATH=.*$", f'PATH="{self.root}/bin:$PATH"', sh.read_text())
        assert n == 1
        sh.write_text(re.sub(r"(?<![\w.}])/(etc|proc/sys|usr/local|usr/lib|run|var/lib)/", rf"{self.root}/\1/", text))
        (self.src / "bko-netconsole").write_text("#!/bin/sh\nexit 0\n")

    def stub(self, name, body):
        p = self.root / "bin" / name
        p.write_text(f"#!/bin/sh\n{body}\n")
        p.chmod(p.stat().st_mode | stat.S_IXUSR)

    def kernel(self, **values):
        for k, v in values.items():
            (self.root / "proc/sys/kernel" / k).write_text(f"{v}\n")

    def now(self):
        return {k: (self.root / "proc/sys/kernel" / k).read_text().strip() for k in KEYS}

    def run_sender(self, *args):
        r = subprocess.run([BASH, str(self.src / "install-sender.sh"), *args], capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        return r.stdout

    @property
    def conf(self):
        return self.root / "etc/sysctl.d/91-bko-farm-panic.conf"

    SET = dict(zip(KEYS, ("10", "1", "1", "1")))

    def test_a_fresh_install_and_a_second(self):
        for _ in range(2):
            self.run_sender()
            self.assertEqual((self.conf.read_text(), self.now()), (PANIC, self.SET))

    def test_an_older_file_gains_the_key_and_keeps_its_own(self):
        """Its three read back set (from the last boot), so a rewrite of only what is 0 now
        would drop them, and the next boot with them."""
        self.conf.write_text(OLD_PANIC)
        self.kernel(panic=10, softlockup_panic=1, hardlockup_panic=1)
        self.run_sender()
        self.assertEqual((self.conf.read_text(), self.now()), (PANIC, self.SET))

    def test_another_file_decides(self):
        """All four elsewhere (Cage's 90-bko-lockup.conf): nothing is written.  One of them, off
        on purpose: that one stays off, the rest are ours."""
        other = self.root / "etc/sysctl.d/90-bko-lockup.conf"
        other.write_text("kernel.softlockup_panic = 1\nkernel.hardlockup_panic=1\n-kernel.panic = 10\nkernel/panic_on_oops = 1\n")
        self.run_sender()
        self.assertFalse(self.conf.exists())
        other.write_text("kernel.panic_on_oops = 0\n")
        out = self.run_sender()
        self.assertEqual(self.conf.read_text(), PANIC.replace("kernel.panic_on_oops = 1\n", ""))
        self.assertEqual(self.now()["panic_on_oops"], "0")
        self.assertIn(f"kernel.panic_on_oops: set by {other} (0 now); left alone", out)

    def test_set_without_a_file_or_not_in_the_kernel(self):
        self.kernel(panic=30)       # (the command line's panic=30)
        (self.root / "proc/sys/kernel/hardlockup_panic").unlink()
        out = self.run_sender()
        self.assertEqual(self.conf.read_text(),
                         PANIC.replace("kernel.panic = 10\n", "").replace("kernel.hardlockup_panic = 1\n", ""))
        self.assertIn("kernel.panic: 30 already", out)
        self.assertIn("kernel.hardlockup_panic: not in this kernel; skipped", out)

    def test_no_panic(self):
        self.run_sender("--no-panic")
        self.assertFalse(self.conf.exists())
        self.assertEqual(set(self.now().values()), {"0"})

    def test_uninstall(self):
        self.run_sender()
        self.run_sender("--uninstall")
        self.assertFalse(self.conf.exists())
        self.assertEqual(self.now(), dict.fromkeys(KEYS, "0"))


if __name__ == "__main__":
    unittest.main()
