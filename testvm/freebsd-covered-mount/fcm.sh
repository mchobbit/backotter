#!/usr/bin/env bash
# A file system mounted by hand over one that FreeBSD's fstab mounts through a link: restored by
# bko-holt before (base) and after (fix) commit 84f89a004.  Run as m on a test host, from the copy
# ~/backotter-work/fcm-wt (or fcm2-wt, ...), which holds testvm/, base-src/holt and fix-src/holt
# (docs/design/freebsd-covered-mount-test.md):
#
#   fcm.sh guest          make guest/freebsd15: the farm's freebsd15 and a blank second disk
#   fcm.sh build SIDE     build SIDE's bko-holt for FreeBSD into bin/SIDE
#   fcm.sh check          is all here that a run needs? (read-only)
#   fcm.sh run SIDE       one whole ht1.sh run, /bkoscratch/holttest1d/fcm-SIDE/freebsd15
#   fcm.sh both           base, then fix; logs/both.pid, both.exit (0 both ran, 1 not, 143 TERM)
#   fcm.sh table [--files]   what the runs show (read-only)
#
# No run writes a Test2 ledger row.  Nothing here deletes anything: ht1.sh and holt-cross.sh
# clean up after themselves.
# shellcheck disable=SC2015  # A && B || C: C is wanted when B fails too
set -uo pipefail

HERE=$(dirname "$(realpath "$0")")
D=$(dirname "$HERE")/holttest1d
WT=${HERE%/testvm/freebsd-covered-mount}
W=/home/m/backotter-work
G=freebsd15
LOGS=$WT/logs GUEST=$WT/guest/$G VMS=$W/vms/$G
RAM=/mnt/bko-ram RUNS=/bkoscratch/holttest1d

die() { echo "fcm: $*" >&2; exit 2; }
usage() { sed -n '2,/^# shellcheck/p' "$0" | sed '$d; s/^# \{0,1\}//' >&2; exit 2; }
is_side() { [[ $1 == base || $1 == fix ]] || die "SIDE: base or fix, not '$1'"; }
bin() { echo "$WT/bin/$1/cross/freebsd/bko-holt"; }   # (holt-cross.sh wants that end)
on_host() {
    [[ $(id -un) == m ]] || die "run it as m"
    [[ $WT =~ ^"$W"/fcm[0-9]*-wt$ ]] || die "run it from $W/fcm-wt (or fcm2-wt, ...) on a test host, not from $WT"
    mountpoint -q "$RAM" || die "no RAM disk at $RAM"
    mkdir -p "$LOGS" || exit 2
}

cmd_guest() {
    on_host
    [[ ! -e $GUEST ]] || die "$GUEST is there already"
    [[ -f $VMS/$G.qcow2 && -f $VMS/id_ed25519 ]] || die "no $G on this host ($VMS)"
    mkdir -p "$GUEST" && ln -s "$VMS/$G.qcow2" "$VMS/id_ed25519" "$GUEST/" &&
        qemu-img create -q -f qcow2 "$GUEST/data.qcow2" 1G &&
        echo "$(cat "$VMS/vm-run-options" 2>/dev/null) --disk data.qcow2" >"$GUEST/vm-run-options" || die "couldn't make $GUEST"
    echo "$GUEST"
}

cmd_build() {
    is_side "$1"; on_host
    local out log=$LOGS/build-$1.log; out=$(dirname "$(bin "$1")")
    [[ -f $WT/$1-src/holt/Cargo.toml ]] || die "no $WT/$1-src/holt/Cargo.toml"
    mkdir -p "$out" "$LOGS/build-$1" || exit 2
    HOLT_SRC=$WT/$1-src/holt HOLT_OUT=$out HOLT_LOGS=$LOGS/build-$1 "$D/holt-cross.sh" --reserved "fcm-$1" freebsd >"$log" 2>&1 ||
        { echo "fcm: the build failed: $log" >&2; tail -n 5 "$log" "$LOGS/build-$1/build.log" >&2; return 1; }
    sha256sum "$(bin "$1")"
}

