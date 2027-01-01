#!/usr/bin/env bash
# make-test-release.sh [--arm64 HOST] [--image FILE] OUT V...: whole releases of BackOtter to test with
# (docs/design/distribution.md, "Built (DI4)"): this checkout's bko-backup
# with this host's bko-holt and rustic-bko, as the tarball, the .deb and the
# .rpm, a stand-in for the rescue image, the signed manifest and the script
# with its list.  One release for each V (X.Y.Z), numbered from 1 in that
# order, for amd64 and with --arm64 for arm64 too:
#
#   OUT/V/      that release's files, latest.json, latest.json.minisig, sh
#   OUT/        every release's files, and the last one's latest.json,
#               latest.json.minisig and sh
#   OUT/stranger/   the last one's latest.json, signed by a key that no
#               program here knows
#
# testvm/release-server.py serves OUT; testvm/backotter-get-check.sh uses it.
#
#   WEAR_TAG=bko-backup:RUN ~/backotter-work/cmp-run.sh --reserve 4 6 \
#       testvm/make-test-release.sh OUT 0.9.1 0.9.2
#
# --arm64 HOST: an arm64 host's ssh name (m@bigfoot.local), which only builds
# bko-backup: natively, by this checkout's build-holt.sh, under cmp-run.sh
# --reserve 4 6 there, in a folder of its own in /mnt/bko-ram that is removed at
# the end.  Its bko-holt and rustic-bko are read from HOST's
# backotter-work/backup-bin.  The keys stay here, and all else is made here.
#
# --image FILE: a real rescue image, only read: a copy of it is the last V's amd64
# image, instead of the stand-in's random bytes (testvm/stick-write-check.sh).
#
# FOR TESTS ONLY.  The keys are made here, without a password, and their
# secret halves are deleted at the end: they sign nothing else, and no
# released BackOtter accepts them.  They and the version go into a copy of
# the checkout, a git repository of its own with no remote, so nothing of
# this can be pushed.
#
# Needs a host with rpmbuild (Chopin), minisign, git, Rust 1.95.0 with the
# static target, and BKO_WORK/backup-bin.  HOST needs build-holt.sh's Rust,
# cmp-run.sh and that set, and must let this host's user in by ssh key.  OUT must
# not be there.  Exit 0; 1 when a step failed; 2 on bad usage or where something
# is missing.
set -euo pipefail
die() { echo "make-test-release: $*" >&2; exit 2; }
ARM='' IMAGE=''
while [[ ${1:-} == --* ]]; do
    case $1 in
        --arm64) ARM=${2:-}; [[ $ARM =~ ^[a-z0-9_]+@[A-Za-z0-9][A-Za-z0-9.-]*$ ]] || die "--arm64 HOST: USER@NAME, not '$ARM'" ;;
        --image) IMAGE=${2:-}; [[ -f $IMAGE ]] || die "--image FILE: a rescue image, not '$IMAGE'"; IMAGE=$(realpath -- "$IMAGE") ;;
        *) die "unknown: $1" ;;
    esac
    shift 2
