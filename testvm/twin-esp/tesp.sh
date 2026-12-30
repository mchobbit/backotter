#!/usr/bin/env bash
# Two unmounted ESPs with one PARTUUID, backed up and restored by the stick with bko-holt from
# before (base) or after (fix) its fix.  Run as m on a test host, from the copy
# ~/backotter-work/tesp-wt (or tesp2-wt, ...), which holds testvm/, stick/ and SIDE-src/holt
# (docs/design/twin-esp-test.md):
#
#   tesp.sh build SIDE    build SIDE's bko-holt into bin/SIDE
#   tesp.sh check SIDE    is all here that SIDE's run needs? (read-only)
#   tesp.sh run SIDE      the run, under a reservation; logs/SIDE.pid, SIDE.exit, logs/SIDE/
#   tesp.sh table SIDE    what it shows (read-only)
#
# No Test2 ledger row, no t2, no claim.  The run's folder in the RAM disk goes when it ends.
# shellcheck disable=SC2015  # A && B || C: C is wanted when B fails too
set -uo pipefail

HERE=$(dirname "$(realpath "$0")")
D=$(dirname "$HERE")/holttest1d
WT=${HERE%/testvm/twin-esp}
W=/home/m/backotter-work
LOGS=$WT/logs RAM=/mnt/bko-ram
IMG=/bkoscratch/work/images/linux/test/backotter-live-linux-dev.20261228.a155ae9-amd64.img
ROOM="4 8"      # GiB of RAM disk and memory: alpine324-lvm's Q40 took 3.5, and every stick run 8

die() { echo "tesp: $*" >&2; exit 2; }
usage() { sed -n '2,/^# shellcheck/p' "$0" | sed '$d; s/^# \{0,1\}//' >&2; exit 2; }
on_host() {
    [[ $(id -un) == m ]] || die "run it as m"
    [[ $WT =~ ^"$W"/tesp[0-9]*-wt$ ]] || die "run it from $W/tesp-wt (or tesp2-wt, ...) on a test host, not from $WT"
    mountpoint -q "$RAM" || die "no RAM disk at $RAM"
    mkdir -p "$LOGS" || exit 2
}

cmd_build() {
    on_host
    local log=$LOGS/build-$1.log
    [[ -f $WT/$1-src/holt/Cargo.toml ]] || die "no $WT/$1-src/holt/Cargo.toml"
    mkdir -p "$WT/bin/$1" "$LOGS/build-$1" || exit 2
    HOLT_SRC=$WT/$1-src/holt HOLT_OUT=$WT/bin/$1 HOLT_LOGS=$LOGS/build-$1 "$D/build-holt.sh" --reserved "tesp-$1" linux >"$log" 2>&1 ||
        { echo "tesp: the build failed: $log" >&2; tail -n 5 "$log" >&2; return 1; }
    sha256sum "$WT/bin/$1/bko-holt"
}

cmd_check() {
    local bad=0 f
    has() { if [[ -f $1 ]]; then echo "ok   $1"; else echo "NOT  no $1"; bad=1; fi; }
    [[ $WT =~ ^"$W"/tesp[0-9]*-wt$ ]] || { echo "NOT  this copy is $WT, not $W/tesp-wt"; bad=1; }
    for f in "$IMG" "$W/vms/alpine324-uefi/alpine324-uefi.qcow2" "$WT/bin/$1/bko-holt" "$WT/stick/layer/usr/local/bin/bko-stick-restore" \
        /usr/share/OVMF/OVMF_CODE_4M.fd; do has "$f"; done
    for f in sfdisk mkfs.fat mmd mcopy qemu-img qemu-system-x86_64 ssh-keygen; do
        PATH=$PATH:/sbin:/usr/sbin command -v "$f" >/dev/null || { echo "NOT  no $f"; bad=1; }
    done
    [[ ! -e $RAM/tesp-$1 ]] || { echo "NOT  a run is at work, or its rest: $RAM/tesp-$1"; bad=1; }
    echo "room (RAM disk, memory in GiB): $("$W/cmp-run.sh" --free | tr '\n' ';')"
    ((bad)) || echo "check: ok"
    return $bad
}

cmd_run() {
    on_host
    [[ -x $WT/bin/$1/bko-holt ]] || die "no $WT/bin/$1/bko-holt (tesp.sh build $1)"
    [[ ! -e $LOGS/$1 ]] || die "$LOGS/$1 is there: this copy ran $1 already"
    local child rc
    echo $$ >"$LOGS/$1.pid"
    cd "$W" || exit 2
    # shellcheck disable=SC2016,SC2086  # HT_PORT is cmp-launch.sh's; ROOM is two words
    WEAR_TAG=stick:tesp-$1:alpine324-uefi "$D/cmp-launch.sh" $ROOM bash -c 'exec python3 "$@" --port "$HT_PORT"' - \
        "$HERE/tesp.py" run "$IMG" "$WT/bin/$1/bko-holt" "$RAM/tesp-$1" "$LOGS/$1" </dev/null &
    child=$!
    # (The run's PID is sudo's by then: root's to signal.)
    trap 'kill -TERM "$child" 2>/dev/null || sudo -n kill -TERM "$child"' TERM
    wait "$child"; rc=$?
    while ps -p "$child" >/dev/null 2>&1; do wait "$child"; rc=$?; done     # (a TERM ends the wait, not the run)
    echo "$rc" >"$LOGS/$1.exit"
    return "$rc"
}

[[ $# == 2 && ($2 == base || $2 == fix) ]] || usage
case $1 in
build) cmd_build "$2" ;;
check) cmd_check "$2" ;;
run) cmd_run "$2" ;;
table) exec python3 -I "$HERE/tesp.py" table "$2" "$LOGS/$2" ;;
*) usage ;;
esac
