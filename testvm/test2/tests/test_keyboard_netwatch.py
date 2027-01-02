"""The keyboard Pis' network watchdog (testvm/realworld/backshot1/typist/netwatch).

No Pi and no network: ip, ping, arping, getent, pgrep, systemctl and the rest
are stubs that answer from files in T and log each call, and the uptime is a
file.  So each pass runs at the minute that the test says, and a restart is a
line in the log.  Only the lock is real: usbkbd's own flock."""

import fcntl
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

NETWATCH = Path(__file__).resolve().parents[2] / "realworld/backshot1/typist/netwatch"
GW, BIGFOOT = "192.0.2.1", "192.0.2.9"
WIFI = "systemctl restart wpa_supplicant.service NetworkManager.service"
REBOOT = "systemctl reboot"

# Each stub logs its call.  T/up lists what answers: "ping ADDRESS", "arping ADDRESS".
STUBS = {
    "ip": f'[ -e "$T/no-route" ] || echo "default via {GW} dev wlan0 proto dhcp src 192.0.2.5 metric 600"',
    "ping": 'for a; do l=$a; done; grep -qxF "ping $l" "$T/up"',
    "arping": 'for a; do l=$a; done; grep -qxF "arping $l" "$T/up"',
    "getent": f'[ ! -e "$T/no-names" ] && echo "{BIGFOOT} STREAM bigfoot.local"',
    "pgrep": 'exit "$(cat "$T/pgrep-rc" 2>/dev/null || echo 1)"',
    "systemctl": '[ "$1" != reboot ] || [ ! -e "$T/reboot-fails" ]',
    "journalctl": "",
    "sleep": "",
}