cmd_check() {
    local bad=0 f s
    has() { if [[ -f $1 ]]; then echo "ok   $1"; else echo "NOT  no $1"; bad=1; fi; }
    [[ $WT =~ ^"$W"/fcm[0-9]*-wt$ ]] || { echo "NOT  this copy is $WT, not $W/fcm-wt"; bad=1; }
    for f in "$GUEST/$G.qcow2" "$GUEST/id_ed25519" "$GUEST/data.qcow2" "$W/vms/freebsd15-ufs/id_ed25519" "$W/bko-bin/freebsd/rustic-bko"; do has "$f"; done
    for s in base fix; do has "$(bin "$s")"; done
    if cmp -s "$(bin base)" "$(bin fix)"; then echo "NOT  base and fix are the same bko-holt"; bad=1; fi
    for s in base fix; do
        [[ ! -e $RAM/holttest1d/fcm-$s/$G ]] || { echo "NOT  a run is at work, or its rest: $RAM/holttest1d/fcm-$s/$G"; bad=1; }
    done
    echo "room (RAM disk, memory in GiB): $("$W/cmp-run.sh" --free | tr '\n' ';')"
    ((bad)) || echo "check: ok"
    return $bad
}

cmd_run() {
    is_side "$1"; on_host
    local disk mem
    [[ -f $(bin "$1") ]] || die "no $(bin "$1") (fcm.sh build $1)"
    [[ -f $GUEST/data.qcow2 ]] || die "no $GUEST (fcm.sh guest)"
    read -r _ disk mem _ < <("$D/ram-size.sh" "$G") && [[ -n $mem ]] || die "ram-size.sh gives no size for $G"
    HT_HOLT=$(bin "$1")
    export HT_HOLT HT_NO_T2_ROW=1 HT_GUEST_DIR=$GUEST HT_BSD_HOOK=$HERE/hook.sh
    cd "$W" || exit 2
    # (exec: a TERM to this PID is the job's, as cmp-launch.sh says.)
    WEAR_TAG=ht1:fcm-$1:$G exec "$D/cmp-launch.sh" "$disk" "$mem" sudo -E "$D/ht1.sh" "$G" "fcm-$1"
}

cmd_both() {
    on_host
    local s rc child="" term="" end=0
    echo $$ >"$LOGS/both.pid"
    # (A run's PID is sudo's by then: root's to signal.)
    trap 'term=1; [[ -z $child ]] || kill -TERM "$child" 2>/dev/null || sudo -n kill -TERM "$child"' TERM
    for s in base fix; do
        [[ -z $term ]] || break
        "$HERE/fcm.sh" run "$s" >"$LOGS/run-$s.log" 2>&1 </dev/null &
        child=$!
        wait "$child"; rc=$?
        # (A TERM ends the wait, not the run.)
        while ps -p "$child" >/dev/null 2>&1; do wait "$child"; rc=$?; done
        child=""
        echo "$(date -u +%FT%TZ) $s: exit $rc, $(tail -n 1 "$RUNS/fcm-$s/$G/report.txt" 2>/dev/null || echo "no report")"
        # (ht1.sh: 0 PASS, 1 FAIL; anything else, it refused or was stopped.)
        ((rc < 2)) || { end=1; break; }
    done
    [[ -z $term ]] || end=143
    echo "$end" >"$LOGS/both.exit"
    return "$end"
}

case ${1:-}:$# in
guest:1) cmd_guest ;;
build:2) cmd_build "$2" ;;
check:1) cmd_check ;;
run:2) cmd_run "$2" ;;
both:1) cmd_both ;;
table:1|table:2) shift; exec "$HERE/table.py" --runs "$RUNS" "$@" ;;
*) usage ;;
esac