done
[[ $# -ge 2 ]] || die "usage: make-test-release.sh [--arm64 HOST] [--image FILE] OUT V..."
OUT=$(realpath -m -- "$1"); shift
for v; do [[ $v =~ ^(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){2}$ ]] || die "V: X.Y.Z, not '$v'"; done
[[ $(printf '%s\n' "$@" | sort -uV) == "$(printf '%s\n' "$@")" ]] || die "name each V once, the oldest first"
[[ ! -e $OUT ]] || die "$OUT is there"
for p in rpmbuild minisign dpkg-deb git python3; do command -v "$p" >/dev/null || die "no $p on this host ($(uname -n))"; done
[[ $(uname -m) == x86_64 ]] || die "this host is $(uname -m), not x86_64"
umask 022
TOP=$(cd "$(dirname "$0")/.." && pwd)
BIN=${BKO_WORK:-$HOME/backotter-work}/backup-bin/linux-amd64
for f in bko-holt rustic-bko HOLT_COMMIT rustic-commit; do [[ -f $BIN/$f ]] || die "no $BIN/$f"; done
far() { ssh -o BatchMode=yes -o ConnectTimeout=20 "$ARM" "$@"; }   # (HOST's shell reads the words again)
FAR='' ARCHES=amd64
if [[ -n $ARM ]]; then
    ARCHES="amd64 arm64"
    [[ $(far uname -m </dev/null) == aarch64 ]] || die "$ARM doesn't answer, or isn't an arm64 host"
fi
[[ -n ${TMPDIR:-} && -d $TMPDIR ]] || TMPDIR=$([[ -d /mnt/bko-ram ]] && echo /mnt/bko-ram || echo /bkoscratch/tmp)
T=$(mktemp -d "$TMPDIR/make-test-release.XXXXXX")
trap 'rm -rf "$T"; [[ -z $FAR ]] || far "rm -rf $FAR" </dev/null' EXIT
trap 'exit 130' INT TERM HUP
export TMPDIR=$T/tmp GIT_CONFIG_GLOBAL=/dev/null
# (None of a loop's or a test world's settings for the scripts below.)
unset T2_HOST_ROOT BACKUP_BIN BACKUP_BUILD HOLT_BIN BKO_BIN SOURCE_DATE_EPOCH HOLT_INFO
mkdir "$T/tmp" "$T/src" "$T/keys"

tar -C "$TOP" --exclude=target -cf - LICENSE backup holt stick | tar -C "$T/src" -xf -
for k in main spare stranger; do minisign -G -W -p "$T/keys/$k.pub" -s "$T/keys/$k.key" >/dev/null; done
for k in main spare; do echo "$k $(sed -n 2p "$T/keys/$k.pub")"; done >"$T/src/backup/release-keys"
git -C "$T/src" init -q
sign() { minisign -S -s "$T/keys/$1.key" -m "$2" -x "$2.minisig" -t "TEST ONLY" >/dev/null; }   # KEY FILE

# bko-holt and rustic-bko: each host's bundle's, as the sets that a refresh reads.  Each
# architecture has sets of its own: the two hosts' bundles may be of different rounds.
platform() { if [[ $1 == amd64 ]]; then echo linux; else echo "linux-$1"; fi; }
if [[ -n $ARM ]]; then
    FAR=$(far mktemp -d /mnt/bko-ram/make-test-release.XXXXXX </dev/null)
    [[ $FAR =~ ^/mnt/bko-ram/make-test-release\.[A-Za-z0-9]+$ ]] || { FAR=; die "no scratch folder on $ARM"; }
    mkdir "$T/arm64"
    far tar -C backotter-work/backup-bin/linux-arm64 -cf - bko-holt HOLT_COMMIT rustic-bko rustic-commit SHA256SUMS </dev/null | tar -C "$T/arm64" -xf -
    (cd "$T/arm64" && sha256sum -c --quiet --ignore-missing SHA256SUMS)
    tar -C "$TOP" -cf - testvm/holttest1d/build-holt.sh testvm/hosts.sh testvm/hosts.json testvm/test2/t2lib/hosts.py |
        far "mkdir $FAR/tmp && tar -C $FAR -xf -"
fi
for a in $ARCHES; do
    p=$(platform "$a") W=$T/work-$a from=$BIN
    [[ $a == amd64 ]] || from=$T/$a
    mkdir -p "$W/holt-bin/$p" "$W/bko-bin/$p" "$T/build/$p"
    cp -p "$from/bko-holt" "$W/holt-bin/$p/"; cp "$from/HOLT_COMMIT" "$W/holt-bin/$p/COMMIT"
    cp -p "$from/rustic-bko" "$from/rustic-commit" "$W/bko-bin/$p/"
    for d in holt-bin bko-bin; do (cd "$W/$d" && sha256sum "$p"/* >SHA256SUMS); done
done
# build ARCH: $T/src's bko-backup, with its record, in $T/build.
build() {
    local tag
    if [[ $1 == amd64 ]]; then
        HOLT_CRATE=backup HOLT_SRC=$T/src HOLT_OUT=$T/build/linux HOLT_LOGS=$T/build "$TOP/testvm/holttest1d/build-holt.sh" linux
        return
    fi
    tag=$(printf %q "${WEAR_TAG:-bko-backup:make-test-release}")
    tar -C "$T/src" -cf - COMMIT backup holt stick/config-partition | far "rm -rf $FAR/src && mkdir $FAR/src && tar -C $FAR/src -xf -"
    # (PATH: else cargo takes the rustc of HOST's distribution, as ssh's PATH has no ~/.cargo/bin.)
    far "umask 022; WEAR_TAG=$tag backotter-work/cmp-run.sh --reserve 4 6 env PATH=\$HOME/.cargo/bin:\$PATH TMPDIR=$FAR/tmp HOLT_CRATE=backup HOLT_SRC=$FAR/src \
        HOLT_OUT=$FAR/build/linux-arm64 HOLT_LOGS=$FAR/build $FAR/testvm/holttest1d/build-holt.sh linux-arm64" </dev/null
    far tar -C "$FAR/build" -cf - linux-arm64/bko-backup linux-arm64/bko-backup.build </dev/null | tar -C "$T/build" -xf -
}

mkdir "$T/out"
prev=
for v; do
    echo "== $v"
    python3 -I - "$T/src/backup" "$v" <<'EOP'
import re, sys
top, v = sys.argv[1:]
for name, at in (("Cargo.toml", r'(\[package\]\nname = "bko-backup"\n(?:#.*\n)*version = ")[^"]+'), ("Cargo.lock", r'(name = "bko-backup"\nversion = ")[^"]+')):
    with open(f"{top}/{name}") as f:
        t, n = re.subn(at, r"\g<1>" + v, f.read())
    if n != 1:
        sys.exit(f"make-test-release: no version of bko-backup's in {name}")
    with open(f"{top}/{name}", "w") as f:
        f.write(t)
EOP
    rm -f "$T/src/COMMIT"
    git -C "$T/src" add -A
    git -C "$T/src" -c user.name=test -c user.email=test@invalid commit -q -m "TEST ONLY: $v"
    git -C "$T/src" rev-parse HEAD >"$T/src/COMMIT"
    d=$T/out/$v
    for a in $ARCHES; do
        W=$T/work-$a image=backotter-live-linux-$v-$a.img
        build "$a"
        BKO_WORK=$W BACKUP_BUILD=$T/build "$T/src/stick/img-refresh-backup.sh" "$(cat "$T/src/COMMIT")" "$(platform "$a")"
        BKO_WORK=$W "$T/src/stick/backup-tarball.sh" --kinds tar,deb,rpm --out "$d" "$a"
        if [[ -n $IMAGE && $a == amd64 && $v == "${!#}" ]]; then cp -- "$IMAGE" "$d/$image"; else head -c 67108864 /dev/urandom >"$d/$image"; fi
        (cd "$d" && sha256sum "$image" >>SHA256SUMS)
    done
    if [[ -z $prev ]]; then number=(--first); else number=(--previous "$prev/latest.json"); fi
    python3 "$T/src/stick/release_manifest.py" --version "$v" --date "$(date -u +%FT%TZ)" "${number[@]}" --out "$T/latest.json" "$d"
    mv "$T/latest.json" "$d/"
    sign main "$d/latest.json"
    python3 "$T/src/stick/release_script.py" --manifest "$d/latest.json" --out "$d/sh"
    prev=$d
done
for v; do ln -f "$T/out/$v"/* "$T/out/"; done   # (the last one's latest.json and sh stay)
rm "$T/out/SHA256SUMS"
mkdir "$T/out/stranger"
cp "$prev/latest.json" "$T/out/stranger/"
sign stranger "$T/out/stranger/latest.json"
rm -r "$T/keys"
mkdir -p "$(dirname "$OUT")"
cp -a "$T/out" "$OUT.part"
mv "$OUT.part" "$OUT"
echo "make-test-release: $OUT: $*"
