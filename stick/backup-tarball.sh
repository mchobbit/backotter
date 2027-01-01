#!/usr/bin/env bash
# backup-tarball.sh [--kinds LIST] [--set DIR --out DIR] [--out DIR] [--replace] [ARCH...]:
# bko-backup's release tarballs (docs/design/bko-backup.md, open question 2),
# one per architecture of a backup-bin set:
#   OUT/backotter-backup-VERSION-linux-ARCH.tar
# holding one folder of the tarball's name with
#   SHA256SUMS                                 a line for each file below
#   LICENCES.txt                               the licences of all that is in it,
#                                              as in the packages (backup-package.sh)
#   linux-ARCH/{bko-backup,bko-holt,rustic-bko}
#   linux-ARCH/backotter-get                   the script that upgrades and removes
#                                              BackOtter: backotter-get.sh, beside
#                                              this one (docs/design/distribution.md,
#                                              "Built (DI4)")
#   linux-ARCH/{COMMIT,HOLT_COMMIT,rustic-commit,VERSION}   what they were built
#                                              from (setup passes these over;
#                                              rustic-commit's two revisions
#                                              alone, not where they were built)
# and OUT/SHA256SUMS, a line for each such tarball there.  On the machine:
#   tar -xf backotter-backup-VERSION-linux-ARCH.tar
#   sudo ./backotter-backup-VERSION-linux-ARCH/linux-ARCH/bko-backup setup
# (setup finds SHA256SUMS one folder up and checks the three by it).
#
# --kinds LIST: what to make, of tar, deb and rpm, joined by commas; default
# tar.  The .deb and the .rpm (backup-package.sh; docs/design/distribution.md,
# "Built (DI2)") hold the same three programs and backotter-get:
#   OUT/backotter_VERSION_ARCH.deb   OUT/backotter-VERSION-1.{x86_64,aarch64}.rpm
# They need a VERSION of X.Y.Z, a bko-backup that knows /usr/libexec/backotter,
# the public key stick/backotter-packages.asc (docs/release-keys.md), and
# dpkg-deb or rpmbuild.  All that is said below
# of the tarballs holds for them too, but one thing: their bytes depend on the
# set and on this host's versions of dpkg, rpm and liblzma.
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
# release: named backotter-backup-VERSION-staging-linux-ARCH.tar (packages:
# backotter-staging_VERSION_ARCH.deb and so on), and put where --out says,
# which it then needs.  --out: default BKO_WORK/backup-release.  ARCH: amd64 or
# arm64 (default: each the set has; name amd64 alone while arm64's bundle has
# no test proof).  VERSION is the set's linux-ARCH/VERSION.
#
# backotter-get isn't in the set: it is this checkout's.  So a tarball's bytes
# depend on the set and on that script, and a changed script needs a new
# version, as changed programs do.  Refused: a script with a release's list in
# it (stick/release_script.py fills in a copy, for the site), as its sums can't
# be those of a file that holds it; and one that sh can't read.  The licences
# are this checkout's too, but for the GPL's text, which is this host's.
# Refused: licences of another rustic-bko than the set's (stick/licences.py).
#
# The same set and script give the same bytes on every host: sorted names, root:root,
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
# shellcheck source=backup-package.sh
. "$(dirname "$0")/backup-package.sh" || die "no backup-package.sh beside this script"
W=${BKO_WORK:-/home/m/backotter-work}
SET=$W/backup-bin OUT="" replace=no list=tar
while [[ $# -gt 0 ]]; do
    case $1 in
        --set|--out) [[ -n ${2:-} ]] || die "$1 DIR"; if [[ $1 == --set ]]; then SET=$2; else OUT=$2; fi; shift 2 ;;
        --kinds) list=${2:-}; [[ $list =~ ^(tar|deb|rpm)(,(tar|deb|rpm))*$ ]] || die "--kinds LIST: of tar, deb and rpm, joined by commas, not '$list'"; shift 2 ;;
        --replace) replace=yes; shift ;;
        -*) die "usage: backup-tarball.sh [--kinds LIST] [--set DIR --out DIR] [--out DIR] [--replace] [ARCH...]" ;;
        *) break ;;
    esac
done
for a; do [[ $a == amd64 || $a == arm64 ]] || die "ARCH: amd64 or arm64, not '$a'"; done
kinds="" packages=""   # (each once, in this order)
for k in tar deb rpm; do [[ ,$list, != *,$k,* ]] || { kinds+=" $k"; [[ $k == tar ]] || packages+=" $k"; }; done
why=$(package_ready $kinds) || die "$why"
GET=$(cd "$(dirname "$0")" && pwd)/backotter-get.sh
[[ -f $GET ]] || die "no backotter-get.sh beside this script"
why=$(sh -n "$GET" 2>&1) || die "sh can't read $GET: $why"
awk '/^# RELEASE LINES: begin/ { b++ } /<<.END_RELEASE.$/ { o++; at = NR } /^END_RELEASE$/ { c++; ok = NR == at + 1 }
     END { exit !(b == 1 && o == 1 && c == 1 && ok) }' "$GET" ||
    die "$GET must have one block of release lines, with nothing in it: a list belongs in the site's copy only (stick/release_script.py)"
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
    why=$(licences_fit "$a") || die "$why"
    [[ -z $packages ]] || why=$(package_fits "$a") || die "$why"
