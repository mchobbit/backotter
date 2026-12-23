"""testvm/farm-monitor on a farm host: the panic sysctls install-sender.sh writes and
--uninstall puts back, bko-temps' line a minute, and wear-report.py --heat, which joins
those lines with the wear log's jobs.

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

TESTVM = Path(__file__).resolve().parents[2]
MONITOR = TESTVM / "farm-monitor"
WEAR_REPORT = TESTVM / "compare" / "wear-report.py"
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

    def test_the_temperature_unit(self):
        self.run_sender()
        prog, unit = self.root / "usr/local/sbin/bko-temps", self.root / "etc/systemd/system/bko-temps.service"
        self.assertEqual(prog.read_bytes(), (MONITOR / "bko-temps").read_bytes())
        self.assertEqual(stat.S_IMODE(prog.stat().st_mode), 0o755)
        self.assertIn(f"ExecStart={prog}\n", unit.read_text())
        asked = self.log.read_text()
        self.assertIn("enable bko-temps.service\n", asked)
        self.assertIn("restart bko-temps.service\n", asked)
        self.run_sender("--uninstall")
        self.assertIn("disable --now bko-temps.service\n", self.log.read_text())
        self.assertFalse(prog.exists() or unit.exists())


@unittest.skipUnless(BASH, "needs bash 4.4 or newer")
class Temps(unittest.TestCase):
    """bko-temps over a stand-in /sys/class/hwmon, its clock and its sleep the test's."""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp(prefix="t2temps-"))
        self.addCleanup(shutil.rmtree, self.d, True)
        self.hwmon("hwmon0", "nvme", 99000)

    def hwmon(self, n, name, t):
        (self.d / n).mkdir()
        (self.d / n / "name").write_text(name + "\n")
        (self.d / n / "temp1_input").write_text(f"{t}\n")

    def temps(self, steps, sensor="hwmon3"):
        """Its output over STEPS, (minute, m°C) one a reading; its sleep makes the next step so
        and ends it after the last."""
        (self.d / "steps").write_text("".join(f"{m} {t}\n" for m, t in steps[1:]))
        (self.d / "now").write_text(steps[0][0] + "\n")
        (self.d / sensor / "temp1_input").write_text(f"{steps[0][1]}\n")
        b = self.d / "bin"
        b.mkdir()
        (b / "sleep").write_text(f"""#!/bin/sh
cd "{self.d}" && echo "$*" >>slept
[ -s steps ] || {{ kill "$PPID"; exit; }}
read -r m t <steps
sed 1d steps >s && mv s steps
echo "$m" >now; echo "$t" >{sensor}/temp1_input
""")
        (b / "hostname").write_text("#!/bin/sh\necho cinqcent\n")
        for p in b.iterdir():
            p.chmod(0o755)
        text = (MONITOR / "bko-temps").read_text()
        clock = "printf -v now '%(%Y-%m-%dT%H:%M)T' -1"
        assert text.count(clock) == 1 and "/sys/class/hwmon/" in text
        text = text.replace(clock, f'read -r now <"{self.d}/now"').replace("/sys/class/hwmon/", f"{self.d}/")
        r = subprocess.run([BASH, "-c", text], capture_output=True, text=True, timeout=60,
                           env=dict(os.environ, PATH=f"{b}{os.pathsep}{os.environ['PATH']}"))
        return r

    def test_a_line_a_minute(self):
        self.hwmon("hwmon3", "k10temp", 0)
        r = self.temps([("2026-12-23T23:58", 40000), ("2026-12-23T23:58", 45125), ("2026-12-23T23:58", 41000),
                        ("2026-12-23T23:59", 90250),
                        ("2026-12-24T00:01", 9500), ("2026-12-24T00:01", 8500), ("2026-12-24T00:02", 50000)])
        # (Each minute's own readings; the last minute, not over yet, isn't printed.)
        self.assertEqual(r.stdout, "2026-12-23T23:58:00Z cinqcent 42.0 45.1\n"
                                   "2026-12-23T23:59:00Z cinqcent 90.2 90.2\n"
                                   "2026-12-24T00:01:00Z cinqcent 9.0 9.5\n", r.stderr)
        self.assertEqual(set((self.d / "slept").read_text().split()), {"5"})

    def test_its_clock_is_utc_minutes(self):
        """The line the test above puts its own clock for."""
        self.assertIn("\nexport TZ=UTC\n", (MONITOR / "bko-temps").read_text())
        r = subprocess.run([BASH, "-c", "date -u +%FT%H:%M; export TZ=UTC; printf -v now '%(%Y-%m-%dT%H:%M)T' -1; echo \"$now\";"
                            " date -u +%FT%H:%M"], capture_output=True, text=True, timeout=30, env=dict(os.environ, TZ="Asia/Tokyo"))
        before, now, after = r.stdout.split()
        self.assertIn(now, (before, after))

    def test_no_sensor(self):
        r = subprocess.run([BASH, "-c", (MONITOR / "bko-temps").read_text().replace("/sys/class/hwmon/", f"{self.d}/")],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout), (1, ""))
        self.assertIn("no k10temp or coretemp", r.stderr)


def job(end, host, secs, tag, what="reserve 3 4 x"):
    return f"{end}\t{host}\trun-1.scope\t0\t{secs}\tnvme0n1=1000\t{what}\ttag={tag}\n"


