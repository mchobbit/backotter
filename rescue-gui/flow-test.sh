#!/bin/sh
# The two halves together, from the Mac (or any controller): build
# bko-rescue from this tree on a Linux farm host, in RAM, then run
# check.sh's `real` step there (tests/test_real_rescue.py: the whole
# dry-run flow on testvm/rescue's fakes, from protocol.py alone and from
# the offscreen GUI by keys), and bring its screenshots back.
#
#   rescue-gui/flow-test.sh [HOST] [STEP ...]
#
# HOST: an ssh name (default: testvm/pick-host --reserve 6 4).  STEPs:
# check.sh's (default: real).  TAG is the run's (its time and this
# script's pid), so two runs on one host, from any sessions, never share a
# dir.  The tree goes to ~/backotter-work/rescue-gui-wt-$TAG on the host
# (never sync-hosts.sh), the cargo target and the tests' files to
# /mnt/bko-ram/rescue-gui-flow-$TAG under cmp-run.sh --reserve as the
# host's user; both are deleted at the end.  The venv
# (~/backotter-work/rescue-gui-venv) must exist: README.md says how.
# BKO_QT_BINDING=pyqt6 runs the GUI under PyQt6 instead (check.sh: its
# venv rescue-gui-venv-pyqt6).  Screenshots (and, on a failure, check.log)
# land in ~/backotter-work/rescue-gui-shots/flow-$TAG/ here
# (flow-pyqt6-$TAG/ for PyQt6).  Exit: the tests' status.
set -eu
top=$(cd "$(dirname "$0")/.." && pwd)
cd "$top"
host=${1:-}
[ $# -gt 0 ] && shift
[ -n "$host" ] || host=$(testvm/pick-host --reserve 6 4 --field ssh)
[ $# -gt 0 ] || set -- real
tag=$(date +%Y%m%d-%H%M%S)-$$
ram=/mnt/bko-ram/rescue-gui-flow-$tag
wt=backotter-work/rescue-gui-wt-$tag    # (under the host's home)
binding=${BKO_QT_BINDING:-pyside6}
case $binding in pyside6) shots=flow ;; pyqt6) shots=flow-pyqt6 ;;
    *) echo "flow-test: BKO_QT_BINDING=$binding: pyside6 or pyqt6" >&2; exit 2 ;; esac
shots=$HOME/backotter-work/rescue-gui-shots/$shots-$tag
echo "flow-test: $host, $ram, ~/$wt, $binding"
# The RAM dir and the tree go whatever happens (a Ctrl-C, an rsync failing
# under -e); the screenshots and a failure's log are fetched before them.
trap 'ssh "$host" "rm -rf $ram ~/$wt" || true' EXIT
trap 'exit 130' INT TERM
rsync -aR --delete --exclude target --exclude __pycache__ \
    rescue holt/src/json.rs holt/src/bip39-english.txt testvm/rescue rescue-gui \
    "$host:$wt/"
rc=0
ssh "$host" "cd ~/backotter-work && WEAR_TAG=rescue-gui:flow-$tag ./cmp-run.sh --reserve 6 4 sh -c '
    set -e
    export PATH=\$HOME/.cargo/bin:\$PATH CARGO_TARGET_DIR=$ram/target
    export RUSTUP_TOOLCHAIN=${HOLT_RUST_TOOLCHAIN:-1.95.0} RUSTUP_AUTO_INSTALL=0
    mkdir -p $ram
    (cd ~/$wt/rescue && cargo build --locked --offline) > $ram/build.log 2>&1 || {
        tail -40 $ram/build.log; exit 1; }
    WORK=$ram BKO_QT_BINDING=$binding BKO_RESCUE=$ram/target/debug/bko-rescue BKO_RESCUE_GUI_SHOTS=$ram/flow-shots \
        ~/$wt/rescue-gui/check.sh $* > $ram/check.log 2>&1 || {
        grep -v \"^[<>] \" $ram/check.log | tail -60; exit 1; }
    grep \"^== binding\" $ram/check.log
    grep -v \"^[<>] \" $ram/check.log | grep -v \"^== binding\" | tail -12
'" || rc=$?
mkdir -p "$shots"
if ssh "$host" "test -d $ram/flow-shots"; then
    rsync -a "$host:$ram/flow-shots/" "$shots/"
fi
if [ "$rc" -ne 0 ]; then
    # The log (secrets redacted by --debug, the fakes' canary words only).
    rsync -a "$host:$ram/check.log" "$shots/" 2>/dev/null || true
    echo "flow-test: FAIL ($rc); check.log in $shots" >&2
fi
echo "flow-test: screenshots in $shots"
exit "$rc"