@unittest.skipUnless(sys.platform == "linux" and shutil.which("flock"), "the Pi's script needs Linux's tools")
class Netwatch(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        (self.t / "bin").mkdir()
        for name, body in STUBS.items():
            p = self.t / "bin" / name
            p.write_text(f'#!/bin/sh\necho "{name} $*" >>"$T/log"\n{body}\n')
            p.chmod(0o755)
        self.lock = self.t / "usbkbd.lock"
        self.up(f"ping {GW}", f"arping {GW}", f"ping {BIGFOOT}")

    def up(self, *what):
        (self.t / "up").write_text("".join(w + "\n" for w in what))

    def run_pass(self, minute, *args):
        """One pass at that minute of the uptime: what it did, and what it said."""
        (self.t / "uptime").write_text(f"{int(minute * 60)}.25 1.00\n")
        (self.t / "log").write_text("")
        r = subprocess.run(["bash", NETWATCH / "keyboard-netwatch", *args], capture_output=True, text=True, timeout=60,
                           env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "T": str(self.t),
                                "NETWATCH_STATE": str(self.t / "state"), "NETWATCH_LOCK": str(self.lock),
                                "NETWATCH_UPTIME": str(self.t / "uptime")})
        self.assertEqual(r.returncode, 0, r.stderr)
        self.said, self.out = r.stderr, r.stdout
        self.calls = (self.t / "log").read_text().splitlines()
        return [c for c in self.calls if c.startswith("systemctl ")]

    def passes(self, first, last):
        """A pass each minute: {minute: what it did}, where it did something."""
        did = {m: self.run_pass(m) for m in range(first, last + 1)}
        return {m: d for m, d in did.items() if d}

    def test_gateway_up(self):
        self.assertEqual(self.passes(1, 20), {})
        self.assertEqual(self.said, "")                  # quiet while all is well
        self.run_pass(21, "status")
        self.assertIn(f"up: answer from the gateway {GW} (ping)", self.out)

    def test_bigfoot_down_only(self):
        self.up(f"ping {GW}", f"arping {GW}")
        self.assertEqual(self.passes(1, 30), {})

    def test_gateway_that_ignores_ping(self):
        self.up(f"arping {GW}")
        self.assertEqual(self.passes(1, 30), {})
        self.assertIn(f"arping -q -f -w 3 -I wlan0 {GW}", self.calls)

    def test_gateway_down_bigfoot_up(self):
        self.up(f"ping {BIGFOOT}")
        self.assertEqual(self.passes(1, 30), {})

    def test_all_down(self):
        self.passes(1, 4)
        self.up()
        # The first pass with no answer is at minute 5: WiFi 3 minutes later, once, the Pi 10 later.
        self.assertEqual(self.passes(5, 15), {8: [WIFI], 15: [REBOOT]})
        self.assertIn("restarting the Pi", self.said)
        # The log is on the card before the restart, and the lock is held after it.
        self.assertLess(self.calls.index("journalctl --sync"), self.calls.index(REBOOT))
        self.assertEqual(self.calls[-1], "sleep 60")

    def test_just_before_the_limits(self):
        self.up()
        self.run_pass(5)
        self.assertEqual(self.run_pass(5 + 179 / 60), [])
        self.assertEqual(self.run_pass(8), [WIFI])
        self.assertEqual(self.run_pass(5 + 599 / 60), [])
        self.assertEqual(self.run_pass(15), [REBOOT])

    def test_wifi_down_no_route_no_names(self):
        self.run_pass(4)
        self.up()
        for f in ("no-route", "no-names"):
            (self.t / f).touch()
        self.assertEqual(self.passes(5, 15), {8: [WIFI], 15: [REBOOT]})
        self.assertIn(f"ping -q -c 3 -W 2 {GW}", self.calls)     # the gateway that it had
        # Bigfoot's address too is the one from the healthy pass, when its name isn't found.
        self.up(f"ping {BIGFOOT}")
        self.assertEqual(self.run_pass(16), [])
        self.run_pass(16, "status")
        self.assertIn(f"up: answer from Bigfoot, {BIGFOOT} (ping)", self.out)

    def test_recovery_resets(self):
        self.up()
        self.assertEqual(self.passes(1, 10), {4: [WIFI]})
        self.up(f"ping {GW}")
        self.assertEqual(self.run_pass(11), [])
        self.assertIn("the network is back", self.said)
        self.up()
        self.assertEqual(self.passes(12, 22), {15: [WIFI], 22: [REBOOT]})

    def test_no_fast_reboot_loop(self):
        """After a restart /run is empty and the uptime starts again: 10 minutes more, each time."""
        self.up()
        for _ in range(3):
            shutil.rmtree(self.t / "state", ignore_errors=True)
            self.assertEqual(self.passes(1, 11), {4: [WIFI], 11: [REBOOT]})

    def test_spoilt_state_starts_from_zero(self):
        self.up()
        (self.t / "state").mkdir()
        for bad in ("", "x\n", "999999\n"):
            (self.t / "state/since").write_text(bad)
            self.assertEqual(self.run_pass(20), [])
            self.assertEqual((self.t / "state/since").read_text(), "1200\n")

    def test_typing_blocks_the_restart(self):
        self.up()
        old = time.time() - 3600
        self.lock.touch()
        os.utime(self.lock, (old, old))
        with open(self.lock, "a") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            self.assertEqual(self.passes(1, 20), {4: [WIFI]})
            self.assertIn("not now: usbkbd is at work", self.said)
        self.assertEqual(self.run_pass(21), [REBOOT])

    def test_waiting_key_job_blocks_the_restart(self):
        self.up()
        for rc in ("0", "2"):                            # one is there; pgrep failed, so perhaps
            (self.t / "pgrep-rc").write_text(rc)
            self.passes(1, 12)
            self.assertIn("not now: a usbkbd command waits", self.said)
            self.assertNotIn(REBOOT, self.calls)
        (self.t / "pgrep-rc").write_text("1")
        self.assertEqual(self.run_pass(13), [REBOOT])

    def test_recent_keys_block_the_restart(self):
        self.up()
        self.passes(1, 10)
        for ago, did in ((5, []), (170, []), (-60, []), (200, [REBOOT])):
            self.lock.touch()
            os.utime(self.lock, (time.time() - ago,) * 2)
            self.assertEqual(self.run_pass(12), did, ago)

    def test_reboot_that_fails_is_tried_again(self):
        self.up()
        (self.t / "reboot-fails").touch()
        self.assertEqual(self.passes(1, 12), {4: [WIFI], 11: [REBOOT], 12: [REBOOT]})
        self.assertIn("the restart failed", self.said)

    def test_what_pgrep_looks_for(self):
        """The real pgrep finds a command that will type, and not the watchdog or a status."""
        pattern = "usbkbd +(type|key|check)"
        self.assertIn(f"pgrep -f '{pattern}'", (NETWATCH / "keyboard-netwatch").read_text())
        for cmd, hit in (("/usr/bin/python3 -I /usr/local/bin/usbkbd type --enter", True),
                         ("bash -c sleep 60; usbkbd key enter", True),
                         ("/usr/bin/python3 -I /usr/local/bin/usbkbd status", False),
                         ("/bin/bash /usr/local/sbin/keyboard-netwatch", False),
                         ("/bin/bash /usr/local/sbin/usbkbd-gadget start", False)):
            r = subprocess.run(["grep", "-qE", pattern], input=cmd, text=True)
            self.assertEqual(r.returncode == 0, hit, cmd)

    def test_units_and_settings(self):
        def text(n):
            return (NETWATCH / n).read_text()
        self.assertIn("\nOnUnitActiveSec=1min\n", text("keyboard-netwatch.timer"))
        self.assertIn("\nExecStart=/usr/local/sbin/keyboard-netwatch\n", text("keyboard-netwatch.service"))
        self.assertIn("\n[connection]\nwifi.powersave=2\n", text("90-wifi-powersave-off.conf"))
        self.assertIn("\nStorage=persistent\nSystemMaxUse=64M\n", text("90-keep-logs.conf"))
        # Its name must sort after Raspberry Pi OS's own, which keeps the logs in memory.
        self.assertGreater("90-keep-logs.conf", "40-rpi-volatile-storage.conf")


if __name__ == "__main__":
    unittest.main()
