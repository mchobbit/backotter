#!/usr/bin/env bash
# The test of bko-holt's Gentoo faults, before (base) and after (fix) their
# fixes.  Run as m on a test host, from the copy ~/backotter-work/gbt-wt (or
# gbt2-wt, ...), which holds testvm/, base-src/holt and fix-src/holt:
#
#   gbt.sh check                 is all here that this host's runs need? (read-only)
#   gbt.sh build SIDE            build SIDE's bko-holt into bin/SIDE
#   gbt.sh run SIDE CASE GUEST   one whole ht1.sh run, /bkoscratch/holttest1d/gbt-SIDE-CASE/GUEST
#   gbt.sh stop SIDE GUEST       the stopped steps, by ht1-debug.sh and in-rescuer.py
#   gbt.sh lane NAME [--list]    a fixed list of those, in turn
#   gbt.sh table                 what the runs on this host show (read-only)
#
# SIDE: base or fix.  CASE: plain; two-entries, version (gentoo-sdboot); link,
# xattr (gentoo-ugrd).  GUEST of stop: gentoo-uki or gentoo-ugrd.
# NAME: cage, copland, czerny, clementi (that host's alone, but copland's may
# run on cage too: check there covers both, table both once it was started) or
# common.
#
# Everything goes to logs/ in the copy: a lane's steps to STEP.log and
# STEP.exit, its own PID to lane-NAME.pid, its end to lane-NAME.exit (0 every
# step ran, 1 it stopped, 143 TERM), stop's records to stop-SIDE-GUEST/.  A lane
# goes on after a FAIL; it stops when a run refuses to start or fails by the harness, and when a stop
# step couldn't finish.  TERM to a lane goes on to the step at work, and the
# lane then ends; a stop step first ends what it is doing and leaves its run up
# (one still waiting for its room leaves the line, and nothing stays).
# No run writes a Test2 ledger row.  Nothing here deletes anything: ht1.sh,
# ht1-debug.sh and build-holt.sh clean up after themselves.
# shellcheck disable=SC2015  # A && B || C: C is wanted when B fails too
set -uo pipefail

HERE=$(dirname "$(realpath "$0")")
D=$(dirname "$HERE")/holttest1d
WT=${HERE%/testvm/gentoo-faults}
W=/home/m/backotter-work
LOGS=$WT/logs
RUNS=/bkoscratch/holttest1d
RAM=/mnt/bko-ram

die() { echo "gbt: $*" >&2; exit 2; }
usage() { sed -n '2,/^# shellcheck/p' "$0" | sed '$d; s/^# \{0,1\}//' >&2; exit 2; }
is_side() { [[ $1 == base || $1 == fix ]] || die "SIDE: base or fix, not '$1'"; }
is_copy() { [[ $WT =~ ^"$W"/gbt[0-9]*-wt$ ]]; }
on_host() {
    [[ $(id -un) == m ]] || die "run it as m"
    is_copy || die "run it from $W/gbt-wt (or gbt2-wt, ...) on a test host, not from $WT"
    mountpoint -q "$RAM" || die "no RAM disk at $RAM"
    mkdir -p "$LOGS" || exit 2
}
# HT_GUEST_DIR of GUEST; none for those in the vms folder.
guest_dir() { [[ $1 == gentoo || $1 == gentoo-systemd ]] || echo "/bkoscratch/gentoofin-wt/$1/vms/$1"; }
with_guest_dir() { local d; d=$(guest_dir "$1"); [[ -z $d ]] || export HT_GUEST_DIR=$d; }
free_port() { [[ -z $(ss -Hltn "sport = :$1" 2>/dev/null) ]]; }
debug_port() { local p; for p in 2692 2694 2696; do free_port $p && free_port $((p + 1)) && { echo $p; return; }; done; return 1; }