class Heat(unittest.TestCase):
    """wear-report.py --heat."""
    TEMPS = ("Started bko-temps.service - bko-farm: the CPU temperature, a line a minute.\n"      # (systemd's own, in -u's)
             "2026-12-24T10:00:00Z cinqcent 40.0 44.0\n"
             "2026-12-24T10:01:00Z cinqcent 60.0 66.5\n"
             "2026-12-24T10:02:00Z cinqcent 80.0 91.0\n"
             "2026-12-24T10:02:00Z chopin 50.0 55.0\n")
    JOBS = (job("2026-12-24T10:02:30Z", "cinqcent", 120, "ht1:r1:debian13")        # 10:00:30-10:02:30: 30 s, 60 s, 30 s
            + job("2026-12-24T10:01:00Z", "cinqcent", 60, "stic:r1:arch")          # 10:00, whole
            + job("2026-12-24T10:01:40Z", "cinqcent", 10, "stic:r1:kali")          # within 10:01
            + job("2026-12-24T10:02:00Z", "cinqcent", 0, "stic:r1:mint22")         # no length: the minute it ended in
            + job("2026-12-24T10:02:59Z", "chopin", 30, "ht1:r1:arch")
            + job("2026-12-24T09:30:00Z", "chopin", 30, "ht1:r1:void")             # before any reading
            + job("2026-12-23T10:02:59Z", "chopin", 30, "ht1:r0:arch"))

    def setUp(self):
        self.d = Path(tempfile.mkdtemp(prefix="t2heat-"))
        self.addCleanup(shutil.rmtree, self.d, True)
        (self.d / "jobs.log").write_text(self.JOBS)

    def heat(self, *args, env=None):
        return subprocess.run([sys.executable, "-B", str(WEAR_REPORT), "--heat", *args, str(self.d)],
                              capture_output=True, text=True, timeout=60, env=env)

    def rows(self, out):
        """{(host, type): [jobs, hours, mean p50 p95 max, highest p50 p95 max]}, in the order printed."""
        return {tuple(f[:2]): [float(x) for x in f[2:]] for f in (ln.split() for ln in out.split("\n"))
                if len(f) == 10 and f[0] in ("chopin", "cinqcent")}

    def test_the_join(self):
        (self.d / "temps.log").write_text(self.TEMPS)
        r = self.heat("--since", "2026-12-24")
        self.assertEqual(r.returncode, 0, r.stderr)
        rows = self.rows(r.stdout)
        # Hottest type first (its jobs' median mean); a job's mean by its seconds in each minute.
        self.assertEqual(list(rows), [("cinqcent", "ht1"), ("cinqcent", "stic"), ("chopin", "ht1")])
        self.assertEqual(rows["cinqcent", "ht1"], [1, 0.0, 60.0, 60.0, 60.0, 91.0, 91.0, 91.0])
        self.assertEqual(rows["cinqcent", "stic"], [3, 0.0, 60.0, 80.0, 80.0, 66.5, 91.0, 91.0])
        self.assertEqual(rows["chopin", "ht1"], [1, 0.0, 50.0, 50.0, 50.0, 55.0, 55.0, 55.0])
        self.assertIn("1 jobs with no reading of their time left out", r.stdout)
        hot = r.stdout.split("hottest jobs:\n")[1].split("\n")
        self.assertEqual(hot[0], "   91.0 (mean 80.0)  cinqcent 2026-12-24T10:02:00Z 0 s stic:r1:mint22  reserve 3 4 x")
        self.assertEqual(hot[1], "   91.0 (mean 60.0)  cinqcent 2026-12-24T10:02:30Z 120 s ht1:r1:debian13  reserve 3 4 x")

    def test_its_filters(self):
        (self.d / "temps.log").write_text(self.TEMPS)
        self.assertEqual(list(self.rows(self.heat("--host", "chopin").stdout)), [("chopin", "ht1")])
        r = self.heat("--tag", "stic", "--depth", "3", "--top", "0")
        self.assertEqual(list(self.rows(r.stdout)), [("cinqcent", "stic:r1:" + g) for g in ("mint22", "kali", "arch")])
        self.assertNotIn("hottest jobs", r.stdout)
        self.assertEqual(self.heat("--since", "2026-12-25").stdout, "No jobs logged with a temperature since 2026-12-25.\n")
        self.assertEqual(self.heat("--mem").returncode, 2)

    def test_with_no_temps_log_this_hosts_journal(self):
        b = self.d / "bin"
        b.mkdir()
        (self.d / "journal").write_text(self.TEMPS)
        for name, body in (("sudo", 'shift; exec "$@"'), ("journalctl", f'echo "$*" >"{self.d}/asked"; cat "{self.d}/journal"')):
            (b / name).write_text(f"#!/bin/sh\n{body}\n")
            (b / name).chmod(0o755)
        env = dict(os.environ, PATH=f"{b}{os.pathsep}{os.environ['PATH']}")
        r = self.heat(env=env)
        self.assertEqual(len(self.rows(r.stdout)), 3, r.stdout + r.stderr)
        self.assertEqual((self.d / "asked").read_text(), "-q --no-pager -o cat -u bko-temps\n")
        (b / "journalctl").write_text("#!/bin/sh\necho no journal >&2\nexit 1\n")
        r = self.heat(env=env)
        self.assertEqual((r.returncode, r.stdout), (1, ""))
        self.assertIn(f"no temps.log in {self.d}, and no journal to read here: no journal", r.stderr)


if __name__ == "__main__":
    unittest.main()
