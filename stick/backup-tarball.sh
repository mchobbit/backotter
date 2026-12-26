#!/usr/bin/env bash
# backup-tarball.sh [--set DIR --out DIR] [--out DIR] [--replace] [ARCH...]:
# bko-backup's release tarballs (docs/design/bko-backup.md, open question 2),
# one per architecture of a backup-bin set:
#   OUT/backotter-backup-VERSION-linux-ARCH.tar
# holding one folder of the tarball's name with
#   SHA256SUMS                                 a line for each file below
#   linux-ARCH/{bko-backup,bko-holt,rustic-bko}
#   linux-ARCH/{COMMIT,HOLT_COMMIT,rustic-commit,VERSION}   what they were built
#                                              from (setup passes these over;
#                                              rustic-commit's two revisions
#                                              alone, not where they were built)
# and OUT/SHA256SUMS, a line for each such tarball there.  On the machine:
#   tar -xf backotter-backup-VERSION-linux-ARCH.tar
#   sudo ./backotter-backup-VERSION-linux-ARCH/linux-ARCH/bko-backup setup
# (setup finds SHA256SUMS one folder up and checks the three by it).
#
# The set is BKO_WORK/backup-bin, which stick/img-refresh-backup.sh writes.
# It is released only when it is one round's sealed bundle, by the check
# promote-bins.sh makes (backup-set.sh's backup_set_check, against this
# host's holt-bin and bko-bin as they are now), its programs match its
# SHA256SUMS, bko-holt has the api feature repo_file and rustic-bko has check
# --read-data-packs-from.  What needs the repository (bko-holt's commit
# against bko-backup's and the floors) is the image round's plan's to say:
# run stick/img-round.sh plan first, and this only when it isn't refused.
#
# --set DIR: another set, a staging one.  It must be sealed and of one round
# too, but isn't compared with holt-bin and bko-bin, so its tarballs are no
# release: named backotter-backup-VERSION-staging-linux-ARCH.tar, and put
# where --out says, which it then needs.  --out: default
# BKO_WORK/backup-release.  ARCH: amd64 or arm64 (default: each the set has;
# name amd64 alone while arm64's bundle has no test proof).  VERSION is the
# set's linux-ARCH/VERSION.
#
# The same set gives the same bytes on every host: sorted names, root:root,
# modes 755 and 644, one time (SOURCE_DATE_EPOCH, default 2026-01-01).  Each
# tarball is read back and checked by its own SHA256SUMS before it is renamed
# in.  An OUT/NAME there with other bytes is refused unless --replace: a
# published name keeps its bytes (a new build gets a new version).
#
# OUT/SHA256SUMS changes only by the lines of the tarballs made in this run.
# Before anything is made, every tarball already in OUT must match its line
# there, and every line its file: one that was changed, lost its line or is
# gone refuses the run (exit 2), and nothing is given a new sum.  Excepted
# are the names this run makes: with --replace, whatever is there; without,
# one that has no line yet but the very bytes this run makes (a run cut
# short between the two).
#
# It runs none of the programs and takes no farm lock but the set's flock
# (shared) and OUT's own.  Needs GNU tar.  Exit 0; 1 when a tarball failed; 2
# on bad usage or a refusal.
set -uo pipefail
die() { echo "backup-tarball: $*" >&2; exit 2; }
# shellcheck source=backup-set.sh
. "$(dirname "$0")/backup-set.sh" || die "no backup-set.sh beside this script"
W=${BKO_WORK:-/home/m/backotter-work}
SET=$W/backup-bin OUT="" replace=no
while [[ $# -gt 0 ]]; do
    case $1 in
        --set|--out) [[ -n ${2:-} ]] || die "$1 DIR"; if [[ $1 == --set ]]; then SET=$2; else OUT=$2; fi; shift 2 ;;
        --replace) replace=yes; shift ;;
        -*) die "usage: backup-tarball.sh [--set DIR --out DIR] [--out DIR] [--replace] [ARCH...]" ;;
        *) break ;;
    esac
done
for a; do [[ $a == amd64 || $a == arm64 ]] || die "ARCH: amd64 or arm64, not '$a'"; done
FILES="bko-backup bko-holt rustic-bko"
FROM="COMMIT HOLT_COMMIT rustic-commit VERSION"
[[ -d $SET ]] || die "no $SET (stick/img-refresh-backup.sh writes it)"
stage="-staging" against=()
if [[ $(realpath -- "$SET") == "$(realpath -m -- "$W/backup-bin")" ]]; then stage="" against=("$W/holt-bin" "$W/bko-bin"); fi
[[ -n $OUT || -z $stage ]] || die "--set $SET is a staging set: say --out DIR (its tarballs are no release)"
OUT=${OUT:-$W/backup-release}
[[ -z $stage || $(realpath -m -- "$OUT") != "$(realpath -m -- "$W/backup-release")" ]] ||
    die "--out $OUT is the releases' folder, and --set $SET a staging set"
