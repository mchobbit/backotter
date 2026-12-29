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
# linux and linux-arm64 get bko-mondo too, which the Linux image carries
# (docs/design/mondo-unpack.md, "In the rescue image"): from MONDO_BUILD
# (default /bkoscratch/mondo-build/bin), PLATFORM/bko-mondo and its
# bko-mondo.build, as build-holt.sh's HOLT_CRATE=mondo writes them.  Its .build
# must name this binary and COMMIT itself (no older commit is taken for it, as
# one is for bko-holt).  Missing, or another commit's, it refuses the refresh
# before anything is written, so a new bko-holt never lands beside an older
# bko-mondo.  Both land while COMMIT is gone, and with them their record,
# holt-mondo: "commit HEX", then the SHA-256 of each and its path in the image.
# Nothing but this script, img-xcopy.sh and promote-bins.sh writes one: the
# image's build takes no bko-holt or bko-mondo that isn't the record's.
# SHA256SUMS has a line for each program.
#
# PLATFORMs default to all seven.  linux-arm64 is refreshed only when named
# (docs/design/arm64.md A2: no image takes it, HoltTest2 doesn't build it; put
# build-holt.sh linux-arm64's bko-holt and bko-holt.build in CODE/linux-arm64/
# first), for backup-bin's arm64 bundle (stick/img-refresh-backup.sh); its
# directory gets a SHA256SUMS of its own too, as every set's linux-arm64/ has
# (of bko-mondo and holt-mondo too).
# Every source is checked before anything is written.  linux-arm64's, put there
# by hand, against its bko-holt.build, which must name this binary and COMMIT;
# every other against its line in CODE/SHA256SUMS: no SHA256SUMS, or no line for
# it, refuses the refresh.  COMMIT is checked against what HoltTest2 built,
# never taken on trust: CODE/BUILD-INFO's first line ("bko-holt code CODE
# (holt SHORT[.dirty]), ...", testvm/test2/t2lib/holt.py's build_info_text)
# must name CODE, and each PLATFORM's build the commit it was made from: its
# own line's "commit SHORT[.dirty]" (a build from before builds carried one:
# the first line's SHORT).  A build from a dirty tree (.dirty) or of an
# unknown commit (?) is refused; one of a SHORT that COMMIT doesn't start
# with is taken only when this checkout's git shows bko-holt's code (holt/
# less tests/ and *.md, what CODE covers) the same at SHORT and COMMIT (a
# build made at an earlier commit, reused by a later run), said so; else
# refused.  Each build's record (its BUILD-INFO line, or its .build) must name
# the flag against Rust issue 164297 (docs/rust-fault-164297.md):
# BKO_ALLOW_NO_UNROLL_FIX=1 takes one without it, with a WARNING, the user's
# call alone.  Each copy is
# checked against its sum again before it is renamed into place.  Refused while a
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
MB=${MONDO_BUILD:-/bkoscratch/mondo-build/bin}
[[ -d $SRC ]] || die "no $SRC"
[[ $# -gt 0 ]] || set -- $ALL
if [[ $* != linux-arm64 ]]; then   # (its bko-holt.build says what it is)
# What HoltTest2 built CODE from (BUILD-INFO's first line): COMMIT, and a clean tree.
[[ -f $SRC/SHA256SUMS ]] || die "no $SRC/SHA256SUMS: nothing to check the builds against"
[[ -f $SRC/BUILD-INFO ]] || die "no $SRC/BUILD-INFO: nothing says which commit CODE was built from"
info=$(head -n 1 "$SRC/BUILD-INFO")
[[ $info =~ ^bko-holt\ code\ ([0-9a-f]{64})\ \(holt\ ([0-9a-f]{7}|\?)(\.dirty)?\) ]] ||
    die "$SRC/BUILD-INFO's first line isn't HoltTest2's: '${info:0:120}'"
[[ ${BASH_REMATCH[1]} == "$CODE" ]] || die "$SRC/BUILD-INFO names code ${BASH_REMATCH[1]:0:12}, not ${CODE:0:12}"
first=${BASH_REMATCH[2]}${BASH_REMATCH[3]}
fi
GIT=$(cd "$(dirname "$0")/.." && pwd)    # (this checkout: the commits' bko-holt code)
# same_code A B: whether bko-holt's code (what CODE covers: holt/ less
# holt/tests/ and *.md) is the same at commits A and B, in this checkout's git.
same_code() {
    local a b
    a=$(git -C "$GIT" rev-parse -q --verify "$1^{commit}" 2>/dev/null) &&
        b=$(git -C "$GIT" rev-parse -q --verify "$2^{commit}" 2>/dev/null) || return 2
    git -C "$GIT" diff --quiet "$a" "$b" -- holt ':(exclude)holt/tests' ':(exclude,glob)holt/**/*.md'
}
declare -A sum=()   # each source's, as checked
if [[ -d $I ]]; then   # (C10: a round's lock, shared and held to the end of this script)
    exec {rl}>>"$I/.round.lock" || die "can't open $I/.round.lock"
    flock -n -s "$rl" || die "image round $(head -n 1 "$I/.round.lock" 2>/dev/null | cut -c1-120) holds this host ($I/.round.lock): wait for it to end, or stop it"
fi
rel() { if [[ $1 == linux ]]; then echo bko-holt; else echo "$1/bko-holt"; fi; }
has_mondo() { [[ $1 == linux || $1 == linux-arm64 ]]; }
# flagged FILE RUST: FILE's build record names the flag against Rust issue 164297, or this refuses.
flagged() {
    [[ $2 != *-unroll-runtime=false* ]] || return 0
    [[ ${BKO_ALLOW_NO_UNROLL_FIX:-} == 1 ]] ||
        die "$1's record names no -unroll-runtime=false (its Rust: '${2:0:80}'): Rust issue 164297 can make it wrong" \
            "(docs/rust-fault-164297.md): build it again (BKO_ALLOW_NO_UNROLL_FIX=1 takes it as it is: the user's call)"
    echo "img-refresh-holt: WARNING: $1 is without the flag against Rust issue 164297: taken anyway (BKO_ALLOW_NO_UNROLL_FIX=1)" >&2
}
declare -A msum=()   # each bko-mondo's, as checked
# note FILE.build KEY: its value.
note() { awk -v k="$2" '$1 == k { print $2; exit }' "$1"; }
check_mondo() {  # P
    local f=$MB/$1/bko-mondo want c got
    [[ -f $f && -f $f.build ]] ||
        die "no $f with its bko-mondo.build: the Linux image carries bko-mondo, of bko-holt's commit: build it from ${COMMIT:0:12} (HOLT_CRATE=mondo build-holt.sh $1), or name MONDO_BUILD"
    want=$(note "$f.build" sha256) c=$(note "$f.build" commit)
    got=$(sha256sum "$f" | cut -d' ' -f1)
    [[ $got == "$want" ]] || die "$f is ${got:0:12}, bko-mondo.build says ${want:0:12}"
    [[ $c == "$COMMIT" ]] || die "$f was built from commit ${c:-none}, not ${COMMIT:0:12} (bko-mondo.build): build it again from COMMIT"
    flagged "$f" "$(grep -m 1 '^rust ' "$f.build")"
    msum[$1]=$got
}
for p; do
    [[ " $KNOWN " == *" $p "* ]] || die "PLATFORM: one of $KNOWN, not '$p'"
    f=$SRC/$(rel "$p")
    [[ -f $f ]] || die "no $f"
    if [[ $p == linux-arm64 ]]; then
        [[ -f $f.build ]] || die "no $f.build: HoltTest2 doesn't build linux-arm64's, so what this one is must be said (build-holt.sh writes it beside the binary: bring both)"
        want=$(awk '$1 == "sha256" { print $2 }' "$f.build") c=$(awk '$1 == "commit" { print $2 }' "$f.build")
        got=$(sha256sum "$f" | cut -d' ' -f1)
        [[ $got == "$want" ]] || die "$f is ${got:0:12}, bko-holt.build says ${want:0:12}"
        [[ $c == "$COMMIT" ]] || die "$f was built from commit ${c:-none}, not ${COMMIT:0:12} (bko-holt.build)"
        flagged "$f" "$(grep -m 1 '^rust ' "$f.build")"
    else
    # The commit this platform's build was made from: its BUILD-INFO line's
    # (holt.py's build_info_text: "sha256 HEX REL ... commit SHORT[.dirty]").
    built=$(awk -v f="$(rel "$p")" '$1 == "sha256" && $3 == f { if ($(NF - 1) == "commit") print $NF; exit }' "$SRC/BUILD-INFO")
    [[ -n $built ]] || built=$first
    [[ $built =~ ^([0-9a-f]{7}|\?)(\.dirty)?$ ]] || die "$SRC/BUILD-INFO names no commit this reads for $p's build: '${built:0:40}'"
    [[ $built != "?"* ]] || die "$p: $SRC was built from an unknown commit ($SRC/BUILD-INFO): build it again from COMMIT"
    [[ $built != *.dirty ]] || die "$p: $SRC was built from a dirty tree, holt $built ($SRC/BUILD-INFO): build it again from a clean checkout of COMMIT"
    if [[ $COMMIT != "$built"* ]]; then
        same_code "$built" "$COMMIT"
        case $? in
            0) echo "$p: built from holt $built, whose bko-holt code is ${COMMIT:0:7}'s (git diff -- holt): taken as ${COMMIT:0:7}'s" ;;
            1) die "$p: $SRC was built from holt $built, not ${COMMIT:0:7}, and bko-holt's code differs between them ($SRC/BUILD-INFO): give the commit it names, or run HoltTest2 at COMMIT" ;;
            *) die "$p: $SRC was built from holt $built, not ${COMMIT:0:7} ($SRC/BUILD-INFO), and $GIT's git doesn't know both to compare their bko-holt code: give the commit it names, or fetch it" ;;
        esac
    fi
    want=$(awk -v f="$(rel "$p")" '{ n = $2; sub(/^\*/, "", n) } n == f { print $1; exit }' "$SRC/SHA256SUMS" 2>/dev/null)
    [[ $want =~ ^[0-9a-f]{64}$ ]] || die "$SRC/SHA256SUMS has no line for $(rel "$p"): nothing to check $f against"
    got=$(sha256sum "$f" | cut -d' ' -f1)
    [[ $got == "$want" ]] || die "$f is ${got:0:12}, its SHA256SUMS says ${want:0:12}"
    flagged "$f" "$(awk -v f="$(rel "$p")" '$1 == "sha256" && $3 == f { sub(/^.* rustc /, "rustc "); print; exit }' "$SRC/BUILD-INFO")"
    fi
    sum[$p]=$want
    ! has_mondo "$p" || check_mondo "$p"
    if [[ -d $I ]]; then   # (held to the end of this script: no build starts under the copy)
        exec {lk}>>"$I/.lock-$p" || die "can't open $I/.lock-$p"
        flock -n "$lk" || die "a build of $p is under way ($I/.lock-$p is held)"
    fi
