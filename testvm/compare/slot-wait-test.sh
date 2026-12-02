#!/usr/bin/env bash
# The waits for a guest slot end: guest-slot.sh's slot_take with a WAIT_S
# gives up (status 1) once that has passed, and run-all.sh makes a step that
# can never have its guests (more than MAX_GUESTS, or MAX_GUESTS 0) a FAIL row
# from the start, which --dry-run shows.  Both used to wait for ever.  Run as
# m on a test host (Linux: flock, pgrep, /proc; run-all.sh's profiles and
# ~/backotter-work/vms):
#
#   testvm/compare/slot-wait-test.sh      (any copy's: it tests the one beside it)
#
# One ok or FAIL line per check; exit 1 if any FAILs.
set -uo pipefail
HERE=$(dirname "$(realpath "$0")")
T=$(mktemp -d) fails=0 pids=()
ok() { echo "ok   $*"; }
bad() { echo "FAIL $*"; fails=$((fails + 1)); }
check() { local what=$1; shift; if "$@"; then ok "$what"; else bad "$what"; fi; }
cleanup() { local p; for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done; rm -rf "$T"; }
trap cleanup EXIT
R=65400-65409   # a port range no QEMU of ours is on

# 1: slot_take MAX RANGE WAIT_S with every slot held: status 1 after WAIT_S.
take() {  # MAX WAIT_S: slot_take's status, in a shell of its own, bounded by 30 s
    BKO_SLOT_DIR=$T/slots BKO_SLOT_POLL_S=1 timeout 30 bash -c \
        '. "$1/guest-slot.sh"; slot_take "$2" "$3" "$4"; r=$?; [[ $r != 0 || -n ${BKO_GUEST_SLOT:-} ]] || r=9; exit $r' \
        - "$HERE" "$1" "$R" "$2"
}
mkdir -p "$T/slots-$R"
# (-o: the lock is flock's own, not its sleep's, so a kill of flock frees it.)
flock -o "$T/slots-$R/slot.1" sleep 120 & holder=$! pids+=("$holder")
until [[ -e $T/slots-$R/slot.1 ]] && ! flock -n "$T/slots-$R/slot.1" true; do sleep 0.1; done
s=$SECONDS; take 1 3; r=$? d=$((SECONDS - s))
check "1: slot_take 1 R 3 with its one slot held: status 1, not $r (124: waited for ever)" test "$r" = 1
check "1: after about 3 s ($d s)" test "$d" -ge 2 -a "$d" -le 8
# 2: a free slot is taken at once, WAIT_S or not.
r=$(take 2 3; echo $?)
check "2: slot_take 2 R 3 with one slot free: taken (status 0, BKO_GUEST_SLOT set), not $r" test "$r" = 0
r=$(take 2 0; echo $?)
check "2: and with no WAIT_S (0): taken, not $r" test "$r" = 0
# 3: one freed while it waits is taken.
( sleep 2; kill "$holder" $(pgrep -P "$holder") ) &
r=$(take 1 20; echo $?)
check "3: slot_take 1 R 20 gets the slot freed while it waits: status 0, not $r" test "$r" = 0

# 4: run-all.sh --dry-run with MAX_GUESTS=0 on a guest platform: its steps are
# FAIL rows from the start.  (Empty BIN_DIR: the dry run says it would refuse
# for the binaries too, exit 2; the plan is printed all the same.)
mkdir -p "$T/bin"
OLD_BIN=none UNCHECKED_BINARIES=1 MAX_GUESTS=0 ANY_HOST=1 timeout 60 "$HERE/run-all.sh" --dry-run \
    --platforms zfsguests "$T/bin" "$T/logs" >"$T/dry.out" 2>&1
n=$(grep -c '^-- zfsguests/' "$T/dry.out") f=$(grep -Ec '^    a FAIL row: needs 1 guest\(s\), and .+ has MAX_GUESTS 0: never run$' "$T/dry.out")
check "4: --dry-run with MAX_GUESTS=0: each zfsguests step ($n) a FAIL row from the start ($f)" test "$n" -gt 0 -a "$f" = "$n"
grep -q '^-- zfsguests/' "$T/dry.out" || sed 's/^/     out: /' "$T/dry.out" | tail -n 15

# 5: run-all.sh's own acquire() (the host, sparse and COUNT_OTHERS=0 slots):
# status 1 after WAIT_S with the semaphore full, its count unchanged; taken when free.
mkdir -p "$T/log/.sem"; echo 2 >"$T/log/.sem/host"
sed -n '/^acquire() {/,/^}/p' "$HERE/run-all.sh" >"$T/acquire.sh"
acq() {  # MAX WAIT_S: acquire's status, bounded by 30 s
    LOG=$T/log COUNT_OTHERS=0 timeout 30 bash -c 'sleep() { command sleep 1; }; . "$1"; acquire host 1 "$2" "$3"' - "$T/acquire.sh" "$1" "$2"
}
acq 2 3; r=$?
check "5: run-all's acquire with the semaphore full: status 1 after WAIT_S, not $r (124: waited for ever)" test "$r" = 1
check "5: the semaphore's count is unchanged" test "$(cat "$T/log/.sem/host")" = 2
acq 3 3; r=$?
check "5: and one free is taken: status 0 and a count of 3, not $r and $(cat "$T/log/.sem/host")" test "$r/$(cat "$T/log/.sem/host")" = 0/3
# The limit is over every legitimate wait: a step's 6 h and a build's 4 h before it.
w=$(sed -n 's/.*left=.*//; s/.* w=${RUNALL_SLOT_WAIT_S:-\([0-9]*\)}.*/\1/p' "$HERE/run-all.sh")
check "5: run-all.sh's default RUNALL_SLOT_WAIT_S ($w) is over twice a step's longest timeout" test "${w:-0}" -ge 43200

((fails == 0)) && echo "slot-wait-test: all passed" || echo "slot-wait-test: $fails FAILed"
((fails == 0))
