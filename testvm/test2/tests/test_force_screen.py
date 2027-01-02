"""The rescue stick's force-screen (docs/design/plymouth.md, "No display found: the picture
is turned on"): when the kernel finds no display on any port, the HDMI, DVI and VGA ports are
turned on; its unit and its udev rule.

The script runs in sh on a fake /sys/class/drm.  The kernel's part is played by fakes of the
commands the script runs: cat, reading a port's status, answers as the kernel does after a
word was written there ("on": connected; "detect": what is really plugged in); sleep doesn't
wait, but gives the ports that are on a picture, and runs the test's own step for that wait (a
monitor found late, a second card); systemctl notes the restart, and the script is run again, as
the unit would be.  So a status file holds the last word written to it, or its first state when
none was.  Nothing here
touches the machine's own /sys.  Runs anywhere with sh and python3."""

import fnmatch
import os
import re
import shlex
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
case $1 in
    */status) ;;
    */forced)
        [ ! -e "$T/term-at-forced" ] || { rm "$T/term-at-forced"; kill -TERM "$(/bin/cat "$T/pid")"; }
        exec /bin/cat "$@" ;;
    *) exec /bin/cat "$@" ;;
esac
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
# A port is on ("enabled") when it is forced on or connected, but for one marked "dark".
SLEEP = r'''#!/bin/sh
echo "sleep $1" >>"$T/log"
echo "$PPID" >"$T/pid"
n=$(grep -c "^sleep" "$T/log")
for d in "$BKO_SCREEN_DRM"/card*-*; do
    [ -e "$d/status" ] || continue
    read -r w <"$d/status"
    case $w in on | on-digital | connected) e=enabled ;; *) e=disabled ;; esac
    [ ! -e "$d/dark" ] || e=disabled
    echo "$e" >"$d/enabled"
done
[ ! -e "$T/step$n" ] || . "$T/step$n"
'''
SYSTEMCTL = '#!/bin/sh\necho "systemctl $*" >>"$T/log"\n'
HEAD = r'''#!/bin/sh
for f; do :; done
case $f in */edid)
    [ ! -e "$T/term-at-edid" ] || { rm "$T/term-at-edid"; kill -TERM "$(/bin/cat "$T/pid")"; } ;;
esac
exec "$REAL_HEAD" "$@"
'''
# (The list of ports is replaced after the ports were changed.)
MV = r'''#!/bin/sh
[ ! -e "$T/mv-fails" ] || exit 1
[ ! -e "$T/term-at-mv" ] || { rm "$T/term-at-mv"; kill -TERM "$PPID"; }
exec /bin/mv "$@"
'''
# UDEVADM_RC: what each call in turn ends with, the last one's for the rest.
UDEVADM = r'''#!/bin/sh
echo "udevadm $*" >>"$T/log"
n=$(grep -c "^udevadm" "$T/log")
set -- ${UDEVADM_RC:-0}
[ "$n" -le "$#" ] || n=$#
shift $((n - 1))
exit "$1"
'''
RESTART = "systemctl --no-block restart backotter-force-screen.service"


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
        for name, text in (("cat", CAT), ("sleep", SLEEP), ("udevadm", UDEVADM), ("systemctl", SYSTEMCTL),
                           ("head", HEAD), ("mv", MV)):
            p = self.t / "bin" / name
            p.write_text(text)
            p.chmod(p.stat().st_mode | stat.S_IXUSR)
        self.cmdline = SCREEN
        (self.t / "pci").mkdir()
        (self.t / "proc").mkdir()

    def pci(self, name, cls, card=None):
        d = self.t / "pci" / name
        d.mkdir(parents=True, exist_ok=True)
        (d / "class").write_text(cls + "\n")
        if card:
            (d / "drm" / card).mkdir(parents=True)

    def port(self, name, status="disconnected", real=None):
        """A port; real: what the kernel finds there when it looks again."""
        d = self.drm / name
        d.mkdir(exist_ok=True)
        (self.drm / name.split("-")[0]).mkdir(exist_ok=True)
        (d / "status").write_text(status + "\n")
        (d / "enabled").write_text(("enabled" if status == "connected" else "disabled") + "\n")
        (d / "edid").touch()
        if real:
            (d / "real").write_text(real + "\n")
        return d

    def step(self, n, text):
        """Shell lines run during the n-th wait ($D: the fake /sys/class/drm)."""
        (self.t / f"step{n}").write_text(f"D='{self.drm}'\n{text}\n")

    def run_once(self, *args, **env):
        (self.t / "proc" / "cmdline").write_text(self.cmdline + "\n")
        e = dict(os.environ, PATH=f"{self.t}/bin:{os.environ['PATH']}", T=str(self.t), REAL_HEAD=shutil.which("head"),
                 BKO_SCREEN_DRM=str(self.drm), BKO_SCREEN_PROC=str(self.t / "proc"), BKO_SCREEN_PCI=str(self.t / "pci"),
                 BKO_SCREEN_SPLASH=str(self.t / "splash-pid"), BKO_SCREEN_RUN=str(self.state), **env)
        r = subprocess.run([SH, str(SCRIPT), *args], capture_output=True, text=True, timeout=60, env=e)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        return r.stdout

    def run_it(self, *args, **env):
        """The script, and again as often as it has the unit restarted; self.log: all the commands."""
        (self.t / "log").write_text("")
        out = ""
        for n in range(1, 6):
            out += self.run_once(*args, **env)
            self.log = (self.t / "log").read_text().splitlines()
            if self.log.count(RESTART) < n:
                return out
        self.fail(f"restarted without end: {self.log}")

    def words(self):
        return {p.parent.name: p.read_text().strip() for p in sorted(self.drm.glob("*/status"))}

    def forced(self):
        f = self.state / "forced"
        return f.read_text().split() if f.exists() else []

    def tried(self):
        f = self.state / "tried"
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
        # A wait, udev's other drivers (with a limit), the new look, a wait; then, in a new run,
        # the picture is there and the same for 3 s.
        self.assertEqual(self.log, ["sleep 3", "udevadm settle --timeout=30", "sleep 2", RESTART]
                         + ["sleep 1"] * 4 + [RESTART])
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

    def test_a_writeback_is_no_display(self):
        for i, state in enumerate(("connected", "unknown")):
            self.port(f"card0-Writeback-{i}", state)
        self.port("card0-VGA-1")
        self.run_it()
        self.assertEqual(self.words(), {"card0-Writeback-0": "connected", "card0-Writeback-1": "unknown",
                                        "card0-VGA-1": "on"})

    def test_unknown_before_the_new_look_only(self):
        # Nobody has looked yet: the new look says disconnected.
        self.port("card0-VGA-1", "unknown")
        self.port("card0-HDMI-A-1", "unknown")
        self.run_it()
        self.assertEqual(self.words(), {"card0-VGA-1": "on", "card0-HDMI-A-1": "on"})

    def test_a_longer_wait_with_displayport(self):
        self.port("card0-HDMI-A-1")
        self.port("card0-DP-1")
        self.run_it()
        self.assertEqual(self.log[:4], ["sleep 3", "sleep 5", "udevadm settle --timeout=30", "sleep 2"])
        # A monitor that answers in that time.
        shutil.rmtree(self.state)
        self.port("card0-HDMI-A-1")
        self.step(2, 'echo connected >"$D/card0-DP-1/status"')
        self.assertEqual(self.run_it(), "")
        self.assertEqual(self.words(), {"card0-HDMI-A-1": "disconnected", "card0-DP-1": "connected"})
        self.assertTrue(self.done())

    def test_the_ports_come_after_the_card(self):
        # The card's event comes before the kernel has made its ports.
        (self.drm / "card1").mkdir()
        self.step(1, 'mkdir "$D/card1-HDMI-A-1"; echo disconnected >"$D/card1-HDMI-A-1/status"')
        self.assertIn(" turned on at card1-HDMI-A-1 (", self.run_it())
        self.assertEqual(self.words(), {"card1-HDMI-A-1": "on"})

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
        self.assertIn(" turned on at card0-HDMI-A-1 and card1-VGA-1 (", out)
        self.assertEqual(self.forced(), ["card0-HDMI-A-1", "card1-VGA-1"])

    def test_udev_busy_with_something_else(self):
        # A dying disk, say: every graphics card has its driver, so no more than 30 s.
        self.port("card0-HDMI-A-1")
        self.pci("0000:00:02.0", "0x030000", card="card0")
        self.pci("0000:01:00.0", "0x010802")
        self.run_it(UDEVADM_RC="1")
        self.assertEqual(self.words(), {"card0-HDMI-A-1": "on"})
        self.assertEqual([ln for ln in self.log if ln.startswith("udevadm")], ["udevadm settle --timeout=30"])

    def test_udev_busy_and_a_card_without_its_driver(self):
        # The monitor may be on that card, and the first card with a picture keeps the console.
        self.pci("0000:00:02.0", "0x030000", card="card0")
        self.pci("0000:01:00.0", "0x030200")
        both = ["udevadm settle --timeout=30", "udevadm settle --timeout=170"]
        for rc, word in (("1 1", "disconnected"), ("1 0", "on")):
            with self.subTest(rc=rc):
                self.port("card0-HDMI-A-1")
                out = self.run_it(UDEVADM_RC=rc)
                self.assertEqual(self.words(), {"card0-HDMI-A-1": word})
                self.assertEqual([ln for ln in self.log if ln.startswith("udevadm")], both)
                if word != "on":
                    self.assertEqual(out, "No display was found, but a graphics card still has no driver: "
                                          "the picture is not turned on.\n")
                    self.assertEqual(self.tried(), [])
        # It got its driver in the second wait, and udev is busy still.
        shutil.rmtree(self.state)
        self.port("card0-HDMI-A-1")
        self.pci("0000:01:00.0", "0x030200", card="card1")
        self.run_it(UDEVADM_RC="1")
        self.assertEqual(self.words(), {"card0-HDMI-A-1": "on"})

    def test_a_port_the_driver_keeps_off_goes_back_to_detect(self):
        (self.port("card0-HDMI-A-1") / "refuses").touch()
        self.assertEqual(self.run_it(), "No display was found, and the picture could not be turned on at "
                                        "card0-HDMI-A-1.\n")
        self.assertEqual(self.words(), {"card0-HDMI-A-1": "detect"})
        # One try: the next event doesn't start it all again.
        self.assertEqual(self.run_it(), "")
        self.assertEqual(self.words(), {"card0-HDMI-A-1": "detect"})

    def test_a_restart_waits_until_the_ports_are_done(self):
        # The first port's change restarts the unit: the TERM comes while it is at it.
        self.port("card1-HDMI-A-1")
        self.port("card1-HDMI-A-2")
        (self.t / "term-at-on").touch()
        self.assertIn("card1-HDMI-A-1 and card1-HDMI-A-2", self.run_it())
        self.assertFalse((self.t / "term-at-on").exists())
        self.assertEqual(self.words(), {"card1-HDMI-A-1": "on", "card1-HDMI-A-2": "on"})