done
# The set's SHA256SUMS: held from here to the end (a second refresh waits), gone until rewritten.
mkdir -p "$W/holt-bin" && exec {sl}<"$W/holt-bin" || die "can't open $W/holt-bin"
flock -w 300 "$sl" || die "another refresh holds $W/holt-bin"
rm -f "$W/holt-bin/SHA256SUMS" || die "can't remove $W/holt-bin/SHA256SUMS"
# mondo_copy P: bko-mondo, as checked, and the record of the two to their temporary names in the set.
mondo_copy() {
    has_mondo "$1" || return 0
    local d=$W/holt-bin/$1
    cp "$MB/$1/bko-mondo" "$d/.bko-mondo.tmp.$$" && chmod 755 "$d/.bko-mondo.tmp.$$" &&
        [[ $(sha256sum "$d/.bko-mondo.tmp.$$" | cut -d' ' -f1) == "${msum[$1]}" ]] &&
        printf 'commit %s\n%s  /usr/local/bin/bko-holt\n%s  /usr/local/bin/bko-mondo\n' "$COMMIT" "${sum[$1]}" "${msum[$1]}" \
            >"$d/.holt-mondo.tmp.$$" && chmod 644 "$d/.holt-mondo.tmp.$$"
}
mondo_land() {
    has_mondo "$1" || return 0
    local d=$W/holt-bin/$1
    mv -f "$d/.bko-mondo.tmp.$$" "$d/bko-mondo" && mv -f "$d/.holt-mondo.tmp.$$" "$d/holt-mondo"
}
ex=0
for p; do
    d=$W/holt-bin/$p
    if mkdir -p "$d" && cp "$SRC/$(rel "$p")" "$d/.bko-holt.tmp.$$" && chmod 755 "$d/.bko-holt.tmp.$$" &&
       [[ $(sha256sum "$d/.bko-holt.tmp.$$" | cut -d' ' -f1) == "${sum[$p]}" ]] &&   # (no build landed since the checks)
       mondo_copy "$p" &&
       echo "$COMMIT" >"$d/.COMMIT.tmp.$$" && rm -f "$d/COMMIT" && mondo_land "$p" &&
       mv -f "$d/.bko-holt.tmp.$$" "$d/bko-holt" && mv -f "$d/.COMMIT.tmp.$$" "$d/COMMIT" &&
       { [[ $p != linux-arm64 ]] || { (cd "$d" && sha256sum ./COMMIT ./bko-holt ./bko-mondo ./holt-mondo) >"$d/.SHA256SUMS.tmp.$$" &&
         mv -f "$d/.SHA256SUMS.tmp.$$" "$d/SHA256SUMS"; }; }; then
        w=bko-holt; ! has_mondo "$p" || w="bko-holt and bko-mondo"
        echo "$p: $w of $(cut -c1-12 <<<"$CODE"), commit ${COMMIT:0:7}"
    else
        rm -f "$d/.bko-holt.tmp.$$" "$d/.bko-mondo.tmp.$$" "$d/.holt-mondo.tmp.$$" "$d/.COMMIT.tmp.$$" "$d/.SHA256SUMS.tmp.$$"
        echo "img-refresh-holt: $p: not refreshed" >&2; ex=1
    fi
done
t=$W/holt-bin/.SHA256SUMS.tmp.$$
if (cd "$W/holt-bin" && for q in $(printf '%s\n' $KNOWN | LC_ALL=C sort); do
        for n in bko-holt bko-mondo; do   # (img-xcopy.sh's land() writes the same lines)
            [[ ! -f $q/$n ]] || sha256sum "$q/$n" || exit 1
        done
    done) >"$t" && (cd "$W/holt-bin" && sha256sum -c --quiet --strict "${t##*/}") && mv -f "$t" "$W/holt-bin/SHA256SUMS"; then
    echo "SHA256SUMS: $(grep -c '/bko-holt$' "$W/holt-bin/SHA256SUMS") platforms"
else
    rm -f "$t"; echo "img-refresh-holt: $W/holt-bin/SHA256SUMS not written" >&2; ex=1
fi
exit "$ex"
