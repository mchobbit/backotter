"""ht1.sh's boot state (script audit, issue 27): every init system it doesn't know said
"unknown init" on the source and on the restored machine alike, a PASS that compared
nothing (Void's runit, MX's sysvinit).  Now runit and Debian's sysvinit have branches, and
an init system without one is a HARNESS result that names it.

BOOTSTATE, the text ht1.sh runs in the guest, runs here in sh over a guest's /etc, /proc
and /var/service made in a temporary directory, with stub sv, ps, runlevel and date; the
driver's own lines around it in bash: no VM, no root, no host."""

import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
sys.path.insert(0, str(TESTS))
sys.path.insert(0, str(TESTS.parent))
from t2lib import rows_holt  # noqa: E402
from test_ht1_cmp import HT1, bash, function  # noqa: E402

TEXT = HT1.read_text()
BOOTSTATE = re.search(r"^BOOTSTATE='(.*?^fi)'$", TEXT, re.M | re.S).group(1)
# What the text looks at in the guest, each under the test's own root.
PATHS = re.compile(r"(?<![\w$}*/.])/(?=(?:etc|proc|var|run)/)")
TOOLS = {
    "timeout": 'shift; exec "$@"',
    "sleep": 'echo "$(($(cat "$ROOT/clock") + ${1%.*}))" > "$ROOT/clock"',
    "date": 'cat "$ROOT/clock"',
    "runlevel": 'echo "N 5"',
    "ps": ":",
    "pgrep": "exit 1",
}
# sv: SERVICE's file ROOT/sv/NAME has "STATE SINCE" (the clock's second it began at; "-": now,
# every time: a service that is started again each second).
SV = """n=${2##*/}; read -r st since < "$ROOT/sv/$n"; now=$(cat "$ROOT/clock"); [ "$since" != - ] || since=$now
case $st in
run) echo "run: $2: (pid 503) $((now - since))s; run: log: (pid 502) $((now - since))s" ;;
down) echo "down: $2: $((now - since))s, normally up; run: log: (pid 502) 99s" ;;
gone) echo "fail: $2: runsv not running" ;;
esac"""


class Guest(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="ht1-bootstate-")
        self.addCleanup(t.cleanup)
        self.root = Path(t.name)
        self.r = self.root / "R"
        (self.r / "logs").mkdir(parents=True)
        self.bin = self.root / "bin"
        self.write("clock", "100\n")
        for name, body in TOOLS.items():
            self.tool(name, body)

    def write(self, path, text, mode=0o644):
        p = self.root / path
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)
        p.chmod(mode)

    def tool(self, name, body):
        self.write(f"bin/{name}", f"#!/bin/sh\n{body}\n", 0o755)

    def runit(self, **services):
        self.write("proc/1/comm", "runit\n")
        self.tool("sv", SV)
        for n, s in services.items():
            self.write(f"sv/{n}", s + "\n")
            (self.root / "var/service" / n).mkdir(parents=True, exist_ok=True)

    def sysv(self, **scripts):
        """SCRIPTS: NAME=what its script does (exit 3, say) when asked for its status."""
        self.write("proc/1/comm", "init\n")
        (self.root / "etc/rcS.d").mkdir(parents=True, exist_ok=True)
        for i, (n, body) in enumerate(scripts.items()):
            self.write(f"etc/init.d/{n}", f'#!/bin/sh\n[ "$1" = status ] || exit 9\n{body}\n', 0o755)
            d = self.root / ("etc/rcS.d" if n.startswith("boot") else "etc/rc5.d")
            d.mkdir(parents=True, exist_ok=True)
            (d / f"S{i:02}{n}").symlink_to(self.root / "etc/init.d" / n)

    def state(self):
        p = subprocess.run(["sh", "-c", PATHS.sub(f"{self.root}/", BOOTSTATE)], capture_output=True, text=True, timeout=60,
                           env={"PATH": f"{self.bin}:/usr/bin:/bin", "ROOT": str(self.root)})
        self.err = p.stderr
        return p.stdout.splitlines()

    def driver(self, script):
        """SCRIPT after the driver's functions, its FAIL lines and RESULT line in report.txt."""
        head = "".join(re.search(rf"^{n}\(\) {{.*}}\n", TEXT, re.M).group(0) for n in ("say", "ok", "bad", "harness"))
        p = bash(f"set -uo pipefail\nR={self.r} fails=0 hfails=0 HARNESS_WHY= IMG_HARNESS= FLAKY_UNITS= gkey=k\n" + head
                 + function(HT1, "bootstate_known") + function(HT1, "bootstate_same") + script
                 + TEXT[TEXT.index("[[ -n $IMG_HARNESS ]] || ((hfails < fails))"):])
        self.assertEqual(p.stderr, "")
        return (self.r / "report.txt").read_text().splitlines()

    def verify(self, source, restored):
        """phase_verify's own lines on a source's and a restored machine's boot state."""
        self.write("R/logs/source-bootstate.txt", "".join(x + "\n" for x in source))
        self.write("restored", "".join(x + "\n" for x in restored))
        (self.r / "report.txt").unlink(missing_ok=True)
        at = TEXT.index('    bootstate "$gkey" > "$R/logs/restored-bootstate.txt"\n')
        lines = TEXT[at:TEXT.index("\n    fi\n", at) + 8]
        return self.driver(f"bootstate() {{ cat {self.root}/restored; }}\n{lines}")

    def row(self, report):
        rep = rows_holt.parse_report("\n".join(report))
        return rows_holt.classify(rep, "fail: everything kept (exit 1)", 1, 1)[:2]