class MorePortsThanPictures(Base):
    """A card with 2 pipes and 3 ports leaves one dark: that one goes back to normal detection,
    so that a monitor there is found."""

    def setUp(self):
        super().setUp()
        for p in ("card0-VGA-1", "card0-HDMI-A-1", "card0-HDMI-A-2"):
            self.port(p)
        (self.drm / "card0-VGA-1" / "dark").touch()

    def test_the_dark_port_goes_back(self):
        out = self.run_it()
        self.assertEqual(self.words(), {"card0-VGA-1": "detect", "card0-HDMI-A-1": "on", "card0-HDMI-A-2": "on"})
        self.assertEqual(out, "No display was found: the picture was turned on at card0-HDMI-A-1 and card0-HDMI-A-2 "
                              "(bko.no-force-screen on the kernel's command line stops this). Not at card0-VGA-1, "
                              "which the card can't drive as well: back to normal detection.\n")
        self.assertEqual(sorted(self.forced()), ["card0-HDMI-A-1", "card0-HDMI-A-2"])
        # Its own change: not turned on again.
        self.assertEqual(self.run_it(), "")
        self.assertEqual(self.words()["card0-VGA-1"], "detect")

    def test_a_port_lit_10_s_late(self):
        # Seen on g3: the kernel lights it at its next regular look.  It stays on.
        self.step(13, 'rm "$D/card0-VGA-1/dark"')
        out = self.run_it()
        self.assertEqual(set(self.words().values()), {"on"})
        self.assertEqual(len(self.forced()), 3)
        self.assertNotIn("Not at", out)

    def test_a_monitor_there_later(self):
        self.run_it()
        self.port("card0-VGA-1", "connected")
        out = self.run_it()
        self.assertIn("A display was found at card0-VGA-1: card0-HDMI-A-1 and card0-HDMI-A-2 back to", out)
        self.assertEqual(self.words(), {"card0-VGA-1": "connected", "card0-HDMI-A-1": "detect", "card0-HDMI-A-2": "detect"})
        self.assertTrue(self.done())

    def test_released_by_hand_during_the_check(self):
        # --release in its first wait: the check ends at once and says nothing.
        self.step(3, f"'{SH}' '{SCRIPT}' --release")
        self.assertEqual(self.run_it(), "")
        self.assertEqual(self.log.count("sleep 1"), 1)
        self.assertEqual(set(self.words().values()), {"detect"})
        self.assertTrue(self.done())

    def test_a_pid_file_of_another_program(self):
        # plymouthd is gone, and its number belongs to another program now.
        (self.t / "splash-pid").write_text("77\n")
        (self.t / "proc" / "77").mkdir()
        (self.t / "proc" / "77" / "comm").write_text("bash\n")
        self.run_it()
        self.assertEqual(self.log.count("sleep 1"), 26)
        self.assertEqual(self.words()["card0-VGA-1"], "detect")

    def test_no_ports_left_and_a_displayport(self):
        # Every port was tried, and none is on: "only DisplayPort" would be wrong.
        for p in ("card0-HDMI-A-1", "card0-HDMI-A-2"):
            (self.drm / p / "dark").touch()
        self.port("card0-DP-1")
        self.assertNotIn("DisplayPort", self.run_it())
        self.assertEqual(self.forced(), [])
        self.assertEqual(self.run_it(), "")

    def test_no_picture_anywhere(self):
        for p in ("card0-HDMI-A-1", "card0-HDMI-A-2"):
            (self.drm / p / "dark").touch()
        out = self.run_it()
        self.assertIn("the picture could not be turned on at card0-HDMI-A-1, card0-HDMI-A-2 and card0-VGA-1.\n", out)
        self.assertEqual(set(self.words().values()), {"detect"})
        self.assertEqual(self.log.count("sleep 1"), 300)

    def test_it_waits_for_the_splash(self):
        # While plymouth has the display the ports it lights aren't the last word.
        (self.t / "splash-pid").write_text("77\n")
        (self.t / "proc" / "77").mkdir()
        (self.t / "proc" / "77" / "comm").write_text("plymouthd\n")
        for p in ("card0-HDMI-A-1", "card0-HDMI-A-2"):
            (self.drm / p / "dark").touch()
        (self.drm / "card0-VGA-1" / "dark").unlink()
        # Gone at the 30th wait; then the kernel lights two ports.
        self.step(30, 'rm -r "$BKO_SCREEN_PROC/77" "$D"/*/dark; touch "$D/card0-VGA-1/dark"')
        self.run_it()
        self.assertEqual(self.words(), {"card0-VGA-1": "detect", "card0-HDMI-A-1": "on", "card0-HDMI-A-2": "on"})
        self.assertLess(self.log.count("sleep 1"), 70)
        # A pid file left behind is no splash.
        self.assertTrue((self.t / "splash-pid").exists())


