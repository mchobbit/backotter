"""The rescue stick's force-screen (docs/design/plymouth.md, "No display found: the picture
is turned on"): when the kernel finds no display on any port, the HDMI, DVI and VGA ports are
turned on; its unit and its udev rule.

The script runs in sh on a fake /sys/class/drm.  The kernel's part is played by fakes of the
commands the script runs: cat, reading a port's status, answers as the kernel does after a
word was written there ("on": connected; "detect": what is really plugged in); sleep doesn't
wait, but runs the test's own step for that wait (a monitor found late, a second card).  So a
status file holds the last word written to it, or its first state when none was.  Nothing here
touches the machine's own /sys.  Runs anywhere with sh and python3."""

import os
import re
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
STICK = REPO / "stick"
LAYER = STICK / "layer"
SCRIPT = LAYER / "usr" / "lib" / "backotter" / "force-screen"
UNIT = LAYER / "etc" / "systemd" / "system" / "backotter-force-screen.service"
RULE = LAYER / "etc" / "udev" / "rules.d" / "62-backotter-force-screen.rules"
BUILD = STICK / "build-backotter-layer.sh"
DOC = REPO / "docs" / "design" / "plymouth.md"
SH = shutil.which("sh")
SCREEN = "BOOT_IMAGE=/casper/vmlinuz quiet splash loglevel=3 plymouth.splash=bko ---"

CAT = r'''#!/bin/sh
case $1 in */status) ;; *) exec /bin/cat "$@" ;; esac
[ -e "$1" ] || exit 1
d=${1%/status}
read -r w <"$1"
case $w in
    on | on-digital)
        [ ! -e "$T/term-at-on" ] || { rm "$T/term-at-on"; kill -TERM "$(/bin/cat "$T/pid")"; }
        if [ -e "$d/refuses" ]; then echo disconnected; else echo connected; fi ;;
    detect) if [ -e "$d/real" ]; then /bin/cat "$d/real"; else echo disconnected; fi ;;
    *) echo "$w" ;;
esac
'''
SLEEP = r'''#!/bin/sh
echo "sleep $1" >>"$T/log"
echo "$PPID" >"$T/pid"
n=$(grep -c "^sleep" "$T/log")
[ ! -e "$T/step$n" ] || . "$T/step$n"
'''
UDEVADM = '#!/bin/sh\necho "udevadm $*" >>"$T/log"\nexit "${UDEVADM_RC:-0}"\n'


