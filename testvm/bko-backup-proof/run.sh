#!/usr/bin/env bash
# One of bko-backup's QEMU proofs on this host, on one guest (README.md):
#
#   run.sh bb5|bb6|bb7|di1 GUEST RUN [FAULT...]
#
# The copy's ht1.sh, patched by bb5-patch.sh, with STEP-live.sh's phases
# (PHASES, default "source live rebuild verify faults"), in RAM under
# cmp-run.sh --reserve: ram-size.sh's D for the guest plus EXTRA_GIB
# (default 8), the room for the target disk and the repository's copy.
# FAULTs: bb5's F7 F15 F16 SW, bb6's F2 F3 F4 F8 F10 F14 F18 (none by
# default); bb7 and di1 take none, their faults phases run what the guest can
# have.
# PORT: the guests' ssh port on this host.
set -uo pipefail
die() { echo "run.sh: $*" >&2; exit 2; }
[[ $# -ge 3 ]] || die "usage: run.sh bb5|bb6|bb7|di1 GUEST RUN [FAULT...]"
STEP=$1 G=$2 RUN=$3; shift 3
HERE=$(realpath "$(dirname "${BASH_SOURCE[0]}")")
SRC=$(realpath "$HERE/../..") W=$HOME/backotter-work
# (It patches ht1.sh: never the hosts' shared ~/backotter-work/testvm.)
[[ $SRC == */src ]] || die "$SRC isn't a copy WT/src of the tree (README.md)"
BIN=$(dirname "$SRC")/proof-bin HT=$SRC/testvm/holttest1d
[[ -x $BIN/bko-backup && -x $BIN/bko-holt && -x $BIN/rustic-bko ]] || die "no binaries in $BIN (build.sh)"
case $STEP in
    bb5) PORT=${PORT:-2696} ;;
    bb6) PORT=${PORT:-2697} ;;
    bb7) PORT=${PORT:-2698}; [[ $# == 0 ]] || die "bb7 takes no FAULT" ;;
    di1) PORT=${PORT:-2699}; [[ $# == 0 ]] || die "di1 takes no FAULT" ;;
    *) die "no proof $STEP (bb5 bb6 bb7 di1)" ;;
esac
PHASES=${PHASES:-source live rebuild verify faults}
"$HERE/bb5-patch.sh" "$HT/ht1.sh" >/dev/null || die "bb5-patch.sh doesn't fit $HT/ht1.sh"
read -r _ D M _ < <("$HT/ram-size.sh" "$G") || die "ram-size.sh has nothing for $G"
D=$(awk -v d="$D" -v x="${EXTRA_GIB:-8}" 'BEGIN { printf "%.1f", d + x }')
echo "$(date -u +%FT%TZ) $STEP $G $RUN: --reserve $D $M, faults: ${*:-none}, phases: $PHASES"
# (PHASES unquoted: a word each.)
# shellcheck disable=SC2086
WEAR_TAG=bko-backup:$RUN:$STEP-$G exec "$W/cmp-run.sh" --reserve "$D" "$M" \
    sudo -E HT_RAM=1 HT_PORT="$PORT" HT_VARIANT= HT_HOLT="$BIN/bko-holt" HT_RUSTIC="$BIN/rustic-bko" \
    BB5_LIVE="$HERE/$STEP-live.sh" BB5_BIN="$BIN" BB6_BIN="$BIN" BB5_FAULTS="$*" BB6_FAULTS="$*" \
    "$HT/ht1.sh" "$G" "$RUN" $PHASES