lane_steps() {
    case $1 in
    cage) printf '%s\n' "run fix plain gentoo-btrfs" "run base link gentoo-ugrd" "run fix link gentoo-ugrd" \
        "run base xattr gentoo-ugrd" "run fix xattr gentoo-ugrd" ;;
    copland) printf '%s\n' "run fix plain gentoo-ugrd" "run fix plain gentoo-luks" "stop base gentoo-ugrd" "stop fix gentoo-ugrd" ;;
    czerny) printf '%s\n' "run fix plain gentoo-sdboot" "run base two-entries gentoo-sdboot" "run fix two-entries gentoo-sdboot" \
        "run base version gentoo-sdboot" "run fix version gentoo-sdboot" ;;
    clementi) printf '%s\n' "run fix plain gentoo-uki" "stop base gentoo-uki" "stop fix gentoo-uki" ;;
    common) printf '%s\n' "run fix plain gentoo" "run fix plain gentoo-systemd" ;;
    *) die "no lane '$1': cage, copland, czerny, clementi or common" ;;
    esac
}

# This host's lane.
own_lane() { local h; h=$(hostname -s); case $h in cage|copland|czerny|clementi) echo "$h" ;; *) echo common ;; esac; }

# What else is at work with GUEST here, a line each: a run that an ht1 script is
# at work on, a debugging run, a job in the ledger or its line.
at_work() {
    local g=$1 p f
    for f in "$RAM"/holttest1d/*/"$g"/.ht/pid "$RUNS"/*/"$g"/.ht/pid; do
        # (The PID of a run long over may be another program's by now.)
        [[ -f $f ]] && read -r p <"$f" && [[ $p =~ ^[0-9]+$ ]] && tr '\0' ' ' 2>/dev/null <"/proc/$p/cmdline" | grep -q ht1 && echo "a run is at work: ${f%/.ht/pid} (pid $p)"
    done
    for f in "$RAM/holttest1d/debug/$g" "$RAM/holttest1d/debug-state/$g"; do [[ ! -e $f ]] || echo "a debugging run is here: $f"; done
    while read -r p f; do
        [[ -n $p ]] && ps -p "$p" >/dev/null 2>&1 && echo "a job in the ledger or its line: $p $f"
    done < <(cat "$RAM/.reserve" "$RAM/.reserve.wait" 2>/dev/null | awk -v g="$g" '{ for (i = 5; i <= NF; i++) if ($i == g) { print; next } }')
    return 0
}

cmd_check() {
    local bad=0 g d f s p guests lane; lane=$(own_lane)
    no() { echo "NOT  $*"; bad=1; }
    mapfile -t guests < <({ lane_steps "$lane"; [[ $lane != cage ]] || lane_steps copland; } | awk '{ print $NF }' | sort -u)
    is_copy || no "this copy is $WT, not $W/gbt-wt (or gbt2-wt, ...)"
    for g in "${guests[@]}"; do
        d=$(guest_dir "$g"); d=${d:-$W/vms/$g}
        if [[ -f $d/$g.qcow2 && -f $d/id_ed25519 ]]; then echo "ok   $g: $d"; else no "$g: no $g.qcow2 and id_ed25519 in $d"; fi
        while read -r f; do no "$g: $f"; done < <(at_work "$g")
    done
    for s in base fix; do
        f=$WT/bin/$s/bko-holt
        if [[ -x $f ]] && p=$("$f" --version 2>&1); then echo "ok   $s: $p, sha256 $(sha256sum "$f" | cut -d' ' -f1)"; else no "$s: no working $f (gbt.sh build $s)"; fi
    done
    ! cmp -s "$WT/bin/base/bko-holt" "$WT/bin/fix/bko-holt" || no "base and fix are the same bko-holt"
    for f in "$RUNS/rescuer/rescuer.qcow2" "$RUNS/rescuer/rescuer-uefi.qcow2" "$W/vms/ubuntu26-uefi/id_ed25519"; do
        [[ -f $f ]] && echo "ok   $f" || no "no $f"
    done
    for p in f2fs-tools jfsutils; do
        compgen -G "$RUNS/bin/${p}_*.deb" >/dev/null && echo "ok   $p's deb" || no "no $RUNS/bin/${p}_*.deb"
    done
    f=$W/bko-bin/linux/rustic-bko
    p=$(awk '$2 ~ /^[*]?(\.\/)?linux\/rustic-bko$/ { print $1; exit }' "$W/bko-bin/SHA256SUMS" 2>/dev/null)
    [[ -n $p && $(sha256sum "$f" 2>/dev/null | cut -d' ' -f1) == "$p" ]] && echo "ok   $f" || no "$f isn't there as its SHA256SUMS has it"
    if p=$("$W/cmp-run.sh" --free); then echo "room (RAM disk, memory in GiB): ${p//$'\n'/; }"; else no "cmp-run.sh --free failed"; fi
    if p=$(debug_port); then echo "ok   port $p for stop"; else no "no free pair of ports in 2692-2697"; fi
    ((bad)) || echo "check: ok"
    return $bad
}

