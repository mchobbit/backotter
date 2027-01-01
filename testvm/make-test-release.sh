#!/usr/bin/env bash
# make-test-release.sh [--arm64 HOST] [--image FILE] [--new-key V] OUT V...: whole releases of BackOtter to test
# with (docs/design/distribution.md, "Built (DI6)"), made by stick/release.sh --test: this checkout's bko-backup
# with this host's bko-holt and rustic-bko, as the tarball, the .deb and the .rpm, a stand-in for the rescue image,
# the package lists for apt, dnf and zypper, the signed manifest, and the script with its list.  One release for
# each V (X.Y.Z), numbered from 1 in that order, for amd64 and with --arm64 for arm64 too (which has no image):
#
#   OUT/V/          the whole site as it stood once V was staged: sh, release/, deb/, rpm/, key/
#   OUT/site        a link to the last one
#   OUT/stranger/   latest.json and latest.json.minisig, InRelease, repomd-x86_64.xml.asc: the last release's,
#                   signed by keys that nobody here knows
#   OUT/thief/      with --new-key: deb/ and rpm/ with a tiny package backotter 9.9.9, all signed by the old key
#
# testvm/release-server.py serves OUT/site or OUT/V; testvm/release-check.sh, testvm/backotter-get-check.sh and
# testvm/stick-write-check.sh use it.
#
#   WEAR_TAG=bko-backup:RUN ~/backotter-work/cmp-run.sh --reserve 6 6 \
#       testvm/make-test-release.sh --new-key 0.9.3 OUT 0.9.1 0.9.2 0.9.3 0.9.4
#
# The user's part, the two signings of each release, is played with the very lines of docs/release-keys.md, "Sign a
# release".  The first release also runs bko-backup's tests, which can take half an hour.
#
# --new-key V: V is the first release of a change of GPG keys (docs/release-keys.md, "A new GPG key"): it holds both
# keys, and is signed with the old one.  Every later version has the new one alone.  V can't be the last.
#
# --arm64 HOST: an arm64 host's ssh name (m@bigfoot.local), which only builds
# bko-backup: natively, by this checkout's build-holt.sh, under cmp-run.sh
# --reserve 4 6 there, in a folder of its own in /mnt/bko-ram that is removed at
# the end.  Its bko-holt and rustic-bko are read from HOST's
# backotter-work/backup-bin; they must be of the same round as this host's.
# The keys stay here, and all else is made here.
#
# --image FILE: a real rescue image, only read: a copy of it is the last V's amd64
# image, instead of the stand-in's random bytes (testvm/stick-write-check.sh).
#
# make-test-release.sh --lines DIR only writes those lines of the doc to DIR: pass1.sh, pass2.sh, and back.sh, which
# copies release $N's signatures from stick A to T again.  The sticks A, A2 and T are folders of $MEDIA there
# (test_release_sh.py).
#
# FOR TESTS ONLY.  The keys are made here, without a password, and their
# secret halves are deleted at the end: they sign nothing else, and no
# released BackOtter accepts them.  They and the version go into a copy of
# the checkout, a git repository of its own with no remote, so nothing of
# this can be pushed.
#
# Needs a host with stick/release.sh's tools (Chopin), gpg, Rust 1.95.0 with the
# static target, and BKO_WORK/backup-bin.  HOST needs build-holt.sh's Rust,
# cmp-run.sh and that set, and must let this host's user in by ssh key.  OUT must
# not be there.  Exit 0; 1 when a step failed; 2 on bad usage or where something
# is missing.
set -euo pipefail
die() { echo "make-test-release: $*" >&2; exit 2; }
TOP=$(cd "$(dirname "$0")/.." && pwd)
lines() {
    python3 -I - "$TOP/docs/release-keys.md" "$1" <<'EOP'
import re, sys
with open(sys.argv[1]) as f:
    text = f.read().split("## Sign a release\n")[1].split("\n## ")[0]
b = ["".join(x[len(pad):] + "\n" for x in block.splitlines()) for pad, block in re.findall(r"(?ms)^( +)```sh\n(.*?)^ +```$", text)]
if len(b) != 6:
    sys.exit(f"make-test-release: docs/release-keys.md has {len(b)} blocks of lines in \"Sign a release\", not 6")
# (The second signing is typed in the first one's terminal: it knows A and T.)
for name, s in (("pass1", b[0] + b[1]), ("pass2", b[0].split("; mkdir")[0] + "\n" + b[2] + b[3] + b[4]), ("back", b[5].replace("N=7", "N=$N"))):
    with open(f"{sys.argv[2]}/{name}.sh", "w") as f:
        f.write(s.replace("/media/$USER", "$MEDIA").replace("less latest.json", "cat latest.json"))
EOP
}
ARM='' IMAGE='' NEW=''
while [[ ${1:-} == --* ]]; do
    case $1 in
        --arm64) ARM=${2:-}; [[ $ARM =~ ^[a-z0-9_]+@[A-Za-z0-9][A-Za-z0-9.-]*$ ]] || die "--arm64 HOST: USER@NAME, not '$ARM'" ;;
        --image) IMAGE=${2:-}; [[ -f $IMAGE ]] || die "--image FILE: a rescue image, not '$IMAGE'"; IMAGE=$(realpath -- "$IMAGE") ;;
        --new-key) NEW=${2:-}; [[ -n $NEW ]] || die "--new-key V" ;;
        --lines) [[ $# == 2 && -d $2 ]] || die "--lines DIR"; lines "$2"; exit ;;
        *) die "unknown: $1" ;;
    esac
    shift 2
done
[[ $# -ge 2 ]] || die "usage: make-test-release.sh [--arm64 HOST] [--image FILE] [--new-key V] OUT V..."
OUT=$(realpath -m -- "$1"); shift
for v; do [[ $v =~ ^(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){2}$ ]] || die "V: X.Y.Z, not '$v'"; done
[[ $(printf '%s\n' "$@" | sort -uV) == "$(printf '%s\n' "$@")" ]] || die "name each V once, the oldest first"
[[ -z $NEW || " $*" == *" $NEW "* ]] || die "--new-key $NEW: one of the versions, and not the last"
[[ ! -e $OUT ]] || die "$OUT is there"
for p in gpg rpmbuild minisign dpkg-deb git python3; do command -v "$p" >/dev/null || die "no $p on this host ($(uname -n))"; done
[[ $(uname -m) == x86_64 ]] || die "this host is $(uname -m), not x86_64"
umask 022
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
# off: no gpg-agent runs for the keys here any more.
# (Never HOME/.gnupg: gpg takes that for the usual one, and gives the keys to the login's own agent, which keeps them.)
off() { local h; for h in "$T"/*/gnupg; do [[ ! -d $h ]] || GNUPGHOME=$h gpgconf --kill all; done; }
trap 'off; rm -rf "${T:?}"; [[ -z $FAR ]] || far "rm -rf $FAR" </dev/null' EXIT
trap 'exit 130' INT TERM HUP
export TMPDIR=$T/tmp GIT_CONFIG_GLOBAL=/dev/null
# (None of a loop's or a test world's settings for the scripts below.)
unset T2_HOST_ROOT BACKUP_BIN BACKUP_BUILD HOLT_BIN BKO_BIN SOURCE_DATE_EPOCH HOLT_INFO PACKAGE_KEY LICENCES_RUSTIC
export BKO_WORK=$T/work BKO_RELEASES=$T/releases
mkdir -p "$T"/{tmp,src,keys,build,out,site} "$T"/media/{A/keys,A/signed,A2/signed,T}
lines "$T"

tar -C "$TOP" --exclude=target --exclude=__pycache__ -cf - LICENSE backup holt stick | tar -C "$T/src" -xf -
for k in main spare stranger; do minisign -G -W -p "$T/keys/$k.pub" -s "$T/keys/$k.key" >/dev/null; done
for k in main spare; do echo "$k $(sed -n 2p "$T/keys/$k.pub")"; done >"$T/src/backup/release-keys"
for k in main.key main.pub spare.pub; do cp "$T/keys/$k" "$T/media/A/keys/backotter-$k"; done
# g KEY ARG...: gpg with that key alone: old, new or stranger.
g() { GNUPGHOME=$T/$1/gnupg gpg --batch --yes --quiet -u "BackOtter packages" --digest-algo SHA512 "${@:2}"; }
for k in old new stranger; do
    mkdir -p "$T/$k"; mkdir -m 700 "$T/$k/gnupg"
    g $k --passphrase '' --quick-generate-key "BackOtter packages" rsa4096 sign never 2>/dev/null
    g $k --armor --export "BackOtter packages" >"$T/keys/$k.asc"
done
# key KEY FILE...: that one is on stick A from now on, and the packages hold these public ones.
key() {
    g "$1" --armor --export-secret-keys "BackOtter packages" >"$T/media/A/keys/backotter-packages.secret.asc"
    (cd "$T/keys" && cat "${@:2}") >"$T/src/stick/backotter-packages.asc"
}
key old old.asc
git -C "$T/src" init -q
printf '%s\n' /COMMIT __pycache__ >"$T/src/.git/info/exclude"   # (release.sh wants a clean checkout)

# bko-holt and rustic-bko: each host's bundle's, as the sets that a refresh reads.
# bins BUNDLE PLATFORM
bins() {
    mkdir -p "$BKO_WORK/holt-bin/$2" "$BKO_WORK/bko-bin/$2" "$T/build/$2"
    cp -p "$1/bko-holt" "$BKO_WORK/holt-bin/$2/"; cp "$1/HOLT_COMMIT" "$BKO_WORK/holt-bin/$2/COMMIT"
    cp -p "$1/rustic-bko" "$1/rustic-commit" "$BKO_WORK/bko-bin/$2/"
}
bins "$BIN" linux
if [[ -n $ARM ]]; then
    FAR=$(far mktemp -d /mnt/bko-ram/make-test-release.XXXXXX </dev/null)
    [[ $FAR =~ ^/mnt/bko-ram/make-test-release\.[A-Za-z0-9]+$ ]] || { FAR=; die "no scratch folder on $ARM"; }
    mkdir "$T/arm64"
    far tar -C backotter-work/backup-bin/linux-arm64 -cf - bko-holt HOLT_COMMIT rustic-bko rustic-commit SHA256SUMS </dev/null | tar -C "$T/arm64" -xf -
    (cd "$T/arm64" && sha256sum -c --quiet --ignore-missing SHA256SUMS)
    bins "$T/arm64" linux-arm64
    tar -C "$TOP" -cf - testvm/holttest1d/build-holt.sh testvm/hosts.sh testvm/hosts.json testvm/test2/t2lib/hosts.py |
        far "mkdir $FAR/tmp && tar -C $FAR -xf -"
fi
for d in holt-bin bko-bin; do (cd "$BKO_WORK/$d" && sha256sum -- */* >SHA256SUMS); done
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

# pass N: the user at signing N of $v, with the doc's own lines.  (The second ends with stick A2: DONE comes twice.)
pass() {
    local s=$BKO_RELEASES/$v
    rm -rf "${T:?}"/media/T/pass*; cp -r "$s/pass$1" "$T/media/T/"
    MEDIA=$T/media HOME=$T/pc GNUPGHOME=$T/pc/gnupg bash "$T/pass$1.sh" >"$T/pass.log" 2>&1 || true
    [[ $(grep -cx DONE "$T/pass.log") == "$1" ]] || { cat "$T/pass.log" >&2; echo "make-test-release: signing $1 of $v failed (above)" >&2; exit 1; }
    [[ -n $(find "$T/pc/gnupg/private-keys-v1.d" -name '*.key') ]] || { echo "make-test-release: the throwaway key went to another gpg-agent than this folder's" >&2; exit 1; }
    for f in "$T/media/T/pass$1"/{*.sig,*.minisig,InRelease,*.asc}; do [[ ! -f $f ]] || cp "$f" "$s/in/"; done
}

no=(--no-image arm64) first=(--first) platforms=linux
[[ -n $ARM ]] && platforms="linux linux-arm64" || no=(--no-arm64)
release=$T/src/stick/release.sh
for v; do
    echo "== $v"
    [[ $v != "$NEW" ]] || key old new.asc old.asc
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
    git -C "$T/src" add -A
    git -C "$T/src" -c user.name=test -c user.email=test@invalid commit -q -m "TEST ONLY: $v"
    git -C "$T/src" rev-parse HEAD >"$T/src/COMMIT"
    for a in $ARCHES; do build "$a"; done
    # shellcheck disable=SC2086  # (words)
    BACKUP_BUILD=$T/build "$T/src/stick/img-refresh-backup.sh" "$(cat "$T/src/COMMIT")" $platforms
    # The image, as img-publish.sh would give it.
    d=$T/images/$v
    mkdir -p "$d/linux"
    if [[ -n $IMAGE && $v == "${!#}" ]]; then cp -- "$IMAGE" "$d/linux/test.img"; else head -c 67108864 /dev/urandom >"$d/linux/test.img"; fi
    (cd "$d/linux" && sha256sum test.img >SHA256SUMS)
    cp "$BIN/HOLT_COMMIT" "$d/linux/bko-holt.commit"
    echo '{}' >"$d/PUBLISHED.json"

    off; rm -rf "${T:?}/pc"; mkdir "$T/pc"; mkdir -m 700 "$T/pc/gnupg"   # (the offline PC, just started)
    "$release" prepare "$v" --test --images "$d" "${no[@]}" "${first[@]}"
    pass 1
    "$release" signed "$v" >/dev/null
    pass 2
    "$release" signed "$v"
    "$release" stage "$v" "$T/site"
    "$release" uploaded "$v"
    cp -al "$T/site" "$T/out/$v"
    first=()
    [[ $v != "$NEW" ]] || key new new.asc
done
ln -s "$v" "$T/out/site"

s=$T/out/stranger d=$BKO_RELEASES/$v/pass2
mkdir "$s"
cp "$d/latest.json" "$s/"
minisign -S -s "$T/keys/stranger.key" -m "$s/latest.json" -x "$s/latest.json.minisig" -t "TEST ONLY" >/dev/null
g stranger --output "$s/InRelease" --clear-sign "$d/Release"
g stranger --armor --output "$s/repomd-x86_64.xml.asc" --detach-sign "$d/repomd-x86_64.xml"

if [[ -n $NEW ]]; then
    d=$T/thief n=backotter-9.9.9-1.x86_64.rpm s=$T/out/thief
    mkdir -p "$d/tree/DEBIAN" "$d/tree/usr/share/backotter" "$d/made"
    echo thief >"$d/tree/usr/share/backotter/thief"
    printf '%s\n' "Package: backotter" "Version: 9.9.9" "Architecture: amd64" "Maintainer: thief <thief@invalid>" \
        "Description: TEST ONLY" " test" >"$d/tree/DEBIAN/control"
    dpkg-deb --root-owner-group -Zxz --build "$d/tree" "$d/made/backotter_9.9.9_amd64.deb" >/dev/null
    printf '%s\n' "Name: backotter" "Version: 9.9.9" "Release: 1" "Summary: TEST ONLY" "License: GPL-3.0-or-later" "AutoReqProv: no" \
        %description test %install "cp -a $d/tree/usr %{buildroot}/" %files /usr/share/backotter/thief >"$d/spec"
    HOME=$d rpmbuild -bb --quiet --target x86_64-linux --define "_topdir $d/rpm" --define "_dbpath $d/db" "$d/spec"
    python3 "$T/src/stick/release_gpg.py" header "$d/rpm/RPMS/x86_64/$n" "$d/header"
    g old --output "$d/header.sig" --detach-sign "$d/header"
    python3 "$T/src/stick/release_gpg.py" insert "$d/rpm/RPMS/x86_64/$n" "$d/header.sig" "$d/made/$n"
    python3 "$T/src/stick/release_repo.py" --when "$(date +%s)" --out "$s" "$d"/made/*
    g old --output "$s/deb/dists/stable/InRelease" --clear-sign "$s/deb/dists/stable/Release"
    rm "$s/deb/dists/stable/Release"
    for a in x86_64 aarch64; do g old --armor --output "$s/rpm/$a/repodata/repomd.xml.asc" --detach-sign "$s/rpm/$a/repodata/repomd.xml"; done
fi
off; rm -r "${T:?}"/{keys,media,pc,old,new,stranger}
mkdir -p "$(dirname "$OUT")"
cp -a "$T/out" "$OUT.part"
mv "$OUT.part" "$OUT"
echo "make-test-release: $OUT: $*"