@unittest.skipUnless(SH, "needs sh")
class Base(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bko-screen-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.drm = self.t / "drm"
        self.state = self.t / "run"
        self.drm.mkdir()
        (self.drm / "version").write_text("drm 1.1.0 20060810\n")
        (self.t / "bin").mkdir()
        for name, text in (("cat", CAT), ("sleep", SLEEP), ("udevadm", UDEVADM)):
            p = self.t / "bin" / name
            p.write_text(text)
            p.chmod(p.stat().st_mode | stat.S_IXUSR)
        self.cmdline = SCREEN

    def port(self, name, status="disconnected", real=None):
        """A port; real: what the kernel finds there when it looks again."""
        d = self.drm / name
        d.mkdir(exist_ok=True)
        (self.drm / name.split("-")[0]).mkdir(exist_ok=True)
        (d / "status").write_text(status + "\n")
        if real:
            (d / "real").write_text(real + "\n")
        return d

    def step(self, n, text):
        """Shell lines run during the n-th wait ($D: the fake /sys/class/drm)."""
        (self.t / f"step{n}").write_text(f"D='{self.drm}'\n{text}\n")

    def run_it(self, *args, **env):
        (self.t / "cmdline").write_text(self.cmdline + "\n")
        (self.t / "log").write_text("")
        e = dict(os.environ, PATH=f"{self.t}/bin:{os.environ['PATH']}", T=str(self.t),
                 BKO_SCREEN_DRM=str(self.drm), BKO_SCREEN_CMDLINE=str(self.t / "cmdline"),
                 BKO_SCREEN_RUN=str(self.state), **env)
        r = subprocess.run([SH, str(SCRIPT), *args], capture_output=True, text=True, timeout=30, env=e)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.log = (self.t / "log").read_text().splitlines()
        return r.stdout

    def words(self):
        return {p.parent.name: p.read_text().strip() for p in sorted(self.drm.glob("*/status"))}

    def forced(self):
        f = self.state / "forced"
        return f.read_text().split() if f.exists() else []

    def done(self):
        return (self.state / "done").exists()


class Acts(Base):
    def test_g3(self):
        # The PC it was made for: one Intel card, two HDMI ports, both "disconnected".
        self.port("card1-HDMI-A-1")
        self.port("card1-HDMI-A-2")
        out = self.run_it()
        self.assertEqual(self.words(), {"card1-HDMI-A-1": "on", "card1-HDMI-A-2": "on"})
        self.assertEqual(out, "No display was found: the picture was turned on at card1-HDMI-A-1 and card1-HDMI-A-2 "
                              "(bko.no-force-screen on the kernel's command line stops this).\n")
        self.assertEqual(self.forced(), ["card1-HDMI-A-1", "card1-HDMI-A-2"])
        self.assertFalse(self.done())
        # A wait, udev's other drivers (with a limit), the new look, a wait.
        self.assertEqual(self.log, ["sleep 3", "udevadm settle --timeout=30", "sleep 2"])
        # Its own ports' change starts it anew: nothing more, no wait, no second line.
        self.assertEqual(self.run_it(), "")
        self.assertEqual(self.log, [])
        self.assertEqual(self.words(), {"card1-HDMI-A-1": "on", "card1-HDMI-A-2": "on"})

    def test_which_ports_and_which_word(self):
        on = {"card0-HDMI-A-1": "on", "card0-HDMI-B-1": "on-digital", "card0-DVI-I-1": "on-digital",
              "card0-DVI-D-1": "on", "card0-DVI-A-1": "on", "card1-VGA-1": "on"}
        never = ["card0-eDP-1", "card0-LVDS-1", "card0-DSI-1", "card0-DPI-1", "card0-Writeback-1", "card0-Virtual-1",
                 "card0-TV-1", "card0-Composite-1", "card0-SVIDEO-1", "card0-Component-1", "card0-DIN-1",
                 "card0-SPI-1", "card0-USB-1", "card0-Unknown-1"]
        for p in list(on) + never:
            self.port(p)
        self.port("card0-DP-1")
        out = self.run_it()
        want = dict(on, **{p: "disconnected" for p in never})
        want["card0-DP-1"] = "detect"           # looked at again, never turned on
        self.assertEqual(self.words(), want)
        self.assertEqual(sorted(self.forced()), sorted(on))
        for p in on:
            self.assertIn(p, out)
        self.assertEqual(len(out.splitlines()), 1)

    def test_a_writeback_or_unknown_state_is_no_display(self):
        self.port("card0-Writeback-1", "connected")
        self.port("card0-VGA-1", "unknown")
        self.run_it()
        self.assertEqual(self.words(), {"card0-Writeback-1": "connected", "card0-VGA-1": "on"})

    def test_all_cards_without_a_display(self):
        self.port("card0-HDMI-A-1")
        self.port("card1-DVI-D-1")
        self.port("card10-VGA-1")
        self.run_it()
        self.assertEqual(self.words(), {"card0-HDMI-A-1": "on", "card1-DVI-D-1": "on", "card10-VGA-1": "on"})

    def test_a_second_card_during_the_wait_counts(self):
        self.port("card0-HDMI-A-1")
        self.step(1, 'mkdir "$D/card1-VGA-1"; echo disconnected >"$D/card1-VGA-1/status"')
        self.run_it()
        self.assertEqual(self.words(), {"card0-HDMI-A-1": "on", "card1-VGA-1": "on"})

    def test_a_card_after_it_acted(self):
        # A driver later still, with no display either: its ports too.
        self.port("card0-HDMI-A-1")
        self.run_it()
        self.port("card1-VGA-1")
        out = self.run_it()
        self.assertEqual(self.words(), {"card0-HDMI-A-1": "on", "card1-VGA-1": "on"})
        self.assertIn(" turned on at card1-VGA-1 (", out)
        self.assertEqual(self.forced(), ["card0-HDMI-A-1", "card1-VGA-1"])

    def test_udev_still_busy_or_absent(self):
        self.port("card0-HDMI-A-1")
        self.run_it(UDEVADM_RC="1")
        self.assertEqual(self.words(), {"card0-HDMI-A-1": "on"})

    def test_a_port_the_driver_keeps_off_goes_back_to_detect(self):
        (self.port("card0-HDMI-A-1") / "refuses").touch()
        self.assertEqual(self.run_it(), "")
        self.assertEqual(self.words(), {"card0-HDMI-A-1": "detect"})
        # One try: the next event doesn't start it all again.
        self.assertEqual(self.run_it(), "")
        self.assertEqual(self.log, [])

    def test_a_restart_waits_until_the_ports_are_done(self):
        # The first port's change restarts the unit: the TERM comes while it is at it.
        self.port("card1-HDMI-A-1")
        self.port("card1-HDMI-A-2")
        (self.t / "term-at-on").touch()
        self.assertIn("card1-HDMI-A-1 and card1-HDMI-A-2", self.run_it())
        self.assertFalse((self.t / "term-at-on").exists())
        text = SCRIPT.read_text()
        self.assertLess(text.index("trap '' TERM\nfor port in $off"), text.index('set_port "$port" on-digital'))


class ChangesNothing(Base):
    def quiet(self, waits):
        before = self.words()
        self.assertEqual(self.run_it(), "")
        self.assertEqual(self.words(), before)
        self.assertEqual(self.forced(), [])
        self.assertEqual(self.log, waits)

    def test_a_display_on_any_card(self):
        for p in ("card0-HDMI-A-2", "card0-DP-1", "card0-eDP-1", "card0-LVDS-1", "card1-VGA-1", "card1-Virtual-1",
                  "card1-DSI-1"):
            with self.subTest(port=p):
                shutil.rmtree(self.drm)
                shutil.rmtree(self.state, True)
                self.drm.mkdir()
                self.port("card0-HDMI-A-1")
                self.port(p, "connected")
                self.quiet(["sleep 3"])
                # Found, and still there after a wait: nothing more until the next boot.
                self.assertTrue(self.done())
                self.port(p, "disconnected")
                self.quiet([])

    def test_a_display_for_a_moment_only(self):
        # A port that says "connected" and takes it back: not a display, and no "done".
        self.port("card0-HDMI-A-1")
        self.port("card0-DP-1", "connected")
        self.step(1, 'echo disconnected >"$D/card0-DP-1/status"')
        self.run_it()
        self.assertEqual(self.words(), {"card0-HDMI-A-1": "on", "card0-DP-1": "detect"})
        self.assertFalse(self.done())

    def test_a_display_found_during_the_first_wait(self):
        self.port("card0-HDMI-A-1")
        self.step(1, 'echo connected >"$D/card0-HDMI-A-1/status"')
        self.run_it()
        self.assertEqual(self.words(), {"card0-HDMI-A-1": "connected"})
        self.assertTrue(self.done())

    def test_a_display_found_by_the_new_look(self):
        for p in ("card0-HDMI-A-2", "card0-DP-1"):
            with self.subTest(port=p):
                shutil.rmtree(self.state, True)
                self.port("card0-HDMI-A-1")
                d = self.port(p, real="connected")
                self.assertEqual(self.run_it(), "")
                self.assertEqual(self.words()["card0-HDMI-A-1"], "detect")
                self.assertEqual(self.words()[p], "detect")
                self.assertEqual(self.forced(), [])
                self.assertTrue(self.done())
                shutil.rmtree(d)

    def test_safe_graphics(self):
        # nomodeset: no real driver, only the firmware's picture (simpledrm and its kin).
        self.cmdline = "BOOT_IMAGE=/casper/vmlinuz nomodeset ---"
        self.port("card0-Unknown-1", "connected")
        self.quiet([])
        self.assertFalse(self.done())

    def test_the_firmware_picture_is_no_display_found(self):
        # Before the driver loads simpledrm is there: nothing to do yet, and not "done".
        self.port("card0-Unknown-1", "connected")
        self.quiet([])
        shutil.rmtree(self.drm / "card0-Unknown-1")
        self.port("card1-HDMI-A-1")
        self.run_it()
        self.assertEqual(self.words(), {"card1-HDMI-A-1": "on"})

    def test_the_firmware_picture_on_another_card(self):
        # It still shows something: a second card without a display changes nothing.
        self.port("card0-Unknown-1", "connected")
        self.port("card1-HDMI-A-1")
        self.quiet([])
        self.assertFalse(self.done())

    def test_no_card_and_a_card_without_ports(self):
        self.quiet([])
        (self.drm / "card0").mkdir()
        self.quiet([])
        shutil.rmtree(self.drm)
        self.assertEqual(self.run_it(), "")

    def test_built_in_panels_only(self):
        self.port("card0-eDP-1")
        self.port("card0-Writeback-1", "unknown")
        self.quiet([])

    def test_displayport_only(self):
        self.port("card0-DP-1")
        self.port("card0-DP-2")
        out = self.run_it()
        self.assertEqual(out, "No display was found, and only DisplayPort could have one: "
                              "the picture is not turned on there.\n")
        self.assertEqual(self.words(), {"card0-DP-1": "detect", "card0-DP-2": "detect"})

    def test_the_switch(self):
        for line in ("quiet bko.no-force-screen splash", "bko.no-force-screen"):
            self.cmdline = line
            self.port("card0-HDMI-A-1")
            self.quiet([])
        for line in ("xbko.no-force-screen", "bko.no-force-screenx *"):
            with self.subTest(line=line):
                self.cmdline = line
                shutil.rmtree(self.state, True)
                self.port("card0-HDMI-A-1")
                self.run_it()
                self.assertEqual(self.words(), {"card0-HDMI-A-1": "on"})

    def test_serial_console_entries(self):
        for c in ("console=tty0 console=ttyS0,115200n8", "console=ttyAMA0", "console=ttyS1 console=tty0", "console=hvc0"):
            with self.subTest(cmdline=c):
                self.cmdline = c
                self.port("card0-HDMI-A-1")
                self.quiet([])
        for c in ("console=tty0", "console=tty1 quiet"):
            with self.subTest(cmdline=c):
                self.cmdline = c
                shutil.rmtree(self.state, True)
                self.port("card0-HDMI-A-1")
                self.run_it()
                self.assertEqual(self.words(), {"card0-HDMI-A-1": "on"})


class Recovers(Base):
    def setUp(self):
        super().setUp()
        self.port("card0-HDMI-A-1")
        self.port("card0-HDMI-A-2")
        self.port("card0-DP-1")
        self.run_it()
        self.assertEqual(len(self.forced()), 2)

    def test_another_port_gets_a_display(self):
        self.port("card0-DP-1", "connected")
        out = self.run_it()
        self.assertEqual(out, "A display was found at card0-DP-1: card0-HDMI-A-1 and card0-HDMI-A-2 "
                              "back to normal detection.\n")
        self.assertEqual(self.words(), {"card0-HDMI-A-1": "detect", "card0-HDMI-A-2": "detect", "card0-DP-1": "connected"})
        self.assertTrue(self.done())
        self.assertEqual(self.forced(), [])
        # That display unplugged later: the kernel's detection works, so nothing more.
        self.port("card0-DP-1", "disconnected")
        self.assertEqual(self.run_it(), "")
        self.assertEqual(self.log, [])

    def test_for_a_moment_only_the_picture_stays(self):
        self.port("card0-DP-1", "connected")
        self.step(1, 'echo disconnected >"$D/card0-DP-1/status"')
        self.assertEqual(self.run_it(), "")
        self.assertEqual(self.words()["card0-HDMI-A-1"], "on")
        self.assertEqual(len(self.forced()), 2)
        self.assertFalse(self.done())

    def test_release_by_hand(self):
        self.assertEqual(self.run_it("--release"), "")
        self.assertEqual(self.words(), {"card0-HDMI-A-1": "detect", "card0-HDMI-A-2": "detect", "card0-DP-1": "detect"})
        self.assertEqual(self.run_it(), "")
        self.assertEqual(self.words()["card0-HDMI-A-1"], "detect")
        self.assertEqual(self.log, [])

    def test_detect_by_hand_stays(self):
        self.port("card0-HDMI-A-1", "detect")
        self.assertEqual(self.run_it(), "")
        self.assertEqual(self.words()["card0-HDMI-A-1"], "detect")

    def test_a_card_that_is_gone(self):
        shutil.rmtree(self.drm / "card0-HDMI-A-2")
        self.assertEqual(self.run_it("--release"), "")
        self.assertEqual(self.words()["card0-HDMI-A-1"], "detect")


class Files(unittest.TestCase):
    def test_the_script(self):
        t = SCRIPT.read_text()
        self.assertTrue(t.startswith("#!/bin/sh\n"))
        self.assertTrue(os.access(SCRIPT, os.X_OK), "must be executable (the layer installs it 755)")
        for s in ("${BKO_SCREEN_DRM:-/sys/class/drm}", "${BKO_SCREEN_CMDLINE:-/proc/cmdline}",
                  "${BKO_SCREEN_RUN:-/run/backotter-screen}"):
            self.assertIn(s, t)

    def test_the_unit_holds_nothing_up_and_never_fails(self):
        lines = [ln for ln in UNIT.read_text().splitlines() if ln and not ln.startswith("#")]
        self.assertIn("ExecStart=-/usr/lib/backotter/force-screen", lines)
        self.assertIn("Type=simple", lines)
        self.assertIn("StartLimitIntervalSec=0", lines)
        self.assertIn("DefaultDependencies=no", lines)
        # Nothing waits for it but the shutdown, which stops it; it pulls nothing in.
        self.assertEqual([ln for ln in lines if re.match(r"(Before|After|Wants|Requires|WantedBy|RequiredBy|Conflicts)=", ln)],
                         ["Conflicts=shutdown.target", "Before=shutdown.target"])

    def test_the_rule(self):
        t = RULE.read_text()
        rules = [ln for ln in t.splitlines() if ln and not ln.startswith("#")]
        self.assertEqual(rules[0], 'SUBSYSTEM!="drm", GOTO="backotter_force_screen_end"')
        self.assertIn('TEST=="/run/backotter-screen/done", GOTO="backotter_force_screen_end"', rules)
        runs = [ln for ln in rules if "RUN" in ln]
        cmd = f'RUN+="/usr/bin/systemctl --no-block restart {UNIT.name}"'
        self.assertEqual(runs, [f'ACTION=="add", {cmd}', f'ACTION=="change", ENV{{HOTPLUG}}=="1", {cmd}'])
        # The same file as the script's.
        self.assertIn("run=${BKO_SCREEN_RUN:-/run/backotter-screen}\n", SCRIPT.read_text())
        self.assertIn("done=$run/done ", SCRIPT.read_text())
        if shutil.which("udevadm") and subprocess.run(["udevadm", "verify", "--help"], capture_output=True).returncode == 0:
            r = subprocess.run(["udevadm", "verify", str(RULE)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_the_build_checks_them(self):
        t = BUILD.read_text()
        self.assertIn("in_root sh -n /usr/lib/backotter/force-screen\n", t)
        for f in (SCRIPT, UNIT, RULE):
            self.assertIn(str(f.relative_to(LAYER)), t)

    def test_the_design_says_it(self):
        t = DOC.read_text()
        for s in ("## No display found: the picture is turned on", "bko.no-force-screen", "force-screen --release"):
            self.assertTrue(s in t, s)


if __name__ == "__main__":
    unittest.main()