cmd_build() {
    is_side "$1"; on_host
    local src=$WT/$1-src/holt log=$LOGS/build-$1.log rc=0
    [[ -f $src/Cargo.toml ]] || die "no $src/Cargo.toml"
    mkdir -p "$WT/bin/$1" "$LOGS/build-$1" || exit 2
    HOLT_SRC=$src HOLT_OUT=$WT/bin/$1 HOLT_LOGS=$LOGS/build-$1 "$D/build-holt.sh" --reserved "gbt-$1" linux >"$log" 2>&1 || rc=$?
    ((rc == 0)) || { echo "gbt: the build failed (exit $rc): $log" >&2; tail -n 5 "$log" >&2; return 1; }
    sha256sum "$WT/bin/$1/bko-holt"
}

cmd_run() {
    local side=$1 case=$2 g=$3 disk mem prep="" busy
    is_side "$side"; on_host
    case $case:$g in
    plain:gentoo|plain:gentoo-*) ;;
    two-entries:gentoo-sdboot|version:gentoo-sdboot|link:gentoo-ugrd|xattr:gentoo-ugrd) prep=$HERE/prep-$case.sh ;;
    *) die "no case '$case' for guest '$g'" ;;
    esac
    [[ -x $WT/bin/$side/bko-holt ]] || die "no $WT/bin/$side/bko-holt (gbt.sh build $side)"
    busy=$(at_work "$g"); [[ -z $busy ]] || die "$g: $busy"
    read -r _ disk mem _ < <("$D/ram-size.sh" "$g") && [[ -n $mem ]] || die "ram-size.sh gives no size for $g"
    with_guest_dir "$g"
    [[ -z $prep ]] || export HT_SOURCE_PREP=$prep
    export HT_NO_T2_ROW=1 HT_HOLT=$WT/bin/$side/bko-holt HT_PROBE=$HERE/probe.sh
    cd "$W" || exit 2
    # (exec: a TERM to this PID is the job's, as cmp-launch.sh says.)
    WEAR_TAG=ht1:gbt-$side-$case:$g exec "$D/cmp-launch.sh" "$disk" "$mem" sudo -E "$D/ht1.sh" "$g" "gbt-$side-$case"
}