class AMonitorsData(Base):
    """A port whose monitor gives its data (edid) is the one."""
    EDID = b"\x00\xff\xff\xff\xff\xff\xff\x00" + bytes(120)

    def setUp(self):
        super().setUp()
        self.port("card0-HDMI-A-1")
        self.port("card0-HDMI-A-2")
        self.port("card0-DP-1")

    def edid(self, port, data=EDID):
        (self.drm / port / "edid").write_bytes(data)

    def dark(self, port, dark=True):
        (self.drm / port / "dark").touch() if dark else (self.drm / port / "dark").unlink()

    def test_lit_ports_keep_their_picture(self):
        # The card drives both: data at one of them, at once or later, takes nothing from the other.
        for when in ("at once", "later"):
            with self.subTest(when=when):
                shutil.rmtree(self.state, True)
                self.port("card0-HDMI-A-1")
                self.port("card0-HDMI-A-2")
                self.edid("card0-HDMI-A-2", b"")
                if when == "later":
                    self.run_it()
                self.edid("card0-HDMI-A-2")
                self.assertNotIn("gave its data", self.run_it())
                self.assertEqual(self.words(), {"card0-HDMI-A-1": "on", "card0-HDMI-A-2": "on", "card0-DP-1": "detect"})
                self.assertEqual(len(self.forced()), 2)

    def test_a_dark_port_with_data_gets_the_room(self):
        # One pipe: the kernel lights HDMI-A-1, and HDMI-A-2 once the other is off.
        self.dark("card0-HDMI-A-2")
        self.edid("card0-HDMI-A-2")
        self.step(29, 'rm -f "$D/card0-HDMI-A-2/dark"')    # (in the first check's last wait)
        out = self.run_it()
        self.assertEqual(out.splitlines()[0], "A monitor gave its data at card0-HDMI-A-2, and the card can't drive "
                                              "all ports: card0-HDMI-A-1 back to normal detection.")
        self.assertIn(" turned on at card0-HDMI-A-2 (", out.splitlines()[1])
        self.assertEqual(len(out.splitlines()), 2)
        self.assertEqual(self.words()["card0-HDMI-A-1"], "detect")
        self.assertEqual(self.words()["card0-HDMI-A-2"], "on")
        self.assertEqual(self.forced(), ["card0-HDMI-A-2"])
        self.assertFalse(self.done())
        self.assertEqual(self.run_it(), "")

    def later_dark(self):
        """Both lit; at a later event HDMI-A-1 has data and is dark."""
        self.run_it()
        self.edid("card0-HDMI-A-1")
        (self.drm / "card0-HDMI-A-1" / "enabled").write_text("disabled\n")

    def test_later_dark_for_a_moment_only(self):
        self.later_dark()
        self.assertNotIn("back to", self.run_it())
        self.assertEqual(len(self.forced()), 2)

    def test_later_with_a_stop_meanwhile(self):
        self.later_dark()
        self.dark("card0-HDMI-A-1")
        (self.t / "step26").write_text(f"rm '{self.drm}/card0-HDMI-A-1/dark'\n")      # (in the check's last wait)
        (self.t / "term-at-mv").touch()
        self.assertIn("card0-HDMI-A-2 back to", self.run_it())
        self.assertFalse((self.t / "term-at-mv").exists())
        self.assertEqual(self.forced(), ["card0-HDMI-A-1"])

    def test_a_list_that_cannot_be_written(self):
        # No restart then: it would find the old list again, for ever.
        (self.t / "mv-fails").touch()
        self.run_it()
        self.assertNotIn(RESTART, self.log)
        (self.t / "mv-fails").unlink()
        shutil.rmtree(self.state)
        for p in ("card0-HDMI-A-1", "card0-HDMI-A-2", "card0-DP-1"):
            self.port(p)
        self.later_dark()
        self.dark("card0-HDMI-A-1")
        (self.t / "mv-fails").touch()
        self.run_it()
        self.assertNotIn(RESTART, self.log)
        # And in check.
        (self.state / "checked").unlink(missing_ok=True)
        self.edid("card0-HDMI-A-1", b"")
        self.dark("card0-HDMI-A-1", False)
        self.assertIn("No display was found", self.run_it())
        self.assertNotIn(RESTART, self.log)

    def test_it_stays_on_when_another_port_gets_a_display(self):
        # Detection doesn't find its monitor: it would go dark.
        self.run_it()
        self.edid("card0-HDMI-A-2")
        self.port("card0-DP-1", "connected")
        out = self.run_it()
        self.assertEqual(out, "A display was found at card0-DP-1: card0-HDMI-A-1 back to normal detection.\n")
        self.assertEqual(self.words(), {"card0-HDMI-A-1": "detect", "card0-HDMI-A-2": "on", "card0-DP-1": "connected"})
        self.assertTrue(self.done())
        # By hand it goes back as well.
        self.run_it("--release")
        self.assertEqual(self.words()["card0-HDMI-A-2"], "detect")


