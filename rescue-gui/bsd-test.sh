#!/bin/sh
# bko-rescue's tests and bko-rescue-gui's, headless, on FreeBSD, from the
# Mac (or any controller): to find what the Linux runs can't.  On a farm
# host it boots freebsd15's Rust build image on a throwaway overlay in RAM
# (bsd-host.sh), installs Python and PySide6 there with pkg, and runs
# bsd-guest.sh's steps: cargo build and test of rescue/, the header test,
# the pty tools, then check.sh's protocol, dialogs, shots and real (the
# whole dry-run flow from the GUI on testvm/rescue's fakes), offscreen
# with the software renderer.
#
#   rescue-gui/bsd-test.sh [HOST] [STEP ...]
#
# `rescue-gui/bsd-test.sh HOST pkgs build screen` runs the display tests: the
# skin under the launcher bko-rescue-gui-x on a real Xorg, under BIOS and
# UEFI, with keys and a mouse from QEMU (bsd-host.sh, bsd-screen.py).
#
# HOST: an ssh name (default: testvm/pick-host --reserve 8 6 --guest
# freebsd15; 12 6 with a display step, whose disk is a file in RAM).
# STEPs: bsd-guest.sh's (default: all but the display ones).  TAG is the run's
# (its time and this script's pid), so two runs on one host, from any
# sessions, never share a dir.  The tree goes to
# ~/backotter-work/rescue-gui-bsd-wt-$TAG on the host (never
# sync-hosts.sh); the overlay and the output to
# /mnt/bko-ram/rescue-gui-bsd-$TAG under cmp-run.sh --reserve as the host's
# user; both are deleted at the end.  The logs, pkgs.txt (versions,
# sizes) and the screenshots land in
# ~/backotter-work/rescue-gui-shots/freebsd-$TAG/ here.
# BSD_GUEST=freebsd14 runs on 14's build image; BSD_HOLD=1 keeps the
# guest up afterwards until RAM_DIR/stop exists on the host (bsd-host.sh).  Exit: 1 when a step
# failed.
set -eu
top=$(cd "$(dirname "$0")/.." && pwd)
cd "$top"
host=${1:-}
[ $# -gt 0 ] && shift
gib=8
case " $* " in *" screen"* | *" xpkgs "* | *" launcher "* | *" efidisk "*) gib=12 ;; esac
[ -n "$host" ] || host=$(testvm/pick-host --reserve $gib 6 --guest "${BSD_GUEST:-freebsd15}" --field ssh)
tag=$(date +%Y%m%d-%H%M%S)-$$
ram=/mnt/bko-ram/rescue-gui-bsd-$tag
wt=backotter-work/rescue-gui-bsd-wt-$tag    # (under the host's home)
out=$HOME/backotter-work/rescue-gui-shots/freebsd-$tag
echo "bsd-test: $host, $ram, ~/$wt"
# On the way out, an interrupted run's bsd-host.sh too: a local ssh that
# ends leaves the remote one running (no tty), with the guest up for
# BSD_STEP_TIMEOUT (BSD_HOLD: for good) and the RAM dir it boots from
# about to go.  TERM to the pid it wrote, once ps says that pid is still
# bsd-host.sh; its EXIT trap powers the guest off; then the RAM dir and the
# tree go.
cleanup() {
    ssh "$host" "p=\$(cat $ram/host.pid 2>/dev/null) &&
        ps -o args= -p \$p 2>/dev/null | grep -q bsd-host.sh && {
            echo 'bsd-test: stopping bsd-host.sh (pid '\$p') and its guest' >&2
            kill -TERM \$p
            for _ in \$(seq 150); do kill -0 \$p 2>/dev/null || break; sleep 1; done
        }
        rm -rf $ram ~/$wt" || true
}
trap cleanup EXIT
trap 'exit 130' INT TERM
rsync -aR --delete --exclude target --exclude __pycache__ \
    rescue holt/src/json.rs holt/src/bip39-english.txt holt/src/load/late.rs holt/src/load/exec.rs \
    testvm/rescue rescue-gui \
    "$host:$wt/"
rc=0
ssh "$host" "cd ~/backotter-work && WEAR_TAG=rescue-gui:bsd-$tag ./cmp-run.sh --reserve $gib 6 \
    env ${BSD_GUEST:+BSD_GUEST=$BSD_GUEST} ${BSD_HOLD:+BSD_HOLD=$BSD_HOLD} bash ~/$wt/rescue-gui/bsd-host.sh $ram $*" || rc=$?
mkdir -p "$out"
rsync -a "$host:$ram/out/" "$out/" || true
echo "bsd-test: summary:"
cat "$out/summary.txt" 2>/dev/null || echo "  (none: the guest didn't get that far; $out has the serial log)"
echo "bsd-test: logs and screenshots in $out"
exit "$rc"