cmd_stop() {
    local side=$1 g=$2 through m r st out port up="" term="" unplaced="" busy modes=()
    is_side "$side"; on_host
    case $g in
    gentoo-uki) through=boot modes=(sweep stop-token uki-no-size "finish --no-boot") ;;
    gentoo-ugrd) through=restore modes=(stop-ugrd "finish --no-boot") ;;
    *) die "GUEST of stop: gentoo-uki or gentoo-ugrd, not '$g'" ;;
    esac
    r=$RAM/holttest1d/debug/$g st=$RAM/holttest1d/debug-state/$g out=$LOGS/stop-$side-$g
    [[ -x $WT/bin/$side/bko-holt ]] || die "no $WT/bin/$side/bko-holt (gbt.sh build $side)"
    if sudo test -e "$r" || sudo test -e "$st"; then die "a debugging run of $g is on this host already ($r, $st)"; fi
    busy=$(at_work "$g"); [[ -z $busy ]] || die "$g: $busy"
    [[ ! -e $out ]] || die "$out is there already: move it away first"
    port=$(debug_port) || die "no free pair of ports in 2692-2697"
    mkdir "$out" || exit 2
    export HT_PORT=$port HT_NO_T2_ROW=1
    with_guest_dir "$g"

    trap 'term=1; echo "gbt: TERM: this ends after the step at work"' TERM
    dbg() { "$D/ht1-debug.sh" "$g" "$@"; }
    # In the rescuer, an hour at most (sudo's own timeout: ssh runs as root here).
    # shellcheck disable=SC2024  # the logs are m's
    inside() { sudo -E timeout -k 30 3900 "$D/ht1-debug.sh" "$g" ssh "$1"; }
    left() {
        echo "gbt: stop $side $g: $1"
        [[ -z $up ]] || cat <<END
gbt: the run is left up, its room still reserved.  Its logs so far: $out, $r/logs
  look: HT_PORT=$port ${HT_GUEST_DIR:+HT_GUEST_DIR=$HT_GUEST_DIR }$D/ht1-debug.sh $g status      (or: ssh)
  end:  HT_PORT=$port ${HT_GUEST_DIR:+HT_GUEST_DIR=$HT_GUEST_DIR }$D/ht1-debug.sh $g done
END
        exit 1
    }
    # NAME WHAT...: a step, its output in OUT/NAME.txt.
    step() {
        local name=$1 child rc; shift
        [[ -z $term ]] || left "TERM before $name"
        echo "== $name"; "$@" >"$out/$name.txt" 2>"$out/$name.err" </dev/null &
        child=$!
        wait "$child"; rc=$?
        # (A TERM ends the wait, not the step.)
        while ps -p "$child" >/dev/null 2>&1; do leave_line; sleep 1; done
        [[ -z $term ]] || { wait "$child"; rc=$?; }
        return $rc
    }
    # After a TERM: a setup still in cmp-run.sh's line for its room leaves it.  Its
    # holder, a cmp-run.sh, is m's until it has the room, then sudo's.
    leave_line() {
        local p=""
        read -r p 2>/dev/null <"$st/reserve.pid"
        [[ $p =~ ^[0-9]+$ ]] && ! grep -q "^$p " "$RAM/.reserve" 2>/dev/null && grep -qz '/cmp-run\.sh$' "/proc/$p/cmdline" 2>/dev/null || return 0
        kill "$p" && unplaced=1
    }

    # The side's bko-holt, where setup finds one already and keeps it.
    up=1
    sudo install -d -o "$(id -u)" -g "$(id -g)" "$st" "$st/tmp" && cp "$WT/bin/$side/bko-holt" "$st/bko-holt" || left "its bko-holt couldn't be put in $st"
    if [[ $g == gentoo-uki ]]; then HT_SOURCE_PREP=$HERE/prep-token.sh step setup dbg setup; else step setup dbg setup; fi || {
        # Without its room it started nothing: only its own folders go.
        [[ -z $unplaced ]] || { dbg "done" && up=""; }
        left "${unplaced:+TERM while it waited for its room: }setup failed ($out/setup.txt)"
    }
    step again dbg again "$through" || left "again $through failed ($out/again.txt)"
    inside 'mkdir -p /run/gbt && cat >/run/gbt.py' <"$HERE/in-rescuer.py" 2>"$out/copy.err" || left "in-rescuer.py couldn't be copied in ($out/copy.err)"
    for m in "${modes[@]}"; do
        step "mode-${m%% *}" inside "timeout -k 10 3600 python3 -I -u /run/gbt.py $m" || left "$m failed ($out/mode-${m%% *}.txt, .err)"
        grep '^RESULT' "$out/mode-${m%% *}.txt"
    done
    step gbt-run inside 'tar -C /run -cf - gbt bko-holt/log' && mv "$out/gbt-run.txt" "$out/gbt-run.tar" || left "the rescuer's logs couldn't be copied"
    step verify dbg verify   # (a FAIL is a finding)
    grep '^RESULT' "$r/report.txt" || left "verify gave no RESULT ($out/verify.txt)"
    ! grep -q '^RESULT.*harness' "$r/report.txt" || left "verify failed by the harness"
    # shellcheck disable=SC2024  # the copy is m's
    sudo tar -C "$r" -cf - report.txt logs dumps | tar -C "$out" --no-same-permissions -xf - &&
        [[ -s $out/report.txt && -s $out/logs/rebuild-load.log && -s $out/dumps/src.json ]] || left "the records couldn't be copied"
    [[ -z $term ]] || left "TERM before done"
    dbg "done" || left "done failed"
    echo "gbt: stop $side $g: ended; records in $out"
}