exec {sl}<"$SET" && flock -s -w 300 "$sl" || die "a refresh holds $SET"
[[ -f $SET/SHA256SUMS ]] || die "$SET has no SHA256SUMS (a refresh cut short: rerun stick/img-refresh-backup.sh)"
(cd "$SET" && sha256sum -c --quiet --strict SHA256SUMS) || die "$SET/SHA256SUMS doesn't check"
backup_set_check "$SET" ${against[@]+"${against[@]}"} || die "$SET isn't one round's sealed bundle (above)"
if [[ $# -eq 0 ]]; then
    for a in amd64 arm64; do [[ ! -d $SET/linux-$a ]] || set -- "$@" "$a"; done
fi
for a; do
    [[ -d $SET/linux-$a ]] || die "$SET has no linux-$a"
    LC_ALL=C grep -aqF repo_file -- "$SET/linux-$a/bko-holt" || die "$SET/linux-$a/bko-holt has no repo_file, which bko-backup needs"
    LC_ALL=C grep -aqF -e --read-data-packs-from -- "$SET/linux-$a/rustic-bko" || die "$SET/linux-$a/rustic-bko has no check --read-data-packs-from, which bko-backup needs"
done
when=${SOURCE_DATE_EPOCH:-1767225600}
[[ $when =~ ^[0-9]+$ ]] || die "SOURCE_DATE_EPOCH: seconds, not '$when'"
name() { echo "backotter-backup-$(head -n 1 "$SET/linux-$1/VERSION")$stage-linux-$1"; }
umask 022
mkdir -p "$OUT" && exec {ol}<"$OUT" && flock -w 300 "$ol" || die "can't open $OUT, or another run holds it"

# What is in OUT already, by its own SHA256SUMS (the header).
mine=" "; for a; do mine+="$(name "$a").tar "; done
old=""; [[ ! -f $OUT/SHA256SUMS ]] || old=$(cat "$OUT/SHA256SUMS") || die "can't read $OUT/SHA256SUMS"
listed() { awk -v f="$1" '$2 == f { print $1 }' <<<"$old"; }
while read -r s f; do
    [[ -n $s && ! ( $replace == yes && $mine == *" $f "* ) ]] || continue
    [[ -f $OUT/$f ]] || die "$OUT/$f is in its SHA256SUMS and not there: put it back, or take its line out"
    [[ $(sha256sum "$OUT/$f" | cut -d' ' -f1) == "$s" ]] || die "$OUT/$f isn't what $OUT/SHA256SUMS says it was: damaged or replaced; nothing made"
done <<<"$old"
for f in "$OUT"/backotter-backup-*.tar; do
    [[ -f $f && $mine != *" ${f##*/} "* && -z $(listed "${f##*/}") ]] || continue
    die "$f has no line in $OUT/SHA256SUMS: this script made it and was cut short, or didn't make it; nothing made"
done

t=$(mktemp -d "$OUT/.tar.XXXXXX") || die "can't write $OUT"
trap 'rm -rf "$t"' EXIT
ex=0 made=""
for a; do
    n=$(name "$a")
    rm -rf "${t:?}"/*
    if mkdir -p "$t/in/$n/linux-$a" "$t/back" &&
       (cd "$SET/linux-$a" && cp -- $FILES COMMIT HOLT_COMMIT VERSION "$t/in/$n/linux-$a/") &&
       backup_set_rustic "$SET/linux-$a/rustic-commit" | sed 's/ /\nrustic_core /' >"$t/in/$n/linux-$a/rustic-commit" &&
       backup_set_lines "$SET" "linux-$a" >"$t/in/$n/SHA256SUMS" &&
       (cd "$t/in/$n" && for f in $FROM; do sha256sum "linux-$a/$f" || exit 1; done) >"$t/from" && cat "$t/from" >>"$t/in/$n/SHA256SUMS" &&
       (cd "$t/in/$n" && chmod 755 . "linux-$a" && cd "linux-$a" && chmod 755 $FILES && chmod 644 $FROM ../SHA256SUMS) &&
       tar -C "$t/in" --format=ustar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$when" -cf "$t/$n.tar" "$n" &&
       tar -C "$t/back" -xf "$t/$n.tar" && (cd "$t/back/$n" && sha256sum -c --quiet --strict SHA256SUMS); then
        if [[ -e $OUT/$n.tar && $replace == no ]] && ! cmp -s "$t/$n.tar" "$OUT/$n.tar"; then
            echo "backup-tarball: $OUT/$n.tar is there with other bytes: left as it is (a new build needs a new version; --replace overwrites it)" >&2
            ex=2; continue
        fi
        s=$(sha256sum "$t/$n.tar" | cut -d' ' -f1)
        chmod 644 "$t/$n.tar" && mv -f "$t/$n.tar" "$OUT/$n.tar" && made+="$s  $n.tar"$'\n' && echo "$OUT/$n.tar: $s" && continue
    fi
    echo "backup-tarball: $n.tar not made" >&2; [[ $ex != 0 ]] || ex=1
done
[[ -n $made ]] || exit "$ex"
# The old lines but for those made again, and the new ones.
if { [[ -z $old ]] || awk 'NR == FNR { new[$2] = 1; next } NF && !($2 in new)' <(printf '%s' "$made") - <<<"$old"; printf '%s' "$made"; } |
        LC_ALL=C sort -k 2 >"$t/sums" && chmod 644 "$t/sums" && mv -f "$t/sums" "$OUT/SHA256SUMS"; then :
else
    echo "backup-tarball: $OUT/SHA256SUMS not written" >&2; ex=1
fi
exit "$ex"
