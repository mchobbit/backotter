# bko-rescue-gui

A graphical skin over `bko-rescue --ui=pipe`, for the Linux stick, and
for FreeBSD's under Xorg (docs/design/ui.md, "bko-rescue-gui: the pipe
protocol and the skin" and "FreeBSD on Xorg (BSD step 3)").  No image has
it yet.
The terminal UI stays the default; this is an optional face chosen from
its own boot entry once RT13 lands.

It holds no restore logic.  It starts `bko-rescue --ui=pipe ARGS` as its
child, draws each dialog bko-rescue sends (one JSON line a dialog), and
sends back one answer line.  bko-rescue decides everything: the flow,
the checks, bko-holt, the secrets' files.  The GUI never reads a disk and
never calls bko-holt.

Python 3.11 or newer, stdlib plus a Qt 6 binding with QtQuick/QML,
PySide6 or PyQt6, drawn by Qt's software renderer
(`QT_QUICK_BACKEND=software`): no GPU driver, no shader effects.
`bko_rescue_gui/qtcompat.py` picks the binding: `BKO_QT_BINDING=pyside6`
or `pyqt6` forces one, otherwise PySide6 if it imports, else PyQt6 (the
Linux stick and FreeBSD have PySide6, OpenBSD packages both, NetBSD
only PyQt6).
Every module imports Qt from qtcompat only; a test fails on a direct
`PySide6` or `PyQt6` import.  `--debug` prints the binding and Qt
versions first.

## Run it

    python3 -m bko_rescue_gui [--rescue PATH] [--size WxH] [--ready-file PATH] [--debug] [-- ARGS]

- `--rescue`: the bko-rescue to start (default: the one on PATH).
- `--size`: a window of that size instead of full screen (development).
- `--ready-file`: create PATH, empty, once the first frame is on the
  screen, so that a launcher knows the skin draws.  If it can't be made,
  the skin says so and exits 1.
- `--debug`: every message on stderr, each secret shown as its length.
- `ARGS` go to bko-rescue after `--ui=pipe`.