class ChangesNothing(Base):
    def quiet(self, waits):
        before = self.words()
        self.assertEqual(self.run_it(), "")
        self.assertEqual(self.words(), before)
        self.assertEqual(self.tried(), [])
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

    def test_unknown_after_the_new_look(self):
        # The kernel lights a port in that state when none is connected: turning on another would
        # take its picture away.  Not "done": nothing was found.
        for p in ("card0-VGA-1", "card0-TV-1"):
            with self.subTest(port=p):
                shutil.rmtree(self.drm)
                shutil.rmtree(self.state, True)
                self.drm.mkdir()
                self.port("card0-HDMI-A-1")
                self.port(p, "unknown", real="unknown")
                self.assertEqual(self.run_it(), "")
                self.assertEqual(self.words()["card0-HDMI-A-1"], "detect")
                self.assertEqual(self.tried(), [])
                self.assertFalse(self.done())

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
        self.quiet(["sleep 3"])
        (self.drm / "card0").mkdir()
        self.quiet(["sleep 3"])
        shutil.rmtree(self.drm)
        self.assertEqual(self.run_it(), "")

    def test_built_in_panels_only(self):
        self.port("card0-eDP-1")
        self.port("card0-Writeback-1", "unknown")
        self.quiet(["sleep 3"])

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

    def test_a_stop_while_it_puts_them_back(self):
        # The first port's change restarts the unit; "done" is written by then, so nobody else
        # would put the second one back.
        self.port("card0-DP-1", "connected")
        (self.t / "term-at-edid").touch()
        out = self.run_it()
        self.assertFalse((self.t / "term-at-edid").exists())
        self.assertIn("card0-HDMI-A-1 and card0-HDMI-A-2 back to normal detection.", out)
        self.assertEqual(self.words()["card0-HDMI-A-1"], "detect")
        self.assertEqual(self.words()["card0-HDMI-A-2"], "detect")

    def test_its_own_ports_change_with_a_displayport(self):
        # The DisplayPort could still be looked at, but there is nothing more to turn on.
        self.assertEqual(self.run_it(), "")
        self.assertEqual(self.log, [])
        self.assertEqual(self.words()["card0-HDMI-A-1"], "on")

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
        for s in ("${BKO_SCREEN_DRM:-/sys/class/drm}", "${BKO_SCREEN_PROC:-/proc}",
                  "${BKO_SCREEN_PCI:-/sys/bus/pci/devices}", "${BKO_SCREEN_SPLASH:-/run/plymouth/pid}",
                  "${BKO_SCREEN_RUN:-/run/backotter-screen}", f"\nunit={UNIT.name}\n"):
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

    @staticmethod
    def starts(rules, event, done=False):
        """How many times udev would run the command for this event."""
        runs, skip = 0, None
        for line in rules:
            parts = re.findall(r'(\w+)(?:\{(\w+)\})?(==|!=|\+=|=)"([^"]*)"', line)
            if skip:
                skip = None if ("LABEL", "", "=", skip) in parts else skip
                continue
            ok, goto = True, None
            for key, attr, op, value in parts:
                if op in ("==", "!="):
                    hit = done if key == "TEST" else fnmatch.fnmatchcase(event.get(attr or key, ""), value)
                    ok = ok and hit == (op == "==")
                elif key == "GOTO":
                    goto = value
            if ok and goto:
                skip = goto
            elif ok:
                runs += sum(key == "RUN" for key, *_ in parts)
        return runs

    def test_the_rule(self):
        t = RULE.read_text()
        rules = [ln for ln in t.splitlines() if ln and not ln.startswith("#")]
        self.assertEqual(rules[0], 'SUBSYSTEM!="drm", GOTO="backotter_force_screen_end"')
        self.assertIn('TEST=="/run/backotter-screen/done", GOTO="backotter_force_screen_end"', rules)
        runs = [ln for ln in rules if "RUN" in ln]
        cmd = f'RUN+="/usr/bin/systemctl --no-block restart {UNIT.name}"'
        self.assertEqual(runs, [f'ACTION=="add", {cmd}', f'ACTION=="change", ENV{{HOTPLUG}}=="1", {cmd}'])
        # Each kind of event, as the kernel sends it: a card's ports and its render node have
        # events of their own (a port's DEVTYPE is the only difference from a card's).
        card = {"SUBSYSTEM": "drm", "DEVTYPE": "drm_minor", "KERNEL": "card1"}
        for starts, event in ((1, dict(card, ACTION="add")),
                              (1, dict(card, ACTION="change", HOTPLUG="1")),
                              (0, dict(card, ACTION="change")),
                              (0, dict(card, ACTION="change", LEASE="1")),
                              (0, dict(card, ACTION="remove")),
                              (0, dict(card, ACTION="add", KERNEL="renderD128")),
                              (0, dict(card, ACTION="add", KERNEL="card1-HDMI-A-1", DEVTYPE="drm_connector")),
                              (0, dict(card, ACTION="add", SUBSYSTEM="graphics"))):
            self.assertEqual(self.starts(rules, event), starts, event)
            self.assertEqual(self.starts(rules, event, done=True), 0, event)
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

    def image_check(self, files, cmdline, ports=None, done=False, tried=None):
        """checks.sh's force-screen, with its paths in a directory: (ok, detail)."""
        line = next(ln for ln in (STICK / "linux" / "checks.sh").read_text().splitlines()
                    if ln.startswith("check force-screen "))
        self.assertLess(len(line), 3000)
        words = shlex.split(line)
        self.assertEqual(len(words), 3)
        with tempfile.TemporaryDirectory(prefix="bko-screen-") as t:
            t = Path(t)
            for f in files:
                p = t / f.relative_to(LAYER)
                p.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy(f, p)
            (t / "proc").mkdir()
            (t / "proc" / "cmdline").write_text(cmdline + "\n")
            for name, status in (ports or {}).items():
                (t / "sys" / "class" / "drm" / name).mkdir(parents=True)
                (t / "sys" / "class" / "drm" / name / "status").write_text(status + "\n")
            r = t / "run" / "backotter-screen"
            r.mkdir(parents=True)
            if done:
                (r / "done").touch()
            if tried:
                (r / "tried").write_text(tried + "\n")
            (t / "bin").mkdir()
            (t / "bin" / "sleep").write_text("#!/bin/sh\n")
            (t / "bin" / "sleep").chmod(0o755)
            body = re.sub(r"(?<![\w/])/(usr/lib|etc|sys|run|proc)/", rf"{t}/\1/", words[2])
            p = subprocess.run([SH, "-c", body], capture_output=True, text=True, timeout=30,
                               env=dict(os.environ, PATH=f"{t}/bin:{os.environ['PATH']}"))
            return p.returncode == 0, p.stdout

    def test_the_image_check(self):
        three = (SCRIPT, UNIT, RULE)
        serial, screen = "quiet console=tty0 console=ttyS0,115200n8", SCREEN
        virtual = {"card0-Virtual-1": "connected"}
        for want, text, a in (
                (True, "skipped: an image from before", dict(files=(), cmdline=serial, ports=virtual)),
                (True, "a serial console, so it did not look", dict(files=three, cmdline=serial, ports=virtual)),
                (True, "it found the display", dict(files=three, cmdline=screen, ports=virtual, done=True)),
                (False, "it did not find the display", dict(files=three, cmdline=screen, ports=virtual)),
                (True, "no display of a graphics driver",
                 dict(files=three, cmdline="nomodeset", ports={"card0-Unknown-1": "connected"})),
                (False, "turned on: card0-VGA-1", dict(files=three, cmdline=serial, tried="card0-VGA-1")),
                (False, RULE.name, dict(files=(SCRIPT, UNIT), cmdline=serial)),
                (False, UNIT.name, dict(files=(SCRIPT, RULE), cmdline=serial)),
                (False, "force-screen", dict(files=(UNIT, RULE), cmdline=serial))):
            with self.subTest(text=text, **a):
                ok, out = self.image_check(**a)
                self.assertEqual(ok, want, out)
                self.assertIn(text, out)

    def test_the_design_says_it(self):
        t = DOC.read_text()
        for s in ("## No display found: the picture is turned on", "bko.no-force-screen", "force-screen --release"):
            self.assertTrue(s in t, s)


if __name__ == "__main__":
    unittest.main()
