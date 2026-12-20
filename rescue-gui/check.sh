#!/bin/sh
# bko-rescue-gui's tests, on a Linux farm host (docs/design/ui.md,
# "Development and tests"), from a copy of the worktree, never the synced
# testvm/:
#
#   cd ~/backotter-work && WEAR_TAG=rescue-gui:RUN ./cmp-run.sh --reserve 1 2 \
#       ~/backotter-work/rescue-gui-wt/rescue-gui/check.sh [protocol] [dialogs] [shots]
#
# With no step named, all three, in that order, then `real` when BKO_RESCUE
# is set.  `real` (tests/test_real_rescue.py) needs BKO_RESCUE, a
# bko-rescue built from this tree (flow-test.sh builds one), and drives it
# from the GUI through the whole dry-run flow on testvm/rescue's fakes,
# its screenshots in $WORK/flow-shots.  VENV (default
# ~/backotter-work/rescue-gui-venv) holds PySide6 from requirements.txt;
# WORK holds the tests' temp files and shots/: a caller's WORK is the
# caller's to copy back and delete.  With none given, check.sh makes
# /mnt/bko-ram/rescue-gui-PID and deletes it at the end, on a failure too,
# unless the shots step ran: then it stays for the caller to copy back and
# delete (the janitor lists what is left).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
VENV=${VENV:-$HOME/backotter-work/rescue-gui-venv}
py=$VENV/bin/python
if [ ! -x "$py" ]; then
    echo "check.sh: no venv at $VENV; make it with:" >&2
    echo "  python3 -m venv --without-pip $VENV" >&2
    echo "  python3 -m pip --python $VENV/bin/python install --require-hashes -r $here/requirements.txt" >&2
    exit 2
fi
missing=
for lib in libEGL.so.1 libOpenGL.so.0 libxkbcommon.so.0 libfontconfig.so.1 libfreetype.so.6 libdbus-1.so.3 libglib-2.0.so.0; do
    /sbin/ldconfig -p | grep -q "$lib" || missing="$missing $lib"
done
if [ -n "$missing" ]; then
    echo "check.sh: missing system libraries:$missing" >&2
    echo "  (installing one on a farm host is the user's OK: apt-get install -y ...)" >&2
    exit 2
fi
if [ -z "${WORK:-}" ]; then
    WORK=/mnt/bko-ram/rescue-gui-$$
    trap '[ -e "$WORK/.keep" ] || rm -rf "$WORK"' EXIT
    trap 'exit 130' INT TERM
fi
mkdir -p "$WORK"
export TMPDIR="$WORK"
export QT_QPA_PLATFORM=offscreen QT_QUICK_BACKEND=software QT_QUICK_CONTROLS_STYLE=Basic
cd "$here"
[ $# -gt 0 ] || { set -- protocol dialogs shots; [ -z "${BKO_RESCUE:-}" ] || set -- "$@" real; }
for step in "$@"; do
    echo "== $step"
    case $step in
        protocol) "$py" -B -m unittest -v tests.test_protocol ;;
        dialogs) "$py" -B -m unittest -v tests.test_dialogs ;;
        shots) : > "$WORK/.keep"; "$py" -B tests/shots.py --out "$WORK/shots"; echo "shots in $WORK/shots" ;;
        real)
            [ -n "${BKO_RESCUE:-}" ] || { echo "check.sh: real: set BKO_RESCUE to a bko-rescue built from this tree" >&2; exit 2; }
            BKO_RESCUE_GUI_SHOTS=${BKO_RESCUE_GUI_SHOTS:-$WORK/flow-shots} "$py" -B -m unittest -v tests.test_real_rescue
            echo "flow shots in ${BKO_RESCUE_GUI_SHOTS:-$WORK/flow-shots}" ;;
        *) echo "check.sh: no step $step" >&2; exit 2 ;;
    esac
done