Full screen under X (Qt's `xcb` platform) works without a window manager:
the skin sizes its window to the screen and asks for the keyboard focus
itself (`screen.py`).  A screen under 800x600 is refused there, unless
`--size` is given.  Under a Wayland compositor (cage) it only asks for full
screen.

Exit codes: 20 Reboot and 21 Text console (RT13's launcher acts on them;
the GUI runs no system command), 1 its own failure (no Qt binding, QML
that won't load, a screen too small, no ready file), 0 its window closed.

If bko-rescue ends or says something the GUI doesn't understand, the end
screen says what happened, shows the last 40 lines of its stderr (kept in
memory only) and offers Restart, Reboot or Text console.  Reboot asks
first (Reboot or Cancel, the focus on Cancel, Esc is Cancel).

## On FreeBSD: `bko-rescue-gui-x`

    bko-rescue-gui-x [--driver vesa|scfb] [SKIN OPTIONS] [-- BKO-RESCUE ARGS]

Run as root on the console, it starts a bare Xorg on the firmware's
framebuffer (driver `vesa` under BIOS, `scfb` under UEFI), then the skin,
and brings the console back when they end.  It reboots nothing and starts
no text UI: its caller does, by the exit code.

| Exit code | What happened | The caller |
|---|---|---|
| 20 | Reboot | reboots |
| 21 | Text console | starts the text UI |
| 0 | the skin's window was closed | starts the text UI |
| 1 | X or the skin failed: the reason is on the console | starts the text UI |
| 2 | a usage error | starts the text UI |
| 128 + N | signal N ended the launcher | starts the text UI |

Its files are in `/var/run/backotter/gui`: `Xorg.log`, `Xorg.out`,
`xorg.conf` and `skin.log` stay there after the end, until the next start.
If the screen is black, Ctrl+Alt+F1 shows the text console and Alt+F9 goes
back.  On the text console, Ctrl+C ends the graphical screen and brings the
text screens.  It also ends a restore that is running.  If letters then do
odd things in the text screens, tap Alt once: after Alt+F9, FreeBSD may
think that a PS/2 keyboard's Alt is still held.

If the launcher itself was killed, the graphical screen may still run.  A
new start then names the pids still running and exits 1.

`BKO_GUI_PYTHON` names another Python than `python3.12`.

It needs these packages: `xorg-server`, `xf86-video-vesa`,
`xf86-video-scfb`, `xf86-input-libinput`, `xsetroot` (the root window's
colour and arrow) and `xrefresh` (draws the screen again after Alt+F9).

## Layout

    bko-rescue-gui-x  FreeBSD's launcher: Xorg, the skin, and how they end (sh)
    bko_rescue_gui/
      protocol.py   framing, the hello, decode and encode, caps, redaction (no Qt)
      child.py      bko-rescue as a QProcess: start, restart, stderr ring, quit
      bridge.py     the one QObject QML sees: the dialog, answer(), press(), moved()
      main.py       options, environment, the engine, the window shown
      screen.py     the screen's size under X, where no window manager gives it
      qtcompat.py   the Qt binding, PySide6 or PyQt6: every Qt name comes from here
      qml/          Main.qml, Theme.qml, Frame.qml (every dialog's card), one
                    *Dialog.qml per dialog type, ShellNotice, Working, Fatal
    tests/
      test_protocol.py   no Qt: every sample decodes, answers, caps, the hello, redaction
      test_dialogs.py    offscreen, against fake_rescue.py: keys, clicks, refusals,
                         ticks, the end screen, secrets cleared and never logged
      fake_rescue.py     bko-rescue's side, played from a script of steps
      harness.py         the GUI under test: keys, clicks, waits, grabs
      shots.py           a PNG of every dialog type at 1024x768, 800x600, 1920x1080
      shotdiff.py        two shot directories compared pixel by pixel
      samples.jsonl      one message of each type, the skin's own examples
      test_real_rescue.py  the two halves together: a real bko-rescue --ui=pipe
                         --dry-run on testvm/rescue's fakes (app-rec-dry), driven
                         from Machine to Done and out, by protocol.py alone and
                         by the offscreen GUI's keys, a screenshot of each screen
      test_launcher.py   bko-rescue-gui-x with a fake Xorg and a fake skin: exit codes,
                         time limits, signals, the cookie (no Qt, no X; runs on the Mac too)
      screen-caller.sh   the display tests' caller on the guest's console
      screen_guest.py    the display tests' helper in the guest (the fakes, the checks)
    flow-test.sh         from the Mac: bko-rescue built on a farm host, check.sh real there
    bsd-test.sh          from the Mac: all of it again in a throwaway FreeBSD guest
                         (bsd-host.sh on the farm host, bsd-guest.sh in the guest)
    bsd-screen.py        on the farm host: the display tests, real keys, mouse and
                         pictures of the guest's screen through QEMU

`test_protocol.py` also decodes the shared golden
`rescue/tests/pipe-samples.jsonl`, the one pipe.rs's cargo tests write, so
the two sides can't drift apart unnoticed: a missing golden fails, and the
hand-written `samples.jsonl` must have its shapes (keys, chrome, buttons).

## Test it

On a Linux farm host, never on the Mac and never with system Python
packages:

    H=$(testvm/pick-host --reserve 2 3)
    rsync -a --exclude __pycache__ rescue-gui/ $H:backotter-work/rescue-gui-wt/rescue-gui/
    ssh $H 'cd ~/backotter-work &&
        python3 -m venv --without-pip rescue-gui-venv &&
        python3 -m pip --python rescue-gui-venv/bin/python install --require-hashes \
            -r rescue-gui-wt/rescue-gui/requirements.txt'      # once; kept between runs
    ssh $H 'cd ~/backotter-work && WEAR_TAG=rescue-gui:RUN ./cmp-run.sh --reserve 2 3 \
        env WORK=/mnt/bko-ram/rescue-gui-RUN ~/backotter-work/rescue-gui-wt/rescue-gui/check.sh'

`check.sh [protocol] [dialogs] [shots]` runs the named steps (all three by
default) offscreen (`QT_QPA_PLATFORM=offscreen`), under one binding:
`BKO_QT_BINDING=pyside6` (the default, venv `rescue-gui-venv`) or `pyqt6`
(venv `rescue-gui-venv-pyqt6`, made the same way from
`requirements-pyqt6.txt`); `VENV` overrides the venv.  Its first line
names the binding, Qt and Python it used.  To compare the bindings' shots:

    QT_QPA_PLATFORM=offscreen rescue-gui-venv/bin/python tests/shotdiff.py \
        WORK1/shots WORK2/shots [--out DIFFDIR]

Both bindings give pixel-identical shots on one host; a difference is a
bug to explain.  The shots land in
`$WORK/shots` with an `index.html`; copy them to
`~/backotter-work/rescue-gui-shots/STAMP/` on the Mac to look at, then
delete `$WORK`.  There are no pixel goldens: fonts differ by host.
Theme.qml's fonts (Noto Sans, Noto Sans Mono) must be installed where the
tests run: without them every glyph may be a box, so `test_dialogs.Fonts`
fails.  The program itself, missing one, says so once on stderr and maps
it to a fallback (`bko_rescue_gui/fonts.py`: DejaVu Sans and DejaVu Sans
Mono first).

The two halves together: `rescue-gui/flow-test.sh [HOST] [STEP ...]`
from the repo's top on the Mac builds bko-rescue from this tree on HOST
(default: `testvm/pick-host --reserve 6 4`) in `/mnt/bko-ram`, from its
own copy of the tree, `~/backotter-work/rescue-gui-wt-TAG` (TAG: the run's
time and pid, so runs from two sessions on one host never share one),
runs `check.sh real` (or the STEPs named) with `BKO_RESCUE` set to it,
deletes the RAM dir and the copy, and brings the flow's screenshots back
to `~/backotter-work/rescue-gui-shots/flow-TAG/` (with `check.log` on a
failure).
`check.sh real` alone needs `BKO_RESCUE`; with it set, a bare `check.sh`
runs `real` after the other three.  `BKO_QT_BINDING=pyqt6
rescue-gui/flow-test.sh HOST` runs it under PyQt6 (shots in
`rescue-gui-shots/flow-pyqt6-TAG/`).

On FreeBSD: `rescue-gui/bsd-test.sh [HOST] [STEP ...]` from the repo's
top on the Mac boots freebsd15's Rust build image on a throwaway
`-snapshot` overlay in `/mnt/bko-ram` on HOST (default: `testvm/pick-host
--reserve 8 6 --guest freebsd15`), installs Python 3.12, PySide6 and the
Noto fonts there with pkg, and runs bko-rescue's cargo test, its header
test, testvm/rescue's pty tools, then check.sh's four steps with pkg's
python3.12, offscreen, from its own copy of the tree on HOST,
`~/backotter-work/rescue-gui-bsd-wt-TAG`, deleted at the end.  The logs,
`pkgs.txt` (versions and disk used) and the screenshots land in
`~/backotter-work/rescue-gui-shots/freebsd-TAG/`.
bsd-guest.sh's header lists the steps.

The display tests: `rescue-gui/bsd-test.sh HOST pkgs build screen` runs the
skin under `bko-rescue-gui-x` on a real Xorg in the same kind of guest, once
under BIOS and once under UEFI.  `bsd-screen.py` (its header lists the
cases) presses the keys, moves the mouse and looks at the screen through
QEMU.  Each check's result is in `screen-bios/results.txt` and
`screen-uefi/results.txt`, beside a PNG of every picture taken; `MEASURED`
lines have no right answer.  To work on one case by hand, start it with
`BSD_HOLD=1` and run `bsd-screen.py ... --only CASE` on HOST.

The launcher's own unit tests need no guest:

    cd rescue-gui && python3 -B -m unittest -v tests.test_launcher

The venvs' rows in testvm/janitor-rules.tsv are
`{HOME}/backotter-work/rescue-gui-venv` and `rescue-gui-venv-pyqt6`.

## Secrets

Secrets go one way, from a password field to bko-rescue's stdin, at once,
and the field is cleared after.  Nothing writes one to a file, argv, the
environment or a log; `--debug` shows `<N chars>`.  Core dumps are off,
for Xorg too where `bko-rescue-gui-x` starts it.
Python strings and Qt's buffers can't be wiped, so copies of a typed
secret may stay in the GUI's freed memory until it exits; the stick runs
from RAM and the GUI ends with the session.
