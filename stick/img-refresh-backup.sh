#!/usr/bin/env bash
# img-refresh-backup.sh COMMIT [PLATFORM...]: bko-backup's bundle, the
# backup-bin set (docs/design/bko-backup.md, decision 4 and BB13): per
# architecture bko-backup with the bko-holt and rustic-bko of the same round,
#   BACKUP_BIN/linux-amd64/{bko-backup,bko-holt,rustic-bko}
#   BACKUP_BIN/linux-arm64/{the same}
#   BACKUP_BIN/SHA256SUMS      "SHA256  linux-ARCH/NAME", those three each
#   BACKUP_BIN/linux-arm64/SHA256SUMS   the same three sums, names plain: an
#                              arm64 host is promoted that folder alone
# (BACKUP_BIN: default BKO_WORK/backup-bin).  Never inside holt-bin: a set of
# its own, which stick/backup-tarball.sh makes the release tarballs from and
# testvm/promote-bins.sh carries.  No image build reads it.
#
# PLATFORM is linux or linux-arm64, as the other sets name them (default
# both).  For each:
#   bko-backup   build-holt.sh's HOLT_CRATE=backup build of COMMIT,
#                BACKUP_BUILD/PLATFORM/bko-backup (default
#                /bkoscratch/backup-build/bin), with bko-backup.build
#                beside it (linux-arm64 is built on an arm64 host, then the
#                two are copied there).  Its .build must name the flag
#                against Rust issue 164297 (docs/rust-fault-164297.md):
#                BKO_ALLOW_NO_UNROLL_FIX=1 takes one without it, with a
#                WARNING (the user's call alone)
#   bko-holt     HOLT_BIN/PLATFORM/bko-holt (default BKO_WORK/holt-bin), with
#                its COMMIT, which is HOLT_COMMIT here
#   rustic-bko   BKO_BIN/PLATFORM/rustic-bko (default BKO_WORK/bko-bin), with
#                its rustic-commit
# so refresh holt-bin and bko-bin first.  Beside the three go COMMIT (40 hex,
# bko-backup's), HOLT_COMMIT, rustic-commit and VERSION (bko-backup's).
#
# Every source is checked before anything is written: there; bko-holt and
# rustic-bko named by their set's SHA256SUMS (or its PLATFORM's own) and
# matching it; bko-backup the one bko-backup.build says build-holt.sh built,
# from COMMIT itself (no .build, another sum or another commit refuses: a
# binary left from an older build doesn't go out as COMMIT's); each an ELF of PLATFORM's machine; and new enough for bko-backup: a
# bko-holt with the api feature repo_file (BB12), a rustic-bko with check
# --read-data-packs-from (0.12.0+backotter.10, BB2c) and backup --add-file.
# A program of this host's architecture is asked (bko-holt --version --json,
# rustic-bko check --help); another's is searched for the name.  Asked for
# both platforms, their bko-holt's COMMIT and rustic-bko's revision must be
# the same.  bko-holt's
# COMMIT against bko-backup's needs the repository, so the image round's
# planner checks that (img_round.py's backup_check).
#
# An architecture that isn't refreshed keeps its lines, which are checked
# first: one that has none, or whose files changed under them, refuses
# (nothing is sealed anew by what happens to be there; name both platforms).
# It then may be of another round than the refreshed one, which is said here
# and refused by promote-bins.sh, backup-tarball.sh and the round's plan
# (backup-set.sh's backup_set_check).
#
# SHA256SUMS goes before the first change and comes back last, only when
# every platform asked for was refreshed; each
# linux-ARCH/ is written whole beside the old one and renamed in, and
# BACKUP_BIN is flocked meanwhile: a refresh cut short or failed leaves a set
# with no SHA256SUMS, which those three refuse.
# holt-bin's flock is held too, shared, so no img-refresh-holt.sh crosses.
# The real set (BKO_WORK/backup-bin, under any of its names) is refused while
# an image round holds this host (images/.round.lock, img-speed.md C10: its
# plan checked the set), whose lock is then held, shared, to the end; a
# staging set (another BACKUP_BIN) takes no round lock.  Refused too when
# T2_HOST_ROOT isn't the default and BACKUP_BIN is the real set, and when
# BACKUP_BIN is holt-bin, bko-bin or BACKUP_BUILD, or inside one of them.
# Exit 0, 1 when a copy failed, 2 on bad usage or a refusal.
set -uo pipefail
die() { echo "img-refresh-backup: $*" >&2; exit 2; }
# shellcheck source=backup-set.sh
. "$(dirname "$0")/backup-set.sh" || die "no backup-set.sh beside this script"
ALL="linux linux-arm64"
[[ $# -ge 1 ]] || die "usage: img-refresh-backup.sh COMMIT [PLATFORM...]"
COMMIT=$1; shift
[[ $COMMIT =~ ^[0-9a-f]{40}$ ]] || die "COMMIT: 40 hex, not '$COMMIT'"
W=${BKO_WORK:-/home/m/backotter-work}
I=${BKO_IMG_DIR:-$W/images}
SRC=${BACKUP_BUILD:-/bkoscratch/backup-build/bin}
HB=${HOLT_BIN:-$W/holt-bin}
BB=${BKO_BIN:-$W/bko-bin}
DST=${BACKUP_BIN:-$W/backup-bin}
FILES="bko-backup bko-holt rustic-bko"
same_dir() { local a b; a=$(stat -Lc %d:%i -- "$1" 2>/dev/null) && b=$(stat -Lc %d:%i -- "$2" 2>/dev/null) && [[ $a == "$b" ]]; }
# is_dir A B: A and B are the same directory, by device and inode when A is there, else by path.
is_dir() { if [[ -d $1 ]]; then same_dir "$1" "$2"; else [[ $(realpath -m -- "$1") == "$(realpath -m -- "$2")" ]]; fi; }
# in_dir A B: A is B or inside it, by any path to it.
in_dir() { local p; p=$(realpath -m -- "$1"); while :; do is_dir "$p" "$2" && return 0; [[ $p != / ]] || return 1; p=$(dirname -- "$p"); done; }
real=no
{ is_dir "$DST" "$W/backup-bin" || is_dir "$DST" /home/m/backotter-work/backup-bin; } && real=yes
if [[ ${T2_HOST_ROOT:-/bkoscratch/test2} != /bkoscratch/test2 ]] && is_dir "$DST" /home/m/backotter-work/backup-bin; then
    die "T2_HOST_ROOT=$T2_HOST_ROOT is a test's, and $DST is the real set: set BKO_WORK or BACKUP_BIN to a world's"
fi
for d in "$HB" "$BB" "$SRC"; do
    [[ -d $d ]] || die "no $d"
    ! in_dir "$DST" "$d" || die "BACKUP_BIN=$DST is in $d: backup-bin is a set of its own"
done
[[ $# -gt 0 ]] || set -- $ALL
for p; do [[ " $ALL " == *" $p "* ]] || die "PLATFORM: one of $ALL, not '$p'"; done
if [[ $real == yes && -d $I ]]; then   # (C10: a round's lock, shared and held to the end of this script)
    exec {rl}>>"$I/.round.lock" || die "can't open $I/.round.lock"
    flock -n -s "$rl" || die "image round $(head -n 1 "$I/.round.lock" 2>/dev/null | cut -c1-120) holds this host ($I/.round.lock): wait for it to end, or stop it"
fi
exec {hl}<"$HB" || die "can't open $HB"
flock -s -w 300 "$hl" || die "a refresh holds $HB"

dir_of() { if [[ $1 == linux ]]; then echo linux-amd64; else echo "$1"; fi; }
# line DIR PLATFORM NAME: NAME's sum in DIR/SHA256SUMS, else in DIR/PLATFORM/SHA256SUMS.
line() {
    local s
    s=$(awk -v f="$2/$3" '{ n = $2; sub(/^\*/, "", n); sub(/^\.\//, "", n) } n == f { print $1; exit }' "$1/SHA256SUMS" 2>/dev/null)
    [[ -n $s ]] || s=$(awk -v f="$3" '{ n = $2; sub(/^\*/, "", n); sub(/^\.\//, "", n) } n == f { print $1; exit }' "$1/$2/SHA256SUMS" 2>/dev/null)
    echo "$s"
}
sum() { sha256sum -- "$1" | cut -d' ' -f1; }
# asked FILE PLATFORM WORD ARGS...: FILE offers WORD: in what FILE ARGS prints
# when this host can run it, else anywhere in it.
asked() {
    local f=$1 p=$2 w=$3 m out; shift 3
    m=x86_64; [[ $p == linux ]] || m=aarch64
    if [[ $(uname -m) == "$m" ]]; then
        out=$(timeout 60 "$f" "$@" 2>/dev/null </dev/null) || return 1
        grep -qF -e "$w" <<<"$out"
    else
        LC_ALL=C grep -aqF -e "$w" -- "$f"
    fi
}
# flagged FILE RUST: FILE's build record names the flag against Rust issue 164297, or this refuses.
flagged() {
    [[ $2 != *-unroll-runtime=false* ]] || return 0
    [[ ${BKO_ALLOW_NO_UNROLL_FIX:-} == 1 ]] ||
        die "$1's record names no -unroll-runtime=false (its Rust: '${2:0:80}'): Rust issue 164297 can make it wrong" \
            "(docs/rust-fault-164297.md): build it again (BKO_ALLOW_NO_UNROLL_FIX=1 takes it as it is: the user's call)"
    echo "img-refresh-backup: WARNING: $1 is without the flag against Rust issue 164297: taken anyway (BKO_ALLOW_NO_UNROLL_FIX=1)" >&2
}
declare -A want hcommit version
for p; do
    b=$SRC/$p/bko-backup
    [[ -f $b ]] || die "no $b (build-holt.sh $p with HOLT_CRATE=backup)"
    [[ -f $b.build ]] || die "no $b.build (build-holt.sh HOLT_CRATE=backup writes it beside the binary: bring both)"
    v=$(awk '$1 == "version" { print $2 }' "$b.build") c=$(awk '$1 == "commit" { print $2 }' "$b.build")
    want[$p/bko-backup]=$(awk '$1 == "sha256" { print $2 }' "$b.build")
    [[ $v =~ ^[0-9]+\.[0-9]+\.[0-9]+([+-][0-9A-Za-z.+-]+)?$ ]] || die "$b.build's version is '$v'"
    version[$p]=$v
    [[ $c == "$COMMIT" ]] || die "$b was built from commit ${c:-none}, not ${COMMIT:0:12} ($b.build): build it from a git archive of that commit (build-holt.sh)"
    [[ ${want[$p/bko-backup]} =~ ^[0-9a-f]{64}$ ]] || die "$b.build has no sha256"
    flagged "$b" "$(grep -m 1 '^rust ' "$b.build")"
    h=$HB/$p/bko-holt; r=$BB/$p/rustic-bko
    [[ -f $h ]] || die "no $h (refresh holt-bin first: stick/img-refresh-holt.sh)"
    [[ -f $r ]] || die "no $r (bko-bin has no $p)"
    [[ -f $BB/$p/rustic-commit ]] || die "no $BB/$p/rustic-commit"
    hcommit[$p]=$(head -n 1 "$HB/$p/COMMIT" 2>/dev/null)
    [[ ${hcommit[$p]} =~ ^[0-9a-f]{40}$ ]] || die "$HB/$p has no COMMIT (a refresh cut short: rerun stick/img-refresh-holt.sh)"
    want[$p/bko-holt]=$(line "$HB" "$p" bko-holt)
    want[$p/rustic-bko]=$(line "$BB" "$p" rustic-bko)
    [[ -n ${want[$p/bko-holt]} ]] || die "$h has no line in $HB/SHA256SUMS (rerun stick/img-refresh-holt.sh)"
    [[ -n ${want[$p/rustic-bko]} ]] || die "$r has no line in $BB/SHA256SUMS"
    for f in "$b" "$h" "$r"; do
        n=${f##*/} got=$(sum "$f")
        w="its SHA256SUMS"; [[ $n != bko-backup ]] || w="$n.build"
        [[ $got == "${want[$p/$n]}" ]] || die "$f is ${got:0:12}, $w says ${want[$p/$n]:0:12}"
        m=3e00; [[ $p == linux ]] || m=b700
        e=$(od -An -tx1 -N20 -- "$f" | tr -d ' \n')
        [[ $e == 7f454c4602* && ${e:36:4} == "$m" ]] || die "$f isn't a 64-bit ELF of $p's machine"
    done
    asked "$h" "$p" repo_file --version --json ||
        die "$h (commit ${hcommit[$p]:0:7}) lists no repo_file in its features, which bko-backup needs for a REST login: refresh holt-bin to a bko-holt at or after ea96aaaa (stick/img-refresh-holt.sh)"
    asked "$r" "$p" --read-data-packs-from check --help ||
        die "$r has no check --read-data-packs-from, which bko-backup runs after a prune: bko-bin needs rustic-bko 0.12.0+backotter.10 or later"
    asked "$r" "$p" --add-file backup --help || die "$r has no backup --add-file"
done
if [[ -n ${hcommit[linux]:-} && -n ${hcommit[linux-arm64]:-} ]]; then   # (one set, one round)
    [[ ${hcommit[linux]} == "${hcommit[linux-arm64]}" ]] ||
        die "$HB's bko-holt is of commit ${hcommit[linux]:0:12} for linux and ${hcommit[linux-arm64]:0:12} for linux-arm64: refresh both from one commit (stick/img-refresh-holt.sh)"
    v=$(backup_set_rustic "$BB/linux/rustic-commit") c=$(backup_set_rustic "$BB/linux-arm64/rustic-commit")
    [[ -n $v && $v == "$c" ]] || die "$BB's rustic-bko is of ${v:-no commit} for linux and ${c:-no commit} for linux-arm64: bko-bin is two rounds'"
fi

# The set's SHA256SUMS: held from here to the end (a second refresh waits), gone until rewritten.
mkdir -p "$DST" && exec {sl}<"$DST" || die "can't open $DST"
flock -w 300 "$sl" || die "another refresh holds $DST"
declare -A kept   # (the lines of an architecture that isn't refreshed, checked)
for q in $ALL; do
    a=$(dir_of "$q")
    [[ " $* " != *" $q "* && -d $DST/$a ]] || continue
    kept[$a]=$(backup_set_lines "$DST" "$a") && (cd "$DST" && sha256sum -c --quiet --strict - <<<"${kept[$a]}") >&2 ||
        die "$DST/$a, which this run leaves as it is, doesn't check against $DST/SHA256SUMS: refresh both architectures (no PLATFORM)"
done
rm -f "$DST/SHA256SUMS" || die "can't remove $DST/SHA256SUMS"
rm -rf "$DST"/.linux-*.new.* "$DST"/.linux-*.old.* "$DST"/.SHA256SUMS.tmp.*   # (a refresh cut short's)
ex=0
for p; do
    a=$(dir_of "$p") n=$DST/.$(dir_of "$p").new.$$ o=$DST/.$(dir_of "$p").old.$$
    if mkdir "$n" && chmod 755 "$n" &&
       cp -- "$SRC/$p/bko-backup" "$HB/$p/bko-holt" "$BB/$p/rustic-bko" "$n/" && (cd "$n" && chmod 755 $FILES) &&
       cp -- "$BB/$p/rustic-commit" "$n/rustic-commit" && echo "${version[$p]}" >"$n/VERSION" &&
       echo "$COMMIT" >"$n/COMMIT" && echo "${hcommit[$p]}" >"$n/HOLT_COMMIT" &&
       (cd "$n" && chmod 644 rustic-commit VERSION COMMIT HOLT_COMMIT) &&
       (cd "$n" && for f in $FILES; do echo "${want[$p/$f]}  $f"; done | sha256sum -c --quiet --strict -) &&
       { [[ $p != linux-arm64 ]] || { for f in $FILES; do echo "${want[$p/$f]}  $f"; done >"$n/SHA256SUMS" && chmod 644 "$n/SHA256SUMS"; }; } &&
       { [[ ! -e $DST/$a ]] || mv -T -- "$DST/$a" "$o"; } && mv -T -- "$n" "$DST/$a"; then
        rm -rf "$o"
        echo "$a: bko-backup $(cat "$DST/$a/VERSION") ${want[$p/bko-backup]:0:12} (commit ${COMMIT:0:7}), bko-holt ${want[$p/bko-holt]:0:12} (commit ${hcommit[$p]:0:7}), rustic-bko ${want[$p/rustic-bko]:0:12}"
    else
        [[ -e $DST/$a || ! -e $o ]] || mv -T -- "$o" "$DST/$a"
        rm -rf "$n"
        echo "img-refresh-backup: $a: not refreshed" >&2; ex=1
    fi
done
if [[ $ex != 0 ]]; then
    echo "img-refresh-backup: $DST has no SHA256SUMS now, so nothing takes it: rerun for both architectures" >&2
    exit "$ex"
fi
t=$DST/.SHA256SUMS.tmp.$$
if for q in $ALL; do
        a=$(dir_of "$q")
        if [[ " $* " == *" $q "* ]]; then for f in $FILES; do echo "${want[$q/$f]}  $a/$f"; done
        elif [[ -n ${kept[$a]:-} ]]; then echo "${kept[$a]}"; fi
    done >"$t" && [[ -s $t ]] && (cd "$DST" && sha256sum -c --quiet --strict "${t##*/}") && mv -f "$t" "$DST/SHA256SUMS"; then
    n=$(wc -l <"$DST/SHA256SUMS" | tr -d ' ')
    echo "SHA256SUMS: $n files$([[ $real == yes ]] || echo " (a staging set, $DST)")"
    backup_set_check "$DST" "$HB" "$BB" || echo "img-refresh-backup: note: $DST isn't one round's bundle yet (above): it isn't promoted or shipped until the other architecture is refreshed too" >&2
else
    rm -f "$t"; echo "img-refresh-backup: $DST/SHA256SUMS not written" >&2; ex=1
fi
exit "$ex"