class Runit(Guest):
    def test_up(self):
        self.runit(sshd="run 80", udevd="run 70")
        self.assertEqual(self.state(), ["runit"])
        self.assertEqual(self.err, "")

    def test_waits_for_the_services_of_a_new_boot(self):
        self.runit(sshd="run 95", udevd="run 99")
        self.assertEqual(self.state(), ["runit"])
        self.assertEqual(self.err, "bootstate: waited 10 s for runit\n")

    def test_what_is_not_up(self):
        self.runit(sshd="run 20", crash="run -", dying="down -", stopped="down 20", orphan="gone 0")
        self.assertEqual(self.state(), ["runit", "down crash", "down dying", "down orphan", "down stopped"])
        self.assertEqual(self.err, "bootstate: waited 60 s for runit\n")

    def test_one_that_stays_down_is_not_waited_for(self):
        # Peppermint's smartmontools, with no disk for it, runs `sv d` on itself.
        self.runit(sshd="run 20", smartmontools="down 80", late="down 96")
        self.assertEqual(self.state(), ["runit", "down late", "down smartmontools"])
        self.assertEqual(self.err, "bootstate: waited 6 s for runit\n")

    def test_a_service_in_two_places_is_one(self):
        self.runit(sshd="down 20")
        (self.root / "etc/service").mkdir(parents=True)
        (self.root / "etc/service/sshd").symlink_to(self.root / "var/service/sshd")
        self.assertEqual(self.state(), ["runit", "down sshd"])


class Sysv(Guest):
    def test_each_script_by_its_status(self):
        self.sysv(bootmisc="exit 0", cron="exit 0", smartd="exit 3", kmod="echo usage; exit 1")
        self.assertEqual(self.state(), ["sysv-rc runlevel 5", "down kmod", "down smartd"])
        self.assertEqual(self.err, "")

    def test_all_up(self):
        self.sysv(cron="exit 0")
        self.assertEqual(self.state(), ["sysv-rc runlevel 5"])

    def test_waits_for_rc_and_for_a_settled_answer(self):
        # rc runs until the clock says 103; cron is up from 110 on.
        self.sysv(cron='[ "$(cat "$ROOT/clock")" -ge 110 ] || exit 3')
        self.tool("ps", '[ "$(cat "$ROOT/clock")" -ge 103 ] || echo "/bin/sh $ROOT/etc/init.d/rc 5"')
        self.assertEqual(self.state(), ["sysv-rc runlevel 5"])
        self.assertEqual(self.err, "bootstate: waited 3 s for rc\n")

    def test_waits_for_the_runlevel(self):
        self.sysv(cron="exit 0")
        self.tool("runlevel", '[ "$(cat "$ROOT/clock")" -ge 102 ] && echo "N 5" || echo unknown')
        self.assertEqual(self.state(), ["sysv-rc runlevel 5"])


