#!/usr/bin/env bash
# img-refresh-rescue.sh COMMIT [PLATFORM...]: the bko-rescue the next images
# are built with (docs/design/rescue-tui.md, "The set and the images", RT9).
# Every image carries it, as bko-holt (since 2026-12-14): an image build
# without the platform's bko-rescue here is refused, so refresh it from the
# same COMMIT as holt-bin's (img-refresh-holt.sh), or a later one.
# Copies build-holt.sh's HOLT_CRATE=rescue builds, RESCUE_BUILD/PLATFORM/
# bko-rescue (default /bkoscratch/rescue-build/bin, build-holt.sh's default
# HOLT_OUT), to RESCUE_BIN/PLATFORM/bko-rescue (default BKO_WORK/rescue-bin)
# by temp name and rename, and writes RESCUE_BIN/PLATFORM/COMMIT: COMMIT's 40
# hex, the commit the binary was built from (checked, below).
# Nothing else writes that file.
# Then it writes RESCUE_BIN/SHA256SUMS anew, by temp name and rename: a
# "SHA256  PLATFORM/bko-rescue" line for every PLATFORM/bko-rescue there,
# refreshed or not.  The old one goes before the first copy, so a refresh cut
# short leaves none, not a wrong one; the set's directory is flocked while it
# does, so two refreshes don't cross.  As img-refresh-holt.sh writes holt-bin.
#
# PLATFORMs default to all eight: linux, linux-arm64 (built natively on an
# arm64 host, then copied into RESCUE_BUILD), freebsd, netbsd, openbsd,
# dragonfly, illumos and haiku.  Every source is checked before anything is
# written: there, against RESCUE_BUILD/SHA256SUMS when that has its line, and
# its header test passed (build-holt.sh's PLATFORM/bko-rescue.abi.txt beside
# it says "abi: ok" and no "abi: FAIL"; build-holt.sh exits 3 otherwise).
# And the build's own record, PLATFORM/bko-rescue.built, must name COMMIT and
# the binary's sha256: COMMIT is compared with what was built, never taken on
# trust.  It must name the flag against Rust issue 164297 too
# (docs/rust-fault-164297.md); BKO_ALLOW_NO_UNROLL_FIX=1 takes a build without
# it, with a WARNING: the user's call alone.
# bko-rescue's own tests must have passed at COMMIT too, in the
# linux or linux-arm64 build there (its record's "tests=ok N") and failed in
# neither, whichever PLATFORMs are asked for.  For production's set (below) a
# build of another commit from the same sources counts as well.  So the builds
# come from
#   git archive COMMIT rescue holt/src/json.rs holt/src/bip39-english.txt testvm/rescue
# and one built elsewhere is copied with its .abi.txt, .built and .code.
# Each copy must be the binary that was checked before it is renamed into place:
# a build can land in RESCUE_BUILD while this one waits for another refresh.
# COMMIT goes before the new binary lands and comes back after it: a refresh
# cut short leaves no COMMIT, and the image round's check (img_round.py's
# rescue_check: holt-bin/P/COMMIT must be rescue-bin/P/COMMIT or an ancestor
# of it) then refuses the platform.
#
# Production's set (/home/m/backotter-work/rescue-bin, by any name) takes only a
# bko-rescue whose own tests passed: gate:rescue (GateTest2) must have a valid,
# committed PASS with every file it is keyed on as COMMIT has it (bko-rescue's
# sources and tests, and what they read of holt/), and no failure of them since:
# where the layer is due at COMMIT, an older commit's PASS isn't enough.
# testvm/test2/gate/rescue-pass COMMIT looks for it in t2's ledger; it is asked
# here when this script runs where that ledger and COMMIT's checkout are (the
# controller).  A build host has neither: ask on the controller, and give the
# word it prints, COMMIT:ROW:CODE, as RESCUE_PASS.  No PASS refuses the refresh.
# Each build must be COMMIT's too, whatever build lies there: CODE, the digest
# of bko-rescue's sources as COMMIT has them, must be the one build-holt.sh
# recorded of the tree it built (PLATFORM/bko-rescue.code beside the binary,
# with the binary's own sha256).  No git is needed here for it, an uncommitted
# edit is no commit's, and a build made at another commit counts where the
# sources are the same.  No record, or another's, refuses the refresh.
# RESCUE_UNTESTED=1 does without both, and says so (the user's override only),
# not without the build's own record and tests.  A staging set, and a world of
# BKO_WORK's (rg's), needs neither.
#
# Staging: RESCUE_BIN names another directory (a staging set, say, while the
# real one must not move).  Writing the real set (BKO_WORK/rescue-bin, under
# any of its names) is refused while a build of the platform holds
# images/.lock-PLATFORM, which this script then holds until it ends, and while
# an image round holds this host (images/.round.lock, img-speed.md C10, D16; a
# shared flock on it held to the end, so no round starts meanwhile), as
# img-refresh-holt.sh does; a staging set takes neither lock (no build reads
# it).  Refused too when T2_HOST_ROOT isn't the default and RESCUE_BIN is the
# real set (a test writing to production's set), and when RESCUE_BUILD is
# RESCUE_BIN itself.  Exit 0, 1 when a copy failed, 2 on bad usage or a
# refusal.
set -uo pipefail
die() { echo "img-refresh-rescue: $*" >&2; exit 2; }
ALL="linux linux-arm64 freebsd netbsd openbsd dragonfly illumos haiku"
[[ $# -ge 1 ]] || die "usage: img-refresh-rescue.sh COMMIT [PLATFORM...]"
COMMIT=$1; shift
[[ $COMMIT =~ ^[0-9a-f]{40}$ ]] || die "COMMIT: 40 hex, not '$COMMIT'"
W=${BKO_WORK:-/home/m/backotter-work}
I=${BKO_IMG_DIR:-$W/images}
SRC=${RESCUE_BUILD:-/bkoscratch/rescue-build/bin}
DST=${RESCUE_BIN:-$W/rescue-bin}
record() { sed -n "s/^$2=//p" "$1" 2>/dev/null | head -n 1; }   # FILE KEY: a .built's value
# flagged FILE RUST: FILE's build record names the flag against Rust issue 164297, or this refuses.
flagged() {
    [[ $2 != *-unroll-runtime=false* ]] || return 0
    [[ ${BKO_ALLOW_NO_UNROLL_FIX:-} == 1 ]] ||
        die "$1's record names no -unroll-runtime=false (its Rust: '${2:0:80}'): Rust issue 164297 can make it wrong" \
            "(docs/rust-fault-164297.md): build it again (BKO_ALLOW_NO_UNROLL_FIX=1 takes it as it is: the user's call)"
    echo "img-refresh-rescue: WARNING: $1 is without the flag against Rust issue 164297: taken anyway (BKO_ALLOW_NO_UNROLL_FIX=1)" >&2
}
tree="(build-holt.sh HOLT_CRATE=rescue) from: git archive $COMMIT rescue holt/src/json.rs holt/src/bip39-english.txt testvm/rescue"
same_dir() { local a b; a=$(stat -Lc %d:%i -- "$1" 2>/dev/null) && b=$(stat -Lc %d:%i -- "$2" 2>/dev/null) && [[ $a == "$b" ]]; }
# is_dir A B: A and B are the same directory, by device and inode when A is there, else by path.
is_dir() { if [[ -d $1 ]]; then same_dir "$1" "$2"; else [[ $(realpath -m -- "$1") == "$(realpath -m -- "$2")" ]]; fi; }
# The real set: BKO_WORK's, or production's, by any name.
real=no prod=no
is_dir "$DST" /home/m/backotter-work/rescue-bin && prod=yes
{ [[ $prod == yes ]] || is_dir "$DST" "$W/rescue-bin"; } && real=yes
if [[ ${T2_HOST_ROOT:-/bkoscratch/test2} != /bkoscratch/test2 && $prod == yes ]]; then
    die "T2_HOST_ROOT=$T2_HOST_ROOT is a test's, and $DST is the real set: set BKO_WORK or RESCUE_BIN to a world's"
fi
[[ -d $SRC ]] || die "no $SRC (RESCUE_BUILD: build-holt.sh's HOLT_CRATE=rescue output, PLATFORM/bko-rescue)"
! same_dir "$SRC" "$DST" || die "RESCUE_BUILD and RESCUE_BIN are the same directory, $DST"
[[ $# -gt 0 ]] || set -- $ALL
if [[ $real == yes && -d $I ]]; then   # (C10: a round's lock, shared and held to the end of this script)
    exec {rl}>>"$I/.round.lock" || die "can't open $I/.round.lock"
    flock -n -s "$rl" || die "image round $(head -n 1 "$I/.round.lock" 2>/dev/null | cut -c1-120) holds this host ($I/.round.lock): wait for it to end, or stop it"
fi
# Production's set: COMMIT's bko-rescue passed its own tests (gate:rescue); CODE, the digest of its sources.
code=
if [[ $prod == yes && ${RESCUE_UNTESTED:-} == 1 ]]; then
    echo "img-refresh-rescue: RESCUE_UNTESTED=1: ${COMMIT:0:7}'s bko-rescue goes on the next images without gate:rescue's PASS, and these builds' sources unchecked: only their own records say that they are ${COMMIT:0:7}'s" >&2
elif [[ $prod == yes ]]; then
    pass=${RESCUE_PASS:-}
    if [[ -z $pass ]]; then
        ask=$(dirname "$0")/../testvm/test2/gate/rescue-pass
        pass=$("$ask" "$COMMIT") ||
            die "no gate:rescue PASS for ${COMMIT:0:7}'s bko-rescue (above): run t2 GateTest2 rescue at that commit; on a build host, give what 'testvm/test2/gate/rescue-pass $COMMIT' prints on the controller as RESCUE_PASS"
    fi
    [[ $pass =~ ^$COMMIT:([a-z0-9-]+-[0-9]{8}T[0-9]{6}Z-[0-9a-f]{8}):([0-9a-f]{64})$ ]] ||
        die "RESCUE_PASS is no PASS for ${COMMIT:0:7}: '${pass:0:160}' (testvm/test2/gate/rescue-pass $COMMIT prints COMMIT:ROW:CODE)"
    code=${BASH_REMATCH[2]}
    echo "gate:rescue: PASS for ${COMMIT:0:7}'s bko-rescue, row ${BASH_REMATCH[1]}"
fi
declare -A sum=()   # each source's, as checked
for p; do
    [[ " $ALL " == *" $p "* ]] || die "PLATFORM: one of $ALL, not '$p'"
    f=$SRC/$p/bko-rescue
    [[ -f $f ]] || die "no $f"
    got=$(sha256sum "$f" | cut -d' ' -f1)
    [[ $got =~ ^[0-9a-f]{64}$ ]] || die "can't read $f"
    sum[$p]=$got
    want=$(awk -v f="$p/bko-rescue" '{ n = $2; sub(/^\*/, "", n) } n == f { print $1; exit }' "$SRC/SHA256SUMS" 2>/dev/null)
    [[ -z $want || $got == "$want" ]] || die "$f is ${got:0:12}, its SHA256SUMS says ${want:0:12}"
    a=$f.abi.txt
    [[ -f $a ]] || die "no $a: its header test's output (build-holt.sh HOLT_CRATE=rescue writes it beside the binary)"
    if grep -q '^abi: FAIL' "$a" || ! grep -q '^abi: ok' "$a"; then
        die "$f's header test didn't pass ($a): $(grep -m 1 '^abi: FAIL' "$a" || echo 'no "abi: ok" line')"
    fi
    b=$f.built
    [[ -f $b ]] || die "no $b: nothing says which commit $f was built from: build $p again $tree"
    [[ $(record "$b" sha256) == "${sum[$p]}" ]] || die "$f isn't the binary its build recorded ($b): build $p again $tree"
    flagged "$f" "$(record "$b" rust)"
    if [[ -n $code ]]; then   # its sources, by the digest build-holt.sh took of the tree it built
        is="" of=""
        again="build it from that commit's (git archive $COMMIT rescue holt/src/json.rs holt/src/bip39-english.txt testvm/rescue, unpacked into an empty HOLT_SRC, then HOLT_CRATE=rescue build-holt.sh --reserved RUN $p: docs/design/rescue-tui.md, \"The first image round after this\", step 4) and run this again"
        [[ -f $f.code ]] || die "no $f.code, so nothing says that $f is from ${COMMIT:0:7}'s sources: $again"
        read -r is of <"$f.code"
        [[ $of == "${sum[$p]}" ]] || die "$f.code is another binary's than $f, so nothing says that this one is from ${COMMIT:0:7}'s sources: $again"
        [[ $is == "$code" ]] || die "$f was built from other sources than ${COMMIT:0:7}'s (digest ${is:0:12}, not ${code:0:12}): $again"
    else                      # its commit, by its own record
        [[ $(record "$b" commit) != unknown ]] || die "$f was built from an unknown commit ($b): a checkout's tree, or one of a commit too old to have rescue/COMMIT (then take a later COMMIT, a descendant of holt-bin's): build $p again $tree"
        [[ $(record "$b" commit) == "$COMMIT" ]] || die "$f was built from commit $(record "$b" commit), not $COMMIT ($b): build $p again $tree"
    fi
    if [[ $real == yes && -d $I ]]; then   # (held to the end of this script: no build starts under the copy)
        exec {lk}>>"$I/.lock-$p" || die "can't open $I/.lock-$p"
        flock -n "$lk" || die "a build of $p is under way ($I/.lock-$p is held)"
    fi
done
tested=
for q in linux linux-arm64; do
    b=$SRC/$q/bko-rescue.built
    t=$(record "$b" tests)
    if [[ $(record "$b" commit) == "$COMMIT" ]]; then
        [[ $t != FAIL ]] || die "bko-rescue's own tests failed at $COMMIT, in the $q build ($b; build-holt.sh's test.log names them)"
    else   # (another commit's: the same sources' count, a failure of it doesn't)
        [[ -n $code && $(head -c 64 "$SRC/$q/bko-rescue.code" 2>/dev/null) == "$code" ]] || continue
    fi
    [[ $t != "ok "* ]] || tested=$q
done
[[ -n $tested ]] || die "bko-rescue's own tests have not passed at $COMMIT: no linux or linux-arm64 build in $SRC says so (tests=ok in its bko-rescue.built; now: linux \"$(record "$SRC/linux/bko-rescue.built" tests)\", linux-arm64 \"$(record "$SRC/linux-arm64/bko-rescue.built" tests)\"): build one $tree"
[[ -z $code ]] || echo "built from ${COMMIT:0:7}'s sources, ${code:0:12}: $*"
# The set's SHA256SUMS: held from here to the end (a second refresh waits), gone until rewritten.
mkdir -p "$DST" && exec {sl}<"$DST" || die "can't open $DST"
flock -w 300 "$sl" || die "another refresh holds $DST"
rm -f "$DST/SHA256SUMS" || die "can't remove $DST/SHA256SUMS"
ex=0
for p; do
    d=$DST/$p
    if mkdir -p "$d" && cp "$SRC/$p/bko-rescue" "$d/.bko-rescue.tmp.$$" && chmod 755 "$d/.bko-rescue.tmp.$$" &&
       { [[ $(sha256sum "$d/.bko-rescue.tmp.$$" | cut -d' ' -f1) == "${sum[$p]}" ]] ||
         { echo "img-refresh-rescue: $SRC/$p/bko-rescue isn't the build that was checked any more: run this again" >&2; false; }; } &&
       echo "$COMMIT" >"$d/.COMMIT.tmp.$$" && rm -f "$d/COMMIT" &&
       mv -f "$d/.bko-rescue.tmp.$$" "$d/bko-rescue" && mv -f "$d/.COMMIT.tmp.$$" "$d/COMMIT"; then
        echo "$p: bko-rescue $(sha256sum "$d/bko-rescue" | cut -c1-12), commit ${COMMIT:0:7}"
    else
        rm -f "$d/.bko-rescue.tmp.$$" "$d/.COMMIT.tmp.$$"
        echo "img-refresh-rescue: $p: not refreshed" >&2; ex=1
    fi
done
t=$DST/.SHA256SUMS.tmp.$$
if (cd "$DST" && for q in $(printf '%s\n' $ALL | LC_ALL=C sort); do
        [[ ! -f $q/bko-rescue ]] || sha256sum "$q/bko-rescue" || exit 1
    done) >"$t" && (cd "$DST" && sha256sum -c --quiet --strict "${t##*/}") && mv -f "$t" "$DST/SHA256SUMS"; then
    n=$(wc -l <"$DST/SHA256SUMS" | tr -d ' ')
    if [[ $real == yes ]]; then echo "SHA256SUMS: $n platforms"; else echo "SHA256SUMS: $n platforms (a staging set, $DST)"; fi
else
    rm -f "$t"; echo "img-refresh-rescue: $DST/SHA256SUMS not written" >&2; ex=1
fi
exit "$ex"
