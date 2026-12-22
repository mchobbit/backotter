#!/usr/bin/env bash
# backup-tarball.sh [--set DIR] [--out DIR] [ARCH...]: bko-backup's release
# tarballs (docs/design/bko-backup.md, open question 2), one per
# architecture of a backup-bin set:
#   OUT/backotter-backup-VERSION-linux-ARCH.tar
# holding one folder of the tarball's name with
#   SHA256SUMS                                 the set's three lines for ARCH
#   linux-ARCH/{bko-backup,bko-holt,rustic-bko}
# and OUT/SHA256SUMS, a line for each such tarball there.  On the machine:
#   tar -xf backotter-backup-VERSION-linux-ARCH.tar
#   sudo ./backotter-backup-VERSION-linux-ARCH/linux-ARCH/bko-backup setup
# (setup finds SHA256SUMS one folder up and checks the three by it).
#
# --set: the set (default BKO_WORK/backup-bin), which
# stick/img-refresh-backup.sh writes; its SHA256SUMS must check and name the
# three for each ARCH.  --out: default BKO_WORK/backup-release.  ARCH: amd64
# or arm64 (default: each the set has).  VERSION is the set's linux-ARCH/VERSION.
#
# The same set gives the same bytes on every host: sorted names, root:root,
# modes 755 and 644, one time (SOURCE_DATE_EPOCH, default 2026-01-01).  Each
# tarball is read back and checked by its own SHA256SUMS before it is renamed
# in.  An OUT/NAME there with other bytes is refused unless --replace: a
# published name keeps its bytes (a new build gets a new version).
#
# It runs none of the programs and takes no farm lock but the set's flock
# (shared).  Needs GNU tar.  Exit 0; 1 when a tarball failed; 2 on bad usage
# or a refusal.
set -uo pipefail
die() { echo "backup-tarball: $*" >&2; exit 2; }
W=${BKO_WORK:-/home/m/backotter-work}
SET=$W/backup-bin OUT=$W/backup-release replace=no
while [[ $# -gt 0 ]]; do
    case $1 in
        --set|--out) [[ -n ${2:-} ]] || die "$1 DIR"; if [[ $1 == --set ]]; then SET=$2; else OUT=$2; fi; shift 2 ;;
        --replace) replace=yes; shift ;;
        -*) die "usage: backup-tarball.sh [--set DIR] [--out DIR] [--replace] [ARCH...]" ;;
        *) break ;;
    esac
done
for a; do [[ $a == amd64 || $a == arm64 ]] || die "ARCH: amd64 or arm64, not '$a'"; done
FILES="bko-backup bko-holt rustic-bko"
[[ -d $SET ]] || die "no $SET (stick/img-refresh-backup.sh writes it)"
exec {sl}<"$SET" && flock -s -w 300 "$sl" || die "a refresh holds $SET"
[[ -f $SET/SHA256SUMS ]] || die "$SET has no SHA256SUMS (a refresh cut short: rerun stick/img-refresh-backup.sh)"
(cd "$SET" && sha256sum -c --quiet --strict SHA256SUMS) || die "$SET/SHA256SUMS doesn't check"
if [[ $# -eq 0 ]]; then
    for a in amd64 arm64; do [[ ! -d $SET/linux-$a ]] || set -- "$@" "$a"; done
    [[ $# -gt 0 ]] || die "$SET has no linux-amd64 or linux-arm64"
fi
for a; do
    v=$(head -n 1 "$SET/linux-$a/VERSION" 2>/dev/null)
    [[ $v =~ ^[0-9][0-9A-Za-z.+-]*$ ]] || die "$SET/linux-$a has no VERSION"
    for f in $FILES; do
        [[ $(awk -v f="linux-$a/$f" '$2 == f' "$SET/SHA256SUMS" | wc -l) -eq 1 ]] || die "$SET/SHA256SUMS doesn't name linux-$a/$f once"
    done
done
when=${SOURCE_DATE_EPOCH:-1767225600}
[[ $when =~ ^[0-9]+$ ]] || die "SOURCE_DATE_EPOCH: seconds, not '$when'"
umask 022
mkdir -p "$OUT" && t=$(mktemp -d "$OUT/.tar.XXXXXX") || die "can't write $OUT"
trap 'rm -rf "$t"' EXIT
ex=0
for a; do
    n=backotter-backup-$(head -n 1 "$SET/linux-$a/VERSION")-linux-$a
    rm -rf "${t:?}"/*
    if mkdir -p "$t/in/$n/linux-$a" "$t/back" &&
       (cd "$SET/linux-$a" && cp -- $FILES "$t/in/$n/linux-$a/") &&
       awk -v d="linux-$a/" 'index($2, d) == 1' "$SET/SHA256SUMS" >"$t/in/$n/SHA256SUMS" &&
       chmod 755 "$t/in/$n" "$t/in/$n/linux-$a" "$t/in/$n/linux-$a"/* && chmod 644 "$t/in/$n/SHA256SUMS" &&
       tar -C "$t/in" --format=ustar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$when" -cf "$t/$n.tar" "$n" &&
       tar -C "$t/back" -xf "$t/$n.tar" && (cd "$t/back/$n" && sha256sum -c --quiet --strict SHA256SUMS); then
        if [[ -e $OUT/$n.tar && $replace == no ]] && ! cmp -s "$t/$n.tar" "$OUT/$n.tar"; then
            echo "backup-tarball: $OUT/$n.tar is there with other bytes: left as it is (a new build needs a new version; --replace overwrites it)" >&2
            ex=2; continue
        fi
        chmod 644 "$t/$n.tar" && mv -f "$t/$n.tar" "$OUT/$n.tar" && echo "$OUT/$n.tar: $(sha256sum "$OUT/$n.tar" | cut -d' ' -f1)" && continue
    fi
    echo "backup-tarball: $n.tar not made" >&2; [[ $ex != 0 ]] || ex=1
done
if (cd "$OUT" && LC_ALL=C && for f in backotter-backup-*-linux-*.tar; do [[ ! -f $f ]] || sha256sum "$f" || exit 1; done) >"$t/sums"; then
    [[ ! -s $t/sums ]] || { chmod 644 "$t/sums" && mv -f "$t/sums" "$OUT/SHA256SUMS"; } || ex=1
else
    echo "backup-tarball: $OUT/SHA256SUMS not written" >&2; ex=1
fi
exit "$ex"
