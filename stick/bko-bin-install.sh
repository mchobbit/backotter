#!/usr/bin/env bash
# bko-bin-install.sh ROUND: this host's bko-bin, the archivers the images,
# comparisons and tests take, from a build round's BKO_WORK/roundROUND/bin
# (stick/build-round.sh), the set before kept as bko-bin.prev-YYYYMMDD.
# Then testvm/promote-bins.sh --from this host carries it to the others.
# It asks nothing of what the round passed: run it only once SticTest2 of the
# round has (docs/design/bko-backup.md, BB13 part 2).
#
# In order, and nothing in bko-bin is touched before all of it held:
#   - the round's SHA256SUMS (and linux-arm64's own) check, and name every
#     PLATFORM/restic-bko and rustic-bko there;
#   - no PLATFORM/rustic-bko.digest there says "profile fast" (build-round.sh's
#     BKO_PROFILE and BKO_GUEST_PROFILE): what is in bko-bin ships in the
#     images.  BKO_ALLOW_FAST_PROFILE=1 takes such a round anyway, with a
#     WARNING; setting it is the user's call alone;
#   - every PLATFORM/rustic-commit there names the flag against Rust issue
#     164297 (docs/rust-fault-164297.md).  Rounds from before the flag (rel22
#     and older) don't; BKO_ALLOW_NO_UNROLL_FIX=1 takes one anyway, to go
#     back to it, with a WARNING; the user's call alone too;
#   - no bko-bin.prev-YYYYMMDD of today is there (a second set in one day
#     would be put inside it, or over it: move it away first);
#   - images/.round.lock is free (an image round's plan checked the set) and
#     every images/.lock-PLATFORM the two sets have (img-one.sh's: no image
#     build reads a half-changed set).  All are held to the end.
# The round's files (but build-*, its own records) and a BUILD-INFO are
# staged beside bko-bin and checked, bko-bin is copied to the prev folder,
# and the stage goes in by rsync --delay-updates, as promote-bins.sh puts it
# on the others: every changed file is renamed in at the end, bko-bin is
# never missing, a program that runs keeps its file, and one cut short leaves
# files its SHA256SUMS doesn't match, which every reader of the set refuses.
# Files the round hasn't go.  The set is checked again at the end.
#
# Exit 0; 1 when the copy failed (the prev folder has the old set whole); 2
# on bad usage or a refusal.  Needs rsync, flock, sha256sum.
set -uo pipefail
die() { echo "bko-bin-install: $*" >&2; exit 2; }
[[ $# -eq 1 && $1 =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || die "usage: bko-bin-install.sh ROUND"
W=${BKO_WORK:-/home/m/backotter-work}
I=${BKO_IMG_DIR:-$W/images}
SRC=$W/round$1/bin DST=$W/bko-bin PREV=$W/bko-bin.prev-$(date +%Y%m%d)
PLATFORMS="linux linux-arm64 freebsd netbsd openbsd dragonfly illumos haiku"
# checked DIR: every SHA256SUMS in it checks, and each PLATFORM's archivers are named by one.
checked() {
    local f p n
    [[ -f $1/SHA256SUMS ]] || { echo "no $1/SHA256SUMS" >&2; return 1; }
    while IFS= read -r f; do
        (cd "$(dirname "$f")" && sha256sum -c --quiet --strict SHA256SUMS) || { echo "$f doesn't check" >&2; return 1; }
    done < <(find "$1/" -type f -name SHA256SUMS)
    for p in "$1"/*/; do
        p=$(basename "$p")
        [[ $p != build-* ]] || continue
        for n in restic-bko rustic-bko; do
            [[ -f $1/$p/$n ]] || continue
            cat "$1/SHA256SUMS" <(sed "s|  \(\./\)\{0,1\}|  $p/|" "$1/$p/SHA256SUMS" 2>/dev/null) |
                awk -v f="$p/$n" '{ n = $2; sub(/^\*?(\.\/)?/, "", n) } n == f { ok = 1 } END { exit !ok }' ||
                { echo "no SHA256SUMS in $1 names $p/$n" >&2; return 1; }
        done
    done
}
[[ -d $SRC ]] || die "no $SRC (stick/build-round.sh builds it)"
[[ -f $SRC/linux/rustic-bko && -f $SRC/linux/restic-bko ]] || die "$SRC has no linux/restic-bko or linux/rustic-bko"
[[ ! -L $DST ]] || die "$DST is a link"
checked "$SRC" || die "$SRC isn't a whole round (above)"
fast=$(cd "$SRC" && grep -lE '^profile fast( |$)' -- */rustic-bko.digest 2>/dev/null | sed 's|/.*||' | tr '\n' ' ')
if [[ -n $fast && ${BKO_ALLOW_FAST_PROFILE:-} != 1 ]]; then
    die "$SRC has a rustic-bko of the fast profile for ${fast% }: build the round again with stick/build-round.sh," \
        "without BKO_PROFILE=fast and BKO_GUEST_PROFILE=fast, and test it (BKO_ALLOW_FAST_PROFILE=1 takes it as it is: the user's call)"
fi
[[ -z $fast ]] || echo "bko-bin-install: WARNING: a rustic-bko of the fast profile for ${fast% }: taken anyway (BKO_ALLOW_FAST_PROFILE=1)" >&2
nofix=$(cd "$SRC" && for f in */rustic-bko; do
    grep -qs -e '-unroll-runtime=false' "${f%-bko}-commit" || printf '%s ' "${f%/*}"; done)
if [[ -n $nofix && ${BKO_ALLOW_NO_UNROLL_FIX:-} != 1 ]]; then
    die "$SRC has a rustic-bko whose rustic-commit names no -unroll-runtime=false for ${nofix% }: Rust issue 164297 can make" \
        "it wrong (docs/rust-fault-164297.md): build the round again (BKO_ALLOW_NO_UNROLL_FIX=1 takes it as it is: the user's call)"
fi
[[ -z $nofix ]] || echo "bko-bin-install: WARNING: a rustic-bko without the flag against Rust issue 164297 for ${nofix% }: taken anyway (BKO_ALLOW_NO_UNROLL_FIX=1)" >&2
[[ ! -e $PREV && ! -L $PREV ]] || die "$PREV is there: move it away first (it is the set from before today's last install or promotion)"
if [[ -d $I ]]; then
    exec {rl}>>"$I/.round.lock" || die "can't open $I/.round.lock"
    flock -n -s "$rl" || die "image round $(head -n 1 "$I/.round.lock" 2>/dev/null | cut -c1-120) holds this host ($I/.round.lock): wait for it to end, or stop it"
    for p in $PLATFORMS; do
        [[ -d $SRC/$p || -d $DST/$p ]] || continue
        exec {lk}>>"$I/.lock-$p" || die "can't open $I/.lock-$p"
        flock -n "$lk" || die "a build of $p is under way ($I/.lock-$p is held)"
    done
fi
N=$W/.bko-bin.new.$$
trap 'rm -rf "$N"' EXIT
v=$(head -n 1 "$SRC/linux/rustic-commit" 2>/dev/null | cut -c1-12)
mkdir "$N" && rsync -rlpt --exclude '/build-*' --exclude /BUILD-INFO "$SRC/" "$N/" &&
    echo "bko-bin set from round $1, assembled $(date +%F) on $(uname -n | cut -d. -f1) by stick/bko-bin-install.sh (rustic-bko ${v:-of no commit})$([[ ! -d $DST ]] || echo "; the set before is ${PREV##*/} there")" >"$N/BUILD-INFO" &&
    checked "$N" || { echo "bko-bin-install: the round's copy in $N isn't whole: bko-bin left as it was" >&2; exit 1; }
if [[ -d $DST ]]; then
    cp -a --reflink=auto -T -- "$DST" "$PREV.part.$$" && mv -T -- "$PREV.part.$$" "$PREV" ||
        { rm -rf "$PREV.part.$$"; echo "bko-bin-install: $DST not copied to $PREV: bko-bin left as it was" >&2; exit 1; }
fi
mkdir -p "$DST" && rsync -rlpt --checksum --delay-updates --delete-after "$N/" "$DST/" && checked "$DST" ||
    { echo "bko-bin-install: $DST isn't the round's after the copy: the old set is whole in $PREV" >&2; exit 1; }
echo "bko-bin: round $1 ($(wc -l <"$DST/SHA256SUMS" | tr -d ' ') files in SHA256SUMS)$([[ ! -d $PREV ]] || echo ", the set before in $PREV")"