done
when=${SOURCE_DATE_EPOCH:-1767225600}
[[ $when =~ ^[0-9]+$ ]] || die "SOURCE_DATE_EPOCH: seconds, not '$when'"
version() { head -n 1 "$SET/linux-$1/VERSION"; }
# name KIND ARCH: the file's name.
name() {
    if [[ $1 == tar ]]; then echo "backotter-backup-$(version "$2")$stage-linux-$2.tar"; else package_name "$1" "$2" "$(version "$2")" "$stage"; fi
}
umask 022
mkdir -p "$OUT" && exec {ol}<"$OUT" && flock -w 300 "$ol" || die "can't open $OUT, or another run holds it"

# What is in OUT already, by its own SHA256SUMS (the header).
mine=" "; for k in $kinds; do for a; do mine+="$(name "$k" "$a") "; done; done
old=""; [[ ! -f $OUT/SHA256SUMS ]] || old=$(cat "$OUT/SHA256SUMS") || die "can't read $OUT/SHA256SUMS"
listed() { awk -v f="$1" '$2 == f { print $1 }' <<<"$old"; }
while read -r s f; do
    [[ -n $s && ! ( $replace == yes && $mine == *" $f "* ) ]] || continue
    [[ -f $OUT/$f ]] || die "$OUT/$f is in its SHA256SUMS and not there: put it back, or take its line out"
    [[ $(sha256sum "$OUT/$f" | cut -d' ' -f1) == "$s" ]] || die "$OUT/$f isn't what $OUT/SHA256SUMS says it was: damaged or replaced; nothing made"
done <<<"$old"
for f in "$OUT"/backotter-backup-*.tar "$OUT"/backotter*.deb "$OUT"/backotter*.rpm; do
    [[ -f $f && $mine != *" ${f##*/} "* && -z $(listed "${f##*/}") ]] || continue
    die "$f has no line in $OUT/SHA256SUMS: this script made it and was cut short, or didn't make it; nothing made"
done

t=$(mktemp -d "$OUT/.tar.XXXXXX") || die "can't write $OUT"
trap 'rm -rf "$t"' EXIT
# package_tar ARCH VERSION FILE, as backup-package.sh's two: makes FILE, and reads it back by
# its own SHA256SUMS.
# shellcheck disable=SC2317  # (called as package_KIND, below)
package_tar() {
    local a=$1 n; n=$(basename "$3" .tar)
    mkdir -p "$t/in/$n/linux-$a" &&
        (cd "$SET/linux-$a" && cp -- $FILES COMMIT HOLT_COMMIT VERSION "$t/in/$n/linux-$a/") &&
        cp -- "$GET" "$t/in/$n/linux-$a/backotter-get" &&
        backup_set_rustic "$SET/linux-$a/rustic-commit" | sed 's/ /\nrustic_core /' >"$t/in/$n/linux-$a/rustic-commit" &&
        backup_set_lines "$SET" "linux-$a" >"$t/in/$n/SHA256SUMS" &&
        package_licence >"$t/in/$n/LICENCES.txt" &&
        (cd "$t/in/$n" && for f in backotter-get $FROM; do sha256sum "linux-$a/$f" || exit 1; done && sha256sum LICENCES.txt) >"$t/from" && cat "$t/from" >>"$t/in/$n/SHA256SUMS" &&
        (cd "$t/in/$n" && chmod 755 . "linux-$a" && cd "linux-$a" && chmod 755 $FILES backotter-get && chmod 644 $FROM ../SHA256SUMS ../LICENCES.txt) &&
        tar -C "$t/in" --format=ustar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$when" -cf "$3" "$n" &&
        tar -C "$t/back" -xf "$3" && (cd "$t/back/$n" && sha256sum -c --quiet --strict SHA256SUMS)
}
ex=0 made=""
for k in $kinds; do for a; do
    n=$(name "$k" "$a")
    rm -rf "${t:?}"/*
    if mkdir "$t/back" && "package_$k" "$a" "$(version "$a")" "$t/$n"; then
        if [[ -e $OUT/$n && $replace == no ]] && ! cmp -s "$t/$n" "$OUT/$n"; then
            echo "backup-tarball: $OUT/$n is there with other bytes: left as it is (a new build needs a new version; --replace overwrites it)" >&2
            ex=2; continue
        fi
        s=$(sha256sum "$t/$n" | cut -d' ' -f1)
        chmod 644 "$t/$n" && mv -f "$t/$n" "$OUT/$n" && made+="$s  $n"$'\n' && echo "$OUT/$n: $s" && continue
    fi
    echo "backup-tarball: $n not made" >&2; [[ $ex != 0 ]] || ex=1
done; done
[[ -n $made ]] || exit "$ex"
# The old lines but for those made again, and the new ones.
if { [[ -z $old ]] || awk 'NR == FNR { new[$2] = 1; next } NF && !($2 in new)' <(printf '%s' "$made") - <<<"$old"; printf '%s' "$made"; } |
        LC_ALL=C sort -k 2 >"$t/sums" && chmod 644 "$t/sums" && mv -f "$t/sums" "$OUT/SHA256SUMS"; then :
else
    echo "backup-tarball: $OUT/SHA256SUMS not written" >&2; ex=1
fi
exit "$ex"
