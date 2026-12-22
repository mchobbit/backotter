#!/usr/bin/env bash
# img-refresh-holt.sh COMMIT CODE [PLATFORM...]: the bko-holt the next images
# are built with.  Copies HoltTest2's builds, T2_HOST_ROOT/holt-bin/CODE
# (bko-holt for linux, PLATFORM/bko-holt for the others), to
# BKO_WORK/holt-bin/PLATFORM/bko-holt by temp name and rename, and writes
# holt-bin/PLATFORM/COMMIT: COMMIT's 40 hex.  Nothing else writes that file.
# Then it writes holt-bin/SHA256SUMS anew, by temp name and rename: a
# "SHA256  PLATFORM/bko-holt" line for every PLATFORM/bko-holt there, refreshed
# or not (what promote-bins.sh's check and t2's --holt-bin read).  The old one
# goes before the first copy, so a refresh cut short leaves none, not a wrong
# one; the set's directory is flocked while it does, so two refreshes don't
# cross.
#
# PLATFORMs default to all seven.  linux-arm64 is refreshed only when named
# (docs/design/arm64.md A2: no image takes it, HoltTest2 doesn't build it; put
# build-holt.sh linux-arm64's bko-holt and bko-holt.build in CODE/linux-arm64/
# first), for backup-bin's arm64 bundle (stick/img-refresh-backup.sh); its
# directory gets a SHA256SUMS of its own too, as every set's linux-arm64/ has.
# Every source is checked before anything is written, against CODE/SHA256SUMS
# when that has its line; linux-arm64's, put there by hand, against its
# bko-holt.build, which must name this binary and COMMIT.  Refused while a
# build of the platform holds images/.lock-PLATFORM, which this script then
# holds until it ends, and when T2_HOST_ROOT isn't the default and
# BKO_WORK/holt-bin is the real one, under any of its names (a test writing to
# production's set).  COMMIT goes before the new binary lands and comes back
# after it: a refresh cut short leaves no COMMIT, and an image built then is
# refused (img-one.sh writes no bko-holt.commit).  Refused too while an image
# round holds this host (images/.round.lock, img-speed.md C10, D16: a holt-bin
# that moved between two of its units would mix the round's set); a shared
# flock on it is held to the end, so no round starts meanwhile.  Exit 0, 1 when a copy failed,
# 2 on bad usage or a refusal.
#
# Every image carries bko-rescue too (since 2026-12-14): refresh rescue-bin from
# the same COMMIT (stick/img-refresh-rescue.sh COMMIT [PLATFORM...], from
# build-holt.sh's HOLT_CRATE=rescue builds), or the next image round refuses
# the platforms whose holt-bin is newer than their rescue-bin (img_round.py's
# rescue_check).  And backup-bin, when the host has one: its bundles hold this
# set's bko-holt (stick/img-refresh-backup.sh COMMIT; img_round.py's
# backup_check refuses a round whose backup-bin has another).
set -uo pipefail
die() { echo "img-refresh-holt: $*" >&2; exit 2; }
ALL="linux freebsd netbsd openbsd dragonfly illumos haiku"
KNOWN="$ALL linux-arm64"   # (named only, never by default)
[[ $# -ge 2 ]] || die "usage: img-refresh-holt.sh COMMIT CODE [PLATFORM...]"
COMMIT=$1 CODE=$2; shift 2
[[ $COMMIT =~ ^[0-9a-f]{40}$ ]] || die "COMMIT: 40 hex, not '$COMMIT'"
[[ $CODE =~ ^[0-9a-f]{64}$ ]] || die "CODE: 64 hex, not '$CODE'"
W=${BKO_WORK:-/home/m/backotter-work}
HR=${T2_HOST_ROOT:-/bkoscratch/test2}
I=${BKO_IMG_DIR:-$W/images}
same_dir() { local a b; a=$(stat -Lc %d:%i -- "$1" 2>/dev/null) && b=$(stat -Lc %d:%i -- "$2" 2>/dev/null) && [[ $a == "$b" ]]; }
if [[ ${T2_HOST_ROOT:-/bkoscratch/test2} != /bkoscratch/test2 ]] && same_dir "$W/holt-bin" /home/m/backotter-work/holt-bin; then
    die "T2_HOST_ROOT=$T2_HOST_ROOT is a test's, and $W/holt-bin is the real set: set BKO_WORK to a world"
fi
SRC=$HR/holt-bin/$CODE
[[ -d $SRC ]] || die "no $SRC"
[[ $# -gt 0 ]] || set -- $ALL
if [[ -d $I ]]; then   # (C10: a round's lock, shared and held to the end of this script)
    exec {rl}>>"$I/.round.lock" || die "can't open $I/.round.lock"
    flock -n -s "$rl" || die "image round $(head -n 1 "$I/.round.lock" 2>/dev/null | cut -c1-120) holds this host ($I/.round.lock): wait for it to end, or stop it"
fi
rel() { if [[ $1 == linux ]]; then echo bko-holt; else echo "$1/bko-holt"; fi; }
for p; do
    [[ " $KNOWN " == *" $p "* ]] || die "PLATFORM: one of $KNOWN, not '$p'"
    f=$SRC/$(rel "$p")
    [[ -f $f ]] || die "no $f"
    want=$(awk -v f="$(rel "$p")" '{ n = $2; sub(/^\*/, "", n) } n == f { print $1; exit }' "$SRC/SHA256SUMS" 2>/dev/null)
    if [[ -n $want ]]; then
        got=$(sha256sum "$f" | cut -d' ' -f1)
        [[ $got == "$want" ]] || die "$f is ${got:0:12}, its SHA256SUMS says ${want:0:12}"
    fi
    if [[ $p == linux-arm64 ]]; then
        [[ -f $f.build ]] || die "no $f.build: HoltTest2 doesn't build linux-arm64's, so what this one is must be said (build-holt.sh writes it beside the binary: bring both)"
        b=$(awk '$1 == "sha256" { print $2 }' "$f.build") c=$(awk '$1 == "commit" { print $2 }' "$f.build")
        got=$(sha256sum "$f" | cut -d' ' -f1)
        [[ $got == "$b" ]] || die "$f is ${got:0:12}, bko-holt.build says ${b:0:12}"
        [[ $c == "$COMMIT" ]] || die "$f was built from commit ${c:-none}, not ${COMMIT:0:12} (bko-holt.build)"
    fi
    if [[ -d $I ]]; then   # (held to the end of this script: no build starts under the copy)
        exec {lk}>>"$I/.lock-$p" || die "can't open $I/.lock-$p"
        flock -n "$lk" || die "a build of $p is under way ($I/.lock-$p is held)"
    fi
done
# The set's SHA256SUMS: held from here to the end (a second refresh waits), gone until rewritten.
mkdir -p "$W/holt-bin" && exec {sl}<"$W/holt-bin" || die "can't open $W/holt-bin"
flock -w 300 "$sl" || die "another refresh holds $W/holt-bin"
rm -f "$W/holt-bin/SHA256SUMS" || die "can't remove $W/holt-bin/SHA256SUMS"
ex=0
for p; do
    d=$W/holt-bin/$p
    if mkdir -p "$d" && cp "$SRC/$(rel "$p")" "$d/.bko-holt.tmp.$$" && chmod 755 "$d/.bko-holt.tmp.$$" &&
       echo "$COMMIT" >"$d/.COMMIT.tmp.$$" && rm -f "$d/COMMIT" &&
       mv -f "$d/.bko-holt.tmp.$$" "$d/bko-holt" && mv -f "$d/.COMMIT.tmp.$$" "$d/COMMIT" &&
       { [[ $p != linux-arm64 ]] || { (cd "$d" && sha256sum ./COMMIT ./bko-holt) >"$d/.SHA256SUMS.tmp.$$" &&
         mv -f "$d/.SHA256SUMS.tmp.$$" "$d/SHA256SUMS"; }; }; then
        echo "$p: bko-holt of $(cut -c1-12 <<<"$CODE"), commit ${COMMIT:0:7}"
    else
        rm -f "$d/.bko-holt.tmp.$$" "$d/.COMMIT.tmp.$$" "$d/.SHA256SUMS.tmp.$$"
        echo "img-refresh-holt: $p: not refreshed" >&2; ex=1
    fi
done
t=$W/holt-bin/.SHA256SUMS.tmp.$$
if (cd "$W/holt-bin" && for q in $(printf '%s\n' $KNOWN | LC_ALL=C sort); do
        [[ ! -f $q/bko-holt ]] || sha256sum "$q/bko-holt" || exit 1
    done) >"$t" && (cd "$W/holt-bin" && sha256sum -c --quiet --strict "${t##*/}") && mv -f "$t" "$W/holt-bin/SHA256SUMS"; then
    echo "SHA256SUMS: $(wc -l <"$W/holt-bin/SHA256SUMS") platforms"
else
    rm -f "$t"; echo "img-refresh-holt: $W/holt-bin/SHA256SUMS not written" >&2; ex=1
fi
exit "$ex"
