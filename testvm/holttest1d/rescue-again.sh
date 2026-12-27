#!/usr/bin/env bash
# bko-rescue's "Try again" after a "Start again" whose close failed, on a real guest
# (rescue-again.py, beside this file, says what is done and what is judged):
#
#   rescue-again.sh NEW OLD TREE:VARIANT[:RUN] ...
#
# NEW is a copy of the repository's tree, never a checkout: this script puts rescue-again.py in
# rescue-drive.py's place there (a hashed input of recorded cells, so it isn't edited).  OLD
# is a copy of the tree the old bko-rescue is built from: rescue/, holt/src/json.rs,
# holt/src/bip39-english.txt and testvm/rescue of 2d8543be0.  Both under
# ~/backotter-work/*-wt/.  TREE, new or old, is whose bko-rescue runs; bko-holt and the
# harness are NEW's.  VARIANT is A, B or C.  RUN (default tra-TREE-VARIANT, in lower case)
# names the run's folder, /bkoscratch/holttest1d/RUN/GUEST-rescue-full.
#
# Run it as m on an amd64 test host whose image pin is there (t2-host tool img pin linux).
# Each run is a HoltTest1 of a BIOS guest with btrfs (TRA_GUEST, default fedora44) with
# HT_VARIANT=rescue and HT_RESCUE_UI=full, on port TRA_PORT (default 22871), under a
# reservation of TRA_DISK and TRA_MEM GiB (defaults 9 and 4: the guest's 6 and a second
# copy).  It writes no ledger row.  The binaries are built once, by build-holt.sh, into
# TRA_LOGS (default /bkoscratch/tra-wt), where the runs' logs go too.
# After a change of the sources, delete TRA_LOGS/bin-* first: what is there is used.
#
# A line for each run: "== RUN (TREE VARIANT) ht1 exit N: " and PASS, THE OLD FAULT (what TREE
# old must give), FAIL, UNEXPECTED or HARNESS; then load.log's runs, and ht1.sh's own FAIL
# lines (with TREE old there is one, of the driver's).  The old fault is, in B, "only boot,
# only close" after Try again, and Done; in A, no run at all: it goes on with format, which
# bko-holt refuses before it writes (remake_after_restore), and the Failure screen says so.
# To judge a kept RUN.again.json anew: rescue-again.py verdict TREE FILE HT1_EXIT.  Exit 0: every run gave what its TREE
# must; 1: one didn't; 2: it couldn't start.
set -u
die() { echo "rescue-again: $*" >&2; exit 2; }
(($# >= 3)) || die "rescue-again.sh NEW OLD TREE:VARIANT[:RUN] ..."
W=$HOME/backotter-work
NEW=$(realpath -e "$1") && OLD=$(realpath -e "$2") || die "no such tree"
shift 2
for t in "$NEW" "$OLD"; do
    [[ $t == "$(realpath "$W")"/*-wt/* ]] || die "$t isn't in ~/backotter-work/*-wt/"
    [[ ! -e $t/.git ]] || die "$t is a checkout: give a copy"
    [[ -f $t/rescue/Cargo.toml && -f $t/holt/src/json.rs ]] || die "$t has no rescue/ or holt/src/json.rs"
done
for x; do
    [[ $x =~ ^(new|old):[ABC](:[a-z0-9-]{1,20})?$ ]] || die "$x: TREE:VARIANT[:RUN], as new:A"
done
[[ $(id -u) != 0 && $(uname -m) == x86_64 ]] || die "as m, on an amd64 host"
G=${TRA_GUEST:-fedora44} P=${TRA_PORT:-22871} L=${TRA_LOGS:-/bkoscratch/tra-wt}
H=$NEW/testvm/holttest1d RAM=/mnt/bko-ram/tra-wt
PIN=/bkoscratch/test2/img-pin/linux
[[ -f $PIN/rescuer.img && ! -e $PIN/bins-stale ]] || die "no usable image pin in $PIN (t2-host tool img pin linux)"
export PATH=$HOME/.cargo/bin:$PATH
cd "$W" || exit 2
mkdir -p "$L" || exit 2

# The driver's place in this copy: the original beside it, then ours over it (again after a
# new copy of the tree, whose rescue-drive.py is the original).
if grep -q '^class Line' "$H/rescue-drive.py"; then
    cp -p "$H/rescue-drive.py" "$H/rescue-drive-plain.py" || exit 2
fi
grep -q '^class Line' "$H/rescue-drive-plain.py" || die "no original rescue-drive.py in $H"
rm -f "$H/rescue-drive.py" && cp -p "$H/rescue-again.py" "$H/rescue-drive.py" || exit 2

# build NAME CRATE SOURCE BINARY: $L/bin-NAME/BINARY, unless it is there.
build() {
    local o=$L/bin-$1 t=$RAM/$1 rc
    [[ ! -x $o/$4 ]] || return 0
    mkdir -p "$o" "$L/build-$1"
    WEAR_TAG=tra:build ./cmp-run.sh --reserve 3 4 env PATH="$PATH" TMPDIR="$t" HOLT_CRATE="$2" HOLT_SRC="$3" HOLT_OUT="$o" HOLT_LOGS="$L/build-$1" \
        sh -c 'mkdir -p "$TMPDIR" && exec "$0" linux' "$H/build-holt.sh" > "$L/build-$1.log" 2>&1
    rc=$?
    rm -rf "$t"; rmdir "$RAM" 2>/dev/null
    # (3: built, but the header test or bko-rescue's own tests failed: said, and used.)
    ((rc != 3)) || echo "note: $1's build: exit 3, its tests failed: $L/build-$1.log"
    [[ $rc == [03] && -x $o/$4 ]] || { rm -f "$o/$4"; tail -n 3 "$L/build-$1.log" >&2; die "$1's build failed (exit $rc): $L/build-$1.log"; }
}
build holt holt "$NEW/holt" bko-holt
for x; do
    case $x in new:*) build new rescue "$NEW" bko-rescue ;; old:*) build old rescue "$OLD" bko-rescue ;; esac
done
sha256sum "$L"/bin-*/bko-holt "$L"/bin-*/bko-rescue 2>/dev/null

all=0
for x; do
    IFS=: read -r tree v r <<< "$x"
    r=${r:-tra-$tree-${v,,}}
    out=/bkoscratch/holttest1d/$r/$G-rescue-full
    [[ ! -e $out ]] || die "$out is there already: name another RUN ($x:NAME)"
    ! ss -Hltn "sport = :$P" | grep -q . || die "port $P is in use"
    WEAR_TAG=ht1:$r:$G HT_PORT=$P HT_NO_T2_ROW=1 HT_VARIANT=rescue HT_RESCUE_UI=full HT_RESCUE_AGAIN=$v \
        HT_RESCUE_BIN=$L/bin-$tree/bko-rescue HT_RESCUE_HOLT=$L/bin-holt/bko-holt \
        ./cmp-run.sh --reserve "${TRA_DISK:-9}" "${TRA_MEM:-4}" sudo -E "$H/ht1.sh" "$G" "$r" > "$L/$r.log" 2>&1
    rc=$?
    # (ht1.sh runs as root: a copy of ours, to be read as m.)
    # shellcheck disable=SC2024  # (m writes it, as meant)
    sudo cat "$out/logs/rescue/again.json" > "$L/$r.again.json" 2>/dev/null
    line=$(python3 -B "$H/rescue-again.py" verdict "$tree" "$L/$r.again.json" "$rc") || all=1
    echo "== $r ($tree $v) ht1 exit $rc: $line"
    grep -E '^(FAIL|HARNESS|RESULT)' "$L/$r.log" | cut -c1-400
    echo "   logs: $L/$r.log, $out/logs/rescue/"
done
exit $all