class Compared(Guest):
    """What the driver says of the two states, and what the row then is."""

    def test_a_service_only_the_restored_machine_lacks_is_a_fail(self):
        for init in ("runit", "sysv-rc runlevel 5"):
            with self.subTest(init=init):
                rep = self.verify([init, "down kmod"], [init, "down cron", "down kmod"])
                self.assertEqual(rep, [f"FAIL boot state: source {init} down kmod , restored {init} down cron down kmod ", "RESULT: FAIL (1)"])
                self.assertEqual(self.row(rep), ("FAIL", "fail"))
                self.assertEqual(self.verify([init, "down kmod"], [init, "down kmod"]), [f"PASS boot state as the source's ({init})", "RESULT: PASS"])

    def test_a_runlevel_or_init_system_of_its_own_is_a_fail(self):
        for restored in ("sysv-rc runlevel 2", "unknown init: init (/usr/lib/sysvinit/init)", ""):
            self.assertEqual(self.verify(["sysv-rc runlevel 5"], [restored])[-1], "RESULT: FAIL (1)", restored)

    def test_an_unknown_init_system_is_the_harness_s(self):
        self.write("proc/1/comm", "newinit\n")
        (self.root / "proc/1/exe").symlink_to("/usr/bin/newinit")
        state = self.state()
        self.assertEqual(state, ["unknown init: newinit (/usr/bin/newinit)"])
        self.write("R/logs/source-bootstate.txt", state[0] + "\n")
        said = "the source's boot state: unknown init: newinit (/usr/bin/newinit): ht1.sh's BOOTSTATE has no branch for this init system"
        for rep in (self.driver('bootstate_known "$R/logs/source-bootstate.txt" || echo stopped >> "$R/stopped"\n'), self.verify(state, state)):
            self.assertEqual(rep, ["FAIL " + said, f"RESULT: FAIL (1; harness: {said})"])
            self.assertEqual(self.row(rep), ("HARNESS", "harness"))
        self.assertTrue((self.r / "stopped").exists())

    def test_no_answer_is_the_harness_s(self):
        rep = self.verify([], [])
        self.assertEqual(self.row(rep), ("HARNESS", "harness"), rep)

    def test_the_source_phase_stops_there(self):
        self.assertIn('    bootstate "$gkey" > "$R/logs/source-bootstate.txt"\n'
                      '    bootstate_known "$R/logs/source-bootstate.txt" || { vm_down "$gkey"; return; }\n', TEXT)

    def test_a_service_known_to_lose_some_boots(self):
        # Peppermint's bluetooth and lightdm, when they come before dbus's supervisor.
        case = TEXT[TEXT.index('\nFLAKY_UNITS=""\n'):]
        case = case[:case.index("\nesac\n") + 6]
        said = "runit|down bluetooth|down cups|down lightdm|down smartmontools"
        for guest, left in (("peppermint", ["runit", "down cups", "down smartmontools"]), ("void-musl", said.split("|"))):
            with self.subTest(guest=guest):
                (self.r / "logs/bootstate-raw.txt").unlink(missing_ok=True)
                p = bash(f"set -uo pipefail\nG={guest} R={self.r} BOOTSTATE=x\nsshk() {{ tr '|' '\\n' <<< '{said}'; }}\n" + case
                         + function(HT1, "bootstate") + "bootstate k\n")
                self.assertEqual((p.stdout.splitlines(), p.stderr), (left, ""))
                self.assertEqual((self.r / "logs/bootstate-raw.txt").exists(), guest == "peppermint")

    def test_mageia_s_mdmonitor(self):
        """systemd's race for the PID file of a monitor that ends at once: up on the source, failed on the restored disk."""
        case = TEXT[TEXT.index('\nFLAKY_UNITS=""\n'):TEXT.index("\nbootstate() {\n") + 1]
        both, sensors = "degraded|lm_sensors.service|mdmonitor.service", "degraded|lm_sensors.service"
        for guest, said, left in (("mageia10-luks", both, sensors), ("mageia10", both, sensors), ("mageia10-luks", "degraded|mdmonitor.service", "running"),
                                  ("mageia10", "degraded|sshd.service|mdmonitor.service", "degraded|sshd.service"), ("fedora44-uefi", both, both)):
            with self.subTest(guest=guest, said=said):
                p = bash(f"set -uo pipefail\nG={guest} R={self.r} BOOTSTATE=x\nsshk() {{ tr '|' '\\n' <<< '{said}'; }}\n" + case
                         + function(HT1, "bootstate") + "bootstate k\n")
                self.assertEqual((p.stdout.splitlines(), p.stderr), (left.split("|"), ""))

    def test_the_others_are_known(self):
        for s in ("running", "degraded", "easyos-init", "66", "openrc", "dinit", "s6", "shepherd", "rc.d-chkconfig runlevel 3",
                  "slackware-rc runlevel 3", "runit", "sysv-rc runlevel 5"):
            self.assertEqual(self.verify([s], [s])[-1], "RESULT: PASS", s)


if __name__ == "__main__":
    unittest.main()