# Why a lane can't go on after a run (exit RC, begun at SINCE), or nothing.
run_broke() {  # RC SINCE SIDE CASE GUEST
    local rep=$RUNS/gbt-$3-$4/$5/report.txt last
    (($1 != 2)) || { echo "it refused to start"; return; }
    (($1 < 128)) || { echo "a signal ended it (exit $1)"; return; }
    [[ -f $rep && $(stat -c %Y "$rep") -ge $2 ]] || { echo "it left no report ($rep)"; return; }
    last=$(tail -n 1 "$rep")
    [[ $last == RESULT:* ]] || { echo "its report has no RESULT"; return; }
    [[ $last != *harness* ]] || { echo "$last"; return; }
    # Another run of the guest had the mount point: ht1.sh calls that a plain FAIL.
    ! grep -Eq '^FAIL mount the (source read-only|restored disk)' "$rep" || grep -hs '^vm-mount: .*already' "${rep%/*}"/logs/{backup,verify}-mount.log | head -n 1
}

cmd_lane() {
    local name=$1 steps s n why="" rc since child="" term="" end=0
    steps=$(lane_steps "$name") || exit 2
    [[ ${2:-} != --list ]] || { echo "$steps"; return 0; }
    [[ $name == common || $(hostname -s) == "$name" || $name:$(hostname -s) == copland:cage ]] || die "lane $name runs on $name, not on $(hostname -s)"
    on_host
    echo $$ >"$LOGS/lane-$name.pid"
    # The child alone gets the TERM (a run's PID is sudo's by then: root's to signal).
    trap 'term=1; [[ -z $child ]] || kill -TERM "$child" 2>/dev/null || sudo -n kill -TERM "$child"' TERM
    while read -r s; do
        [[ -z $term ]] || break
        n=$LOGS/${s// /-}; since=$(date +%s)
        echo "$(date -u +%FT%TZ) $s ($n.log)"
        # shellcheck disable=SC2086  # the step's words
        "$HERE/gbt.sh" $s >"$n.log" 2>&1 </dev/null &
        child=$!
        wait "$child"; rc=$?
        # (A TERM ends the wait, not the step.)
        while ps -p "$child" >/dev/null 2>&1; do wait "$child"; rc=$?; done
        child=""
        echo "$rc" >"$n.exit"
        if [[ $s == run* ]]; then
            # shellcheck disable=SC2086
            why=$(run_broke "$rc" "$since" ${s#run })
        elif ((rc != 0)); then why="it didn't finish"; fi
        echo "$(date -u +%FT%TZ) $s: exit $rc${why:+: $why}"
        [[ -z $why ]] || { end=1; echo "gbt: lane $name stopped: $s: $why"; break; }
    done <<<"$steps"
    [[ -z $term ]] || end=143
    echo "$end" >"$LOGS/lane-$name.exit"
    return "$end"
}

cmd_table() {
    local lane; lane=$(own_lane)
    { lane_steps "$lane"; [[ $lane != cage || ! -e $LOGS/lane-copland.pid ]] || lane_steps copland; } |
        "$HERE/table.py" --steps - --runs "$RUNS" --logs "$LOGS"
}

case ${1:-}:$# in
check:1) cmd_check ;;
build:2) cmd_build "$2" ;;
run:4) cmd_run "$2" "$3" "$4" ;;
stop:3) cmd_stop "$2" "$3" ;;
lane:2) cmd_lane "$2" ;;
lane:3) [[ $3 == --list ]] || usage; cmd_lane "$2" --list ;;
table:1) cmd_table ;;
*) usage ;;
esac
