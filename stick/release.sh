#!/usr/bin/env bash
# release.sh: makes a release of BackOtter: its packages, the package lists for
# apt, dnf and zypper, the manifest, the script with its list, and the site that
# holds them (docs/design/distribution.md, "Built (DI6)").
#
#   release.sh prepare V --images DIR | --images-of V0 | --no-image amd64
#                        [--no-image arm64] [--no-arm64] [--first] [--test]
#   release.sh signed V            after each of the two signings; before one, it says again what to do
#   release.sh stage V DEST        to a staging site: a folder on this host
#   release.sh uploaded V          V is on the site
#   release.sh withdrawn V         V isn't to be offered any more
#   release.sh renewed DIR         after a change of minisign keys: DIR/N/latest.json.minisig
#   release.sh show                each version, and what comes next
#
# The user signs (docs/release-keys.md, "Sign a release"), on a PC that is
# offline: no key is ever here.  Nothing here reaches the site or GitHub: no word
# uploads.
#
# Run it from a clean worktree of its own at origin/main, as the packages and the
# site's script also hold this checkout's backotter-get.sh, GPG key and licences:
#   git worktree add --detach ~/backotter-work/release-wt origin/main
#   WEAR_TAG=release:V ~/backotter-work/cmp-run.sh --reserve 4 6 ~/backotter-work/release-wt/stick/release.sh prepare V ...
# The programs are BKO_WORK/backup-bin's.
#
# --images DIR      a set that img-publish.sh made, on this host
# --images-of V0    an uploaded version's images, under their old names
# --no-image ARCH   the release has no Linux image for ARCH
# --no-arm64        nothing for arm64 at all
# --first           the very first release
# --test            a test release (testvm/make-test-release.sh): only in a
#                   checkout with no remote, and a state folder of its own.  The
#                   commits aren't compared with origin/main, and only the first
#                   release runs bko-backup's tests.
#
# The state, BKO_RELEASES (default BKO_WORK/releases):
#   signed/N/   every list that the user signed, published or not: latest.json
#               and latest.json.minisig.  Lost: fill it again from stick A
#   V/from      what V was made from: lines "WORD VALUE"
#   V/made/     backup-tarball.sh's files; the .rpm files not yet signed
#   V/images/   the images, under their names in this release
#   V/pass1/    for stick T: each .rpm's header, SHA256SUMS
#   V/files/    the release's files, and SHA256SUMS
#   V/date      the manifest's date, chosen once
#   V/repo/     release_repo.py's output
#   V/pass2/    for stick T: latest.json, Release, repomd-ARCH.xml, SHA256SUMS
#   V/in/       the signatures: the user puts what comes back from T here
#   V/site/     all that goes on the site
#   V/status    "uploaded" or "withdrawn"
# What has its name is whole.  Files are hard links where possible, so nothing
# may write to an image in place.  An uploaded version's images may be deleted.
#
# DECISION(release-host): a release is made on Bigfoot, though this runs on any
# Linux host with the tools, as in the approved spec.  Alternative: Chopin.
# User, 2026-12-28.
#
# Exit 0 when done, or stopped for a signature; 1 when a step failed; 2 on bad
# usage; 3 when refused.
set -euo pipefail
shopt -s inherit_errexit
HERE=$(cd "$(dirname "$0")" && pwd)
TOP=$(dirname "$HERE")
W=${BKO_WORK:-$HOME/backotter-work}
R=${BKO_RELEASES:-$W/releases}
KEY=$HERE/backotter-packages.asc
WITH=''; [[ $R == "$HOME/backotter-work/releases" ]] || WITH="BKO_RELEASES=$R "     # (for the commands that it prints)
umask 022
export LC_ALL=C PYTHONDONTWRITEBYTECODE=1
T='' PART='' USAGE=''
end() {
    trap - EXIT
    [[ -z $T ]] || rm -rf "${T:?}"
    [[ -z $PART ]] || rm -rf "${PART:?}"
    case $1 in 0 | 3 | 129 | 130 | 143) exit "$1" ;; 2) [[ -z $USAGE ]] || exit 2 ;; esac
    echo "release: a step failed" >&2; exit 1
}
trap 'end $?' EXIT
trap 'exit 129' HUP; trap 'exit 130' INT; trap 'exit 143' TERM
die() { USAGE=yes; echo "release: $*" >&2; exit 2; }
refuse() { printf 'release: %s\n' "$@" >&2; exit 3; }
# run CMD...: one of our tools.  Where it refuses (2), and has said why, this refuses too.
run() { local s=0; "$@" || s=$?; [[ $s != 2 ]] || exit 3; [[ $s == 0 ]] || exit 1; }
is_version() { [[ $1 =~ ^(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){2}$ ]]; }
# link FILE TO: the same file, or a copy on another file system.
link() { ln -- "$1" "$2" 2>/dev/null || cp --reflink=auto -- "$1" "$2"; }

# ---- what was signed before
# list N|FILE: "NUMBER VERSION DATE", then "SHA256  VERSION/NAME" for each file.
list() {
    local f=$1; [[ $f == */* ]] || f=$R/signed/$f/latest.json
    python3 -I - "$f" 2>/dev/null <<'EOP' || refuse "$f can't be read as a release's list"
import json, sys
with open(sys.argv[1]) as f:
    d = json.load(f)
print(d["number"], d["version"], d["date"])
for f in d["files"]:
    print(f'{f["sha256"]}  {f["version"]}/{f["name"]}')
EOP
}
numbers() { find "$R/signed" -mindepth 1 -maxdepth 1 -name '[1-9]*' ! -name '*[!0-9]*' -printf '%f\n' | sort -n; }
# version_of N
version_of() { local l; l=$(list "$1"); read -r _ l _ <<<"$l"; echo "$l"; }
# number_of V: the number under which V was signed, or nothing.
number_of() { local n x=""; for n in $(numbers); do [[ $(version_of "$n") != "$1" ]] || x=$n; done; echo "$x"; }
state() { cat "$R/$1/status" 2>/dev/null || true; }
set_state() { mkdir -p "$R/$V"; echo "$1" >"$R/$V/status.part"; mv "$R/$V/status.part" "$R/$V/status"; }

minisign_keys() {
    local k
    k=$(python3 -I -B - "$HERE" <<'EOP'
import sys
sys.path.insert(0, sys.argv[1])
import release_manifest as RM
try:
    with open(RM.KEYS, "rb") as f:
        print("\n".join(RM.public_keys(f.read())))
except RM.Refused as e:
    sys.exit(f"release: {e}")
EOP
    ) || exit 3
    MAIN=$(sed -n 's/^main //p' <<<"$k") SPARE=$(sed -n 's/^spare //p' <<<"$k")
}
# ours LIST SIGNATURE: main or spare signed it.
ours() { minisign -V -P "$MAIN" -m "$1" -x "$2" >/dev/null 2>&1 || minisign -V -P "$SPARE" -m "$1" -x "$2" >/dev/null 2>&1; }

# packages_good V LIST: V's packages have the sums of its list.  $T/sums gets those lines.
packages_good() {
    grep -E '\.(deb|rpm)$' <<<"$2" | sed 's|  .*/|  |' >"$T/sums"
    (cd "$R/$1/files" && sha256sum -c --quiet --strict "$T/sums") >&2 ||
        refuse "$1's .deb and .rpm files in $R/$1/files aren't those of its signed list: take them from the site"
}

# earlier [V]: checks every version but V.  Sets LAST, LAST_V and LAST_DATE (the highest number, its version and
# date), PREVIOUS (release_manifest.py's options) and OFFERED (the packages on offer).  $T/old.asc gets the GPG key
# file of the last uploaded version.
earlier() {
    local n v d l x up="" bad="" wrong="" listed=" "
    LAST=0 LAST_V="" LAST_DATE="" PREVIOUS=() OFFERED=()
    for n in $(numbers); do
        l=$(list "$n")
        read -r x v d <<<"$l"
        [[ $v != "${1:-}" ]] || continue
        [[ $n == $((LAST + 1)) ]] || refuse "$R/signed has number $n, and not $((LAST + 1)): copy what is missing from stick A's folder signed"
        [[ $x == "$n" ]] || refuse "$R/signed/$n holds the list number $x: copy the folder again from stick A"
        listed+="$v " LAST=$n LAST_V=$v LAST_DATE=$d PREVIOUS+=(--previous "$R/signed/$n/latest.json")
        # (Else the next package lists would lose V without a word.)
        [[ -n $(state "$v") || -f $R/$v/from ]] ||
            refuse "$v was signed, and its folder is gone. Was it on the site? Then put its .deb and .rpm files from there in" \
                "$R/$v/files/, and run: release.sh uploaded $v" "Else run: release.sh withdrawn $v"
        ours "$R/signed/$n/latest.json" "$R/signed/$n/latest.json.minisig" || bad+=" $n"
        # DECISION(repo-keeps-all-versions): every uploaded version stays in the package lists. Alternative: the newest
        # few. Default, not asked.
        if [[ $(state "$v") == uploaded ]]; then
            up=$v
            packages_good "$v" "$l"
            for x in $(sed 's/^.*  //' "$T/sums"); do OFFERED+=("$R/$v/files/$x"); done
        fi
    done
    # DECISION(release-ended-first): no new release while an earlier one is neither uploaded nor withdrawn.
    # Alternative: guess. Default, not asked.
    for x in $(find "$R" -mindepth 1 -maxdepth 1 -type d ! -name signed ! -name '*.part' ! -name "${1:-.}" -printf '%f\n' | sort -V); do
        [[ -n $(state "$x") ]] ||
            refuse "$x is neither uploaded nor withdrawn: say which (release.sh uploaded $x, or: release.sh withdrawn $x)" \
                "If its latest.json was never signed, and you give it up: rm -r $R/$x"
        # (Else its number would be used again, and the next package lists would lose it without a word.)
        [[ $listed == *" $x "* ]] || refuse "$x is $(state "$x"), and $R/signed has no list of it: copy what is missing from stick A's folder signed"
    done
    for n in $bad; do
        v=$(version_of "$n")
        if [[ $n == "$LAST" || $(state "$v") == uploaded ]]; then wrong+=" $n"
        else echo "release: warning: neither main nor spare signed $R/signed/$n. $v is withdrawn, so that does no harm." >&2; fi
    done
    [[ -z $wrong ]] || refuse "neither main nor spare of backup/release-keys signed these lists in $R/signed:$wrong" \
        "main was changed? docs/release-keys.md, \"Sign the old releases again\""
    [[ -z $up ]] || dpkg-deb --fsys-tarfile "$R/$up/files/backotter_${up}_amd64.deb" | tar -xO ./usr/share/backotter/backotter-packages.asc >"$T/old.asc"
}

# gpg_keys: $T/keys.gpg and $T/keys.asc get the keys that may sign V.  SIGNERS: their fingerprints.  STRANGE: not
# empty when installed computers know none of them.
# DECISION(gpg-key-change-in-two): a new GPG key takes two releases.  The first holds both keys, and is signed with the
# old one, which installed computers know.  Alternative: at once, and then no computer gets a new version until
# backotter-get install has run there. Default, not asked.
gpg_keys() {
    local k old=(); [[ ! -f $T/old.asc ]] || old=("$T/old.asc")
    for k in gpg asc; do
        (run python3 "$HERE/release_gpg.py" keyring "$KEY" "$T/keys.$k" "${old[@]}") >"$T/signers" 2>"$T/strange" ||
            { k=$?; cat "$T/strange" >&2; exit "$k"; }
    done
    SIGNERS=$(paste -sd ' ' "$T/signers") STRANGE=$(cat "$T/strange")
}
# gpg_good ARG...: gpgv takes it, with those keys alone.
gpg_good() { mkdir -p "$T/empty"; gpgv --homedir "$T/empty" --keyring "$T/keys.gpg" "$@" >/dev/null 2>&1; }
# whole FILE KIND: it begins and ends as gpg wrote it (gpgv passes over text before it, and doesn't miss its last line).
whole() { [[ $(sed -n '1p;$p' "$1" 2>/dev/null) == "-----BEGIN PGP $2-----"$'\n'"-----END PGP SIGNATURE-----" ]]; }

# ---- V's own
get() { sed -n "s/^$1 //p" "$D/from"; }
clean() {
    [[ -z $(git -C "$TOP" status --porcelain) ]] || refuse "$TOP has uncommitted files: use a clean worktree of its own (the first lines of $0)"
}
# gather OUT RPMS: OUT gets the release's files and SHA256SUMS, with the .rpm files of the folder RPMS.
gather() {
    local f n
    mkdir "$1"
    for f in "$D"/made/*.tar "$D"/made/*.deb "$2"/*.rpm; do link "$f" "$1/"; done
    for n in $(get image | cut -d' ' -f1); do link "$D/images/$n" "$1/"; done
    { grep -v '\.rpm$' "$D/made/SHA256SUMS"; (cd "$1" && sha256sum -- *.rpm); get image | awk '{ print $2 "  " $1 }'; } | sort -k 2 >"$1/SHA256SUMS"
}
# manifest FILES DATE OUT
manifest() {
    local a o=("${PREVIOUS[@]}"); [[ $LAST != 0 ]] || o=(--first)
    for a in $(get no_image); do o+=(--no-image "$a"); done
    run python3 "$HERE/release_manifest.py" --version "$V" --date "$2" "${o[@]}" --out "$3" "$1" >/dev/null
}
is_test() { [[ $(get test) != yes ]] || echo "TEST release $V: never sign it with the real keys."; }
# ask PASS WORD FILE...: what the user does next; FILEs come back.
ask() {
    local p=$1 w=$2 at f from=""; shift 2
    at=$(uname -n):${R#"$HOME"/}/$V
    for f; do from+=" /Volumes/T/$p/$f"; done
    is_test
    cat <<END
Release $V is ready for the $w signing (docs/release-keys.md, "Sign a release").
On your usual computer, with stick T in:
  rm -rf /Volumes/T/pass1 /Volumes/T/pass2 && scp -r $at/$p /Volumes/T/
After it:
  scp$from $at/in/
  ssh $(uname -n) $WITH${HERE#"$HOME"/}/release.sh signed $V
END
}

# ---- prepare
prepare() {
    local dir="" of="" no_image="" arm64=yes first=no test=no set=$W/backup-bin
    local a c f l n p s x commit holt rustic rustc="" arches=amd64 me images="" files=()
    while [[ $# -gt 0 ]]; do
        case $1 in
            --images) dir=${2:-}; [[ -d $dir ]] || die "--images DIR: no folder '$dir'"; dir=$(realpath -- "$dir"); shift ;;
            --images-of) of=${2:-}; is_version "$of" || die "--images-of V0: X.Y.Z, not '$of'"; shift ;;
            --no-image) a=${2:-}; [[ $a == amd64 || $a == arm64 ]] || die "--no-image ARCH: amd64 or arm64, not '$a'"; no_image+=" $a"; shift ;;
            --no-arm64) arm64=no ;;
            --first) first=yes ;;
            --test) test=yes ;;
            *) die "unknown: $1" ;;
        esac
        shift
    done
    n=0; [[ -z $dir ]] || n=1; [[ -z $of ]] || n=$((n + 1)); [[ $no_image != *amd64* ]] || n=$((n + 1))
    [[ $n == 1 ]] || die "say one of --images DIR, --images-of V0 and --no-image amd64"
    [[ $arm64 == yes || $no_image != *arm64* ]] || die "--no-arm64 or --no-image arm64, not both"

    # This host's tools.
    [[ $(id -u) != 0 ]] || refuse "not as root: a normal user makes and tests a release"
    x="" p=""
    for a in git:git python3:python3 minisign:minisign gpgv:gpgv dpkg-deb:dpkg rpmbuild:rpm rpm:rpm rpmkeys:rpm rpm2cpio:rpm2cpio cpio:cpio rsync:rsync; do
        command -v "${a%:*}" >/dev/null || { x+=" ${a%:*}"; [[ " $p " == *" ${a#*:} "* ]] || p+=" ${a#*:}"; }
    done
    [[ -z $x ]] || refuse "missing on this host:$x" "Install: sudo apt-get -y install$p"
    # (Rust as build-holt.sh chooses it, never the PATH's: over ssh that is Debian's.)
    # shellcheck source=../testvm/hosts.sh
    [[ ! -f $TOP/testvm/hosts.sh ]] || { . "$TOP/testvm/hosts.sh"; hosts_rust_env; }
    export RUSTUP_TOOLCHAIN=1.95.0 RUSTUP_AUTO_INSTALL=0
    x=$("$HOME/.cargo/bin/cargo" --version 2>/dev/null || true)
    [[ $x == "cargo 1.95.0 "* ]] || refuse "no Rust 1.95.0 in ~/.cargo/bin" "Install: rustup toolchain install 1.95.0 --profile minimal"

    # This checkout.
    clean
    me=$(git -C "$TOP" rev-parse HEAD)
    # DECISION(release-test-mode): --test never works in a checkout with a remote, and nothing else works without one. So
    # a test can't make a real release, and a real one can't skip a check. Alternative: test code of its own. Default, not asked.
    if [[ $test == yes ]]; then
        [[ -z $(git -C "$TOP" remote) ]] || refuse "--test, and $TOP has a remote: testvm/make-test-release.sh makes a copy that has none"
        for x in "$W/releases" "$HOME/backotter-work/releases"; do
            [[ $(realpath -m -- "$R") != "$(realpath -m -- "$x")" ]] || refuse "--test, and $R is the real releases' folder: set BKO_RELEASES to another"
        done
    else
        unset PACKAGE_KEY LICENCES_RUSTIC SOURCE_DATE_EPOCH   # (a test's settings for backup-tarball.sh)
        x=$(git -C "$TOP" config --get remote.origin.url || true)
        [[ $x =~ ^(https://github\.com/|git@github\.com:)mchobbit/backotter(\.git)?$ ]] ||
            refuse "the origin of $TOP is '$x', not mchobbit/backotter on github.com"
        git -C "$TOP" fetch -q origin main || refuse "can't fetch origin's main"
        git -C "$TOP" merge-base --is-ancestor HEAD FETCH_HEAD || refuse "$TOP is at ${me:0:12}, which isn't on origin/main. There: git checkout --detach origin/main"
    fi

    # The programs.  (The lock: no refresh changes them before the packages are made.)
    # shellcheck source=backup-set.sh
    . "$HERE/backup-set.sh"
    [[ -d $set ]] && exec 8<"$set" && flock -s -w 300 8 || refuse "no $set, or a refresh holds it"
    backup_set_check "$set" "$W/holt-bin" "$W/bko-bin" && (cd "$set" && sha256sum -c --quiet --strict SHA256SUMS) >&2 ||
        refuse "$set isn't one round's whole set (above)"
    [[ -d $set/linux-amd64 ]] || refuse "$set has nothing for amd64"
    if [[ $arm64 == yes ]]; then
        [[ -d $set/linux-arm64 ]] || refuse "$set has nothing for arm64: add arm64's programs (stick/img-refresh-backup.sh), or say --no-arm64"
        arches="amd64 arm64"
    fi
    commit=$(cat "$set/linux-amd64/COMMIT") holt=$(cat "$set/linux-amd64/HOLT_COMMIT")
    for a in $arches; do
        x=$(cat "$set/linux-$a/VERSION")
        [[ $x == "$V" ]] || refuse "$set/linux-$a has version $x, not $V"
        x=$(grep '^rustc ' "$set/linux-$a/rustic-commit" || true)
        [[ -n $x ]] && ! grep -vF -e ' -C llvm-args=-unroll-runtime=false' <<<"$x" >&2 ||
            refuse "$a's rustic-bko wasn't built with -unroll-runtime=false (docs/rust-fault-164297.md)"
        x=$(sed -E 's/^rustc ([0-9.]+ \([0-9a-f]+ [0-9-]+\)) .*/\1/' <<<"$x" | sort -u)
        [[ $x =~ ^[0-9.]+\ \([^()]*\)$ && ${rustc:-$x} == "$x" ]] || refuse "rustic-bko was built with more than one Rust, or with an unknown one:" "${rustc:-}" "$x"
        rustc=$x
    done
    rustic=$(backup_set_rustic "$set/linux-amd64/rustic-commit")
    [[ $test == yes ]] || python3 -I -B - "$HERE" "$TOP" "$me" "$commit" "$holt" <<'EOP' || exit 3
import sys
here, top, me, commit, holt = sys.argv[1:]
sys.path.insert(0, here)
import img_round as R
checks = [(commit, me, "bko-backup's commit {} isn't on origin/main, or is newer than this checkout ({})"),
          (holt, commit, "bko-holt's commit {} is neither bko-backup's ({}) nor an ancestor of it")]
checks += [(f, holt, "bko-backup needs {} (" + what + "), which bko-holt's commit {} doesn't have") for f, what in R.BACKUP_HOLT_FLOORS]
for a, b, text in checks:
    x = a == b or R.is_ancestor(a, b, top)
    if x is not True:
        sys.exit("release: " + (f"can't tell whether {a[:12]} is an ancestor of {b[:12]}: {x}" if x else text.format(a[:12], b[:12])))
EOP

    # The keys, and the earlier releases.
    minisign_keys
    [[ -f $KEY ]] || refuse "no $KEY, the GPG key that each package holds (docs/release-keys.md, \"Give the public keys\")"
    [[ ! -e $R/$V ]] || refuse "$R/$V is there already (release.sh show)"
    earlier
    gpg_keys
    # DECISION(release-first-is-said): number 1 only with --first, as an empty folder may also be a lost one.
    # Alternative: an empty folder means the first. Default, not asked.
    if [[ $LAST == 0 ]]; then
        [[ $first == yes ]] || refuse "$R/signed is empty. Is this the very first release? Then say --first. Else copy stick A's folder signed there"
    else
        [[ $first == no ]] || refuse "--first, and $R/signed isn't empty: the last number is $LAST"
        [[ $V != "$LAST_V" && $(printf '%s\n' "$V" "$LAST_V" | sort -V | tail -n 1) == "$V" ]] || refuse "$V isn't higher than $LAST_V, which was signed before"
    fi

    # The images: IMAGES's lines are "NEWNAME SHA256 OLDNAME".
    # DECISION(release-image-version): new images (--images), or an earlier version's under their old names (--images-of);
    # both only with the bko-holt of these programs, as an image must restore what they save. Alternative: also images
    # with an older bko-holt. Default, not asked.
    if [[ -n $dir ]]; then
        [[ -f $dir/PUBLISHED.json ]] || refuse "$dir isn't a set that img-publish.sh made: no PUBLISHED.json"
        [[ -d $dir/linux ]] || refuse "$dir has no image for linux"
        for p in linux freebsd netbsd openbsd dragonfly illumos haiku; do
            [[ -d $dir/$p ]] || continue
            x=.img.xz; [[ $p != linux ]] || x=.img
            f=$(find "$dir/$p" -maxdepth 1 -name "*$x")
            [[ -f $f ]] || refuse "$dir/$p must have one $x file: publish the set again (stick/img-publish.sh)"
            n=$(basename "$f") s=$(sha256sum <"$f") s=${s%% *} c=$(cat "$dir/$p/bko-holt.commit")
            grep -qxF "$s  $n" "$dir/$p/SHA256SUMS" || refuse "$f isn't what its SHA256SUMS says"
            [[ $c == "$holt" ]] || refuse "the image for $p has bko-holt of ${c:0:12}, the programs are of ${holt:0:12}: this release needs new images"
            images+="backotter-live-$p-$V-amd64$x $s $n"$'\n' files+=("$f")
        done
    elif [[ -n $of ]]; then
        [[ $(state "$of") == uploaded ]] || refuse "--images-of $of: $of isn't an uploaded version"
        D=$R/$of; c=$(get holt_commit 2>/dev/null || true)
        [[ $c == "$holt" ]] || refuse "the images of $of have bko-holt of ${c:-an unknown commit}, the programs are of $holt: this release needs new images"
        l=$(list "$(number_of "$of")")
        while read -r s f; do
            n=${f#*/} x="get it from GitHub's release v${f%/*}, and put it there"
            [[ -f $D/files/$n ]] || refuse "$D/files has no $n any more: $x"
            [[ $(sha256sum <"$D/files/$n") == "$s "* ]] || refuse "$D/files/$n isn't what the signed list says: $x"
            images+="$n $s $n"$'\n' files+=("$D/files/$n")
        done < <(grep '/backotter-live-' <<<"$l")
    fi
    [[ $arm64 == no || $no_image == *arm64* || $images == *-arm64.img\ * ]] || refuse "there is no image for arm64: say --no-image arm64, or --no-arm64"

    # From here on V is made.
    PART=$R/$V.part D=$PART
    rm -rf "${PART:?}"; mkdir -p "$D/images" "$D/pass1" "$D/in"
    {
        printf '%s\n' "commit $commit" "holt_commit $holt" "rustic ${rustic% *}" "rustic_core ${rustic#* }" "rustc $rustc" "tools $me" "host $(uname -n)" \
            "dpkg $(dpkg-deb --version | sed -n '1s/.*version \([^ ]*\).*/\1/p')" "rpm $(rpm --version | sed 's/.* //')" "arches $arches" \
            "no_image$no_image" "number $((LAST + 1))" "test $test"
        sed '/./!d; s/^/image /' <<<"$images"
    } >"$D/from"
    for f in "${files[@]}"; do link "$f" "$D/images/${images%% *}"; images=${images#*$'\n'}; done
    [[ $test == yes && $LAST != 0 ]] || unit_tests "$commit" "$set"
    # shellcheck disable=SC2086  # (words)
    BKO_WORK=$W run "$HERE/backup-tarball.sh" --kinds tar,deb,rpm --out "$D/made" $arches
    # (What only the manifest refuses is known before the user signs.)
    gather "$T/try" "$D/made"
    manifest "$T/try" "$(date -u +%FT%TZ)" "$T/latest.json"
    clean; [[ $(git -C "$TOP" rev-parse HEAD) == "$me" ]] || refuse "$TOP went to another commit meanwhile"
    for f in "$D"/made/*.rpm; do run python3 "$HERE/release_gpg.py" header "$f" "$D/pass1/$(basename "$f").header"; done
    (cd "$D/pass1" && sha256sum -- *.header >SHA256SUMS)
    mv "$D" "$R/$V"; PART='' D=$R/$V
    ask_first
}
ask_first() {
    ask pass1 first '*.sig'
    if [[ -n $STRANGE ]]; then
        echo "The GPG key file shares no key with the last uploaded version's: no installed computer will take the new lists by itself (docs/release-keys.md, \"A key is lost or stolen\")."
    elif [[ -f $T/old.asc ]] && ! cmp -s "$KEY" "$T/old.asc"; then
        echo "The GPG key file changed. Sign this release, both times, with the key that installed computers know: $SIGNERS"
    fi
}

# unit_tests COMMIT SET: bko-backup's tests, with the very programs of SET.  (Those that need root skip themselves.)
unit_tests() {
    local u=${T:?}/tests p=$2/linux-amd64 log=$D/tests.log s=0 x
    [[ $(uname -m) != aarch64 ]] || p=$2/linux-arm64
    [[ -d $p ]] || refuse "$2 has no programs for this host ($(uname -m)), which the tests need"
    echo "bko-backup's tests, at ${1:0:12}: this can take half an hour"
    mkdir -p "$u/src" "$u/tmp"
    git -C "$TOP" archive "$1" | tar -C "$u/src" -xf -
    (cd "$u/src/backup" && TMPDIR=$u/tmp CARGO_TARGET_DIR=$u/target CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 \
        BKO_BACKUP_TEST_RUSTIC=$p/rustic-bko BKO_BACKUP_TEST_HOLT=$p/bko-holt \
        "$HOME/.cargo/bin/cargo" test --locked --offline -- --show-output) </dev/null >"$log" 2>&1 || s=$?
    x=$(awk '/^test result: / { p += $4; f += $6; i += $8 } END { print p + 0, "passed,", f + 0, "failed,", i + 0, "ignored" }' "$log")
    if [[ $s != 0 || $x == "0 passed"* || $x != *" 0 failed"* ]]; then
        awk '/^failures:$/ { on = 1 } on && n++ < 60; END { exit !on }' "$log" >&2 || tail -n 30 "$log" >&2
        refuse "bko-backup's tests: $x (exit $s)"
    fi
    ! grep -E 'BKO_BACKUP_TEST_(RUSTIC|HOLT) is not set' "$log" >&2 || refuse "bko-backup's tests ran without the real programs (above)"
    echo "bko-backup's tests: $x"
    rm -rf "${u:?}"
}

# ---- signed
# DECISION(release-one-word-signed): one word after both signings; it looks where V stands. Alternative: two words.
# Default, not asked.
signed() {
    local x
    [[ -f $D/from ]] || refuse "no $D: release.sh prepare $V comes first"
    if [[ ! -d $D/site ]]; then
        clean
        x=$(get tools)
        # (The site's script, which no signature covers, is made from this checkout.)
        [[ $(git -C "$TOP" rev-parse HEAD) == "$x" ]] || refuse "$V was begun at another commit. In $TOP: git checkout --detach $x"
        minisign_keys
        earlier "$V"
        gpg_keys
        [[ -d $D/pass2 ]] || { first_signing; return; }
        [[ -n $(find "$D/in" -name 'latest.json.minisig' -o -name InRelease -o -name 'repomd-*.asc') ]] || { ask_second; return; }
        second_signing
        echo "All four signatures are good: you can shut down the offline PC."
    fi
    is_test
    printf '%s\n' "$V is signed and ready. To a staging site:" "  $WITH$HERE/release.sh stage $V DEST"
}
ask_second() { ask pass2 second latest.json.minisig InRelease '*.asc'; }

first_signing() {
    local f n x date bad=()
    [[ -n $(find "$D/in" -name '*.header.sig') ]] || { ask_first; return; }
    for f in "$D"/pass1/*.header; do
        n=$D/in/$(basename "$f").sig
        if [[ ! -f $n ]]; then bad+=("$n isn't there"); elif ! gpg_good "$n" "$f"; then bad+=("$n isn't a good signature of $f by $SIGNERS"); fi
    done
    [[ ${#bad[@]} == 0 ]] || refuse "${bad[@]}" "Sign pass 1 again (docs/release-keys.md, \"Sign a release\")." "$(ask_first)"
    rm -rf "${D:?}/files" "${D:?}/files.part" "${D:?}/repo" "${D:?}/pass2.part"
    mkdir "$T/rpms" "$T/db"
    HOME=$T rpmkeys --dbpath "$T/db" --import "$T/keys.asc"
    for f in "$D"/made/*.rpm; do
        n=$(basename "$f")
        run python3 "$HERE/release_gpg.py" insert "$f" "$D/in/$n.header.sig" "$T/rpms/$n"
        x=$(HOME=$T rpmkeys --dbpath "$T/db" -Kv "$T/rpms/$n" 2>&1 | sed 1d) || true
        [[ $x == *Header*Signature*": OK"* ]] && ! grep -qv ': OK$' <<<"$x" || refuse "rpm doesn't take the signed $n:" "$x"
        python3 -I - "$f" "$D/pass1/$n.header" "$T/rpms/$n" <<'EOP' || refuse "$n changed in more than its signature"
import sys
old, header, new = (open(p, "rb").read() for p in sys.argv[1:])
sys.exit(not new.endswith(old[old.index(header):]))
EOP
    done
    gather "$D/files.part" "$T/rpms"
    mv "$D/files.part" "$D/files"
    [[ -f $D/date ]] || { date -u +%FT%TZ >"$D/date.part"; mv "$D/date.part" "$D/date"; }
    date=$(cat "$D/date")
    [[ $date > $LAST_DATE ]] || { rm "$D/date"; refuse "this host's clock says $date, and the last signed list is of $LAST_DATE: set the clock"; }
    run python3 "$HERE/release_repo.py" --when "$(date -ud "$date" +%s)" --out "$D/repo" "$D"/files/*.deb "$D"/files/*.rpm "${OFFERED[@]}"
    mkdir "$D/pass2.part"
    cp "$D/repo/deb/dists/stable/Release" "$D/pass2.part/"
    for x in x86_64 aarch64; do cp "$D/repo/rpm/$x/repodata/repomd.xml" "$D/pass2.part/repomd-$x.xml"; done
    manifest "$D/files" "$date" "$D/pass2.part/latest.json"
    (cd "$D/pass2.part" && sha256sum -- * >"$T/sums" && cp "$T/sums" SHA256SUMS)
    mv "$D/pass2.part" "$D/pass2"
    ask_second
}

second_signing() {
    local p=$D/pass2 i=$D/in s=$D/site.part n f x k bad=()
    n=$(get number)
    ours "$p/latest.json" "$i/latest.json.minisig" || bad+=("$i/latest.json.minisig (by main or spare)")
    whole "$i/InRelease" "SIGNED MESSAGE" && gpg_good --output "$T/text" "$i/InRelease" && cmp -s "$T/text" "$p/Release" || bad+=("$i/InRelease (by $SIGNERS, of $p/Release)")
    for x in x86_64 aarch64; do
        whole "$i/repomd-$x.xml.asc" SIGNATURE && gpg_good "$i/repomd-$x.xml.asc" "$p/repomd-$x.xml" || bad+=("$i/repomd-$x.xml.asc (by $SIGNERS)")
    done
    [[ ${#bad[@]} == 0 ]] || refuse "missing, or not a good signature:" "${bad[@]}" \
        "Don't sign again: all four are on stick A, in signed/$n. Copy them to T (docs/release-keys.md, \"Sign a release\", step 12)."

    # (Before the site: a version whose files changed can then be withdrawn.)
    if [[ -e $R/signed/$n ]]; then
        cmp -s "$p/latest.json" "$R/signed/$n/latest.json" || refuse "$R/signed/$n holds another list than $V's"
    else
        k=$R/signed/$n.part
        rm -rf "${k:?}"; mkdir "$k"
        cp "$p/latest.json" "$i/latest.json.minisig" "$k/"
        mv "$k" "$R/signed/$n"
    fi

    rm -rf "${s:?}"; mkdir -p "$s/key" "$s/release"
    cp -al "$D/repo/deb" "$D/repo/rpm" "$s/"
    rm "$s/deb/dists/stable/Release"
    cp "$i/InRelease" "$s/deb/dists/stable/"
    for x in x86_64 aarch64; do cp "$i/repomd-$x.xml.asc" "$s/rpm/$x/repodata/repomd.xml.asc"; done
    cp "$HERE/backotter.sources" "$s/deb/"; cp "$HERE/backotter.repo" "$s/rpm/"
    cp "$KEY" "$s/key/"
    for x in "main $MAIN" "spare $SPARE"; do echo "untrusted comment: BackOtter's public key ${x% *}"$'\n'"${x#* }" >"$s/key/backotter-${x% *}.pub"; done
    list "$p/latest.json" | sed 1d >"$T/sums"
    while read -r x f; do mkdir -p "$s/release/${f%/*}"; link "$D/files/${f#*/}" "$s/release/$f"; done <"$T/sums"
    run python3 "$HERE/release_script.py" --manifest "$p/latest.json" --out "$s/sh" >/dev/null
    cp "$D/files/SHA256SUMS" "$s/sh" "$s/release/$V/"
    for x in "$s/release" "$s/release/$V"; do cp "$p/latest.json" "$i/latest.json.minisig" "$x/"; done
    site_good "$s"
    mv "$s" "$D/site"
}

# site_good SITE: the files of V's site still have the sums that were signed.  (An uploaded version's images may be gone.)
site_good() {
    local a x f
    {
        list "$1/release/$V/latest.json" | sed '1d; s|  |  release/|'
        sed -En 's|^ ([0-9a-f]{64}) +[0-9]+ |\1  deb/dists/stable/|p' "$1/deb/dists/stable/InRelease"
        (cd "$1" && find deb -path '*/by-hash/SHA256/*' -printf '%f  %p\n')
        awk '$1 == "Filename:" { f = $2 } $1 == "SHA256:" { print $2 "  deb/" f }' "$1"/deb/dists/stable/main/binary-*/Packages
        for a in x86_64 aarch64; do
            sed -En 's|.*<checksum [^>]*>([0-9a-f]{64})<.*|\1|p; s|.*<location href="([^"]*)".*|\1|p' "$1/rpm/$a/repodata"/{repomd,*-primary}.xml |
                paste -d ' ' - - | sed "s| |  rpm/$a/|"
        done
    } >"$T/all"
    while read -r x f; do
        [[ $f == */backotter-live-* && ! -e $1/$f && $(state "$V") == uploaded ]] || echo "$x  $f"
    done <"$T/all" >"$T/sums"
    (cd "$1" && sha256sum -c --quiet --strict "$T/sums") >&2 ||
        refuse "$1 isn't what was signed any more (above)." "Put the right files there. If you haven't got them: release.sh withdrawn $V, and make a new version"
}

# ---- after it
# date_of INRELEASE, in seconds
date_of() { date -d "$(sed -n 's/^Date: //p' "$1")" +%s; }
# stage DEST: V's site to DEST, in the order of an upload: no list names a file that isn't there yet.
stage() {
    local to=$1 x r first rounds v=release/$V in=deb/dists/stable/InRelease
    [[ $to != *:* ]] || die "DEST is a folder on this host: copy it to another one with rsync"
    [[ -d $D/site ]] || refuse "$V has no site yet (release.sh show)"
    [[ $(state "$V") != withdrawn ]] || refuse "$V is withdrawn"
    if [[ -e $to/release/latest.json ]]; then
        x=$(list "$to/release/latest.json") x=${x%% *}
        [[ $x -le $(get number) ]] || refuse "$to has release number $x, and $V is number $(get number): an older site would turn computers back"
    fi
    # (A stage that was killed: InRelease is sent long before latest.json.)
    [[ ! -e $to/$in || $(date_of "$to/$in") -le $(date_of "$D/site/$in") ]] ||
        refuse "$to has the package lists of a later release than $V: an older site would turn computers back"
    site_good "$D/site"
    # Each of these is sent by itself, after all the rest.  Between repomd.xml.asc and repomd.xml a client may say "bad
    # signature"; it tries again later.
    rounds=("key/backotter-packages.asc key/backotter-main.pub key/backotter-spare.pub deb/backotter.sources rpm/backotter.repo deb/dists/stable/main/binary-amd64/Packages deb/dists/stable/main/binary-arm64/Packages"
        "$in"
        rpm/x86_64/repodata/repomd.xml.asc rpm/x86_64/repodata/repomd.xml rpm/aarch64/repodata/repomd.xml.asc rpm/aarch64/repodata/repomd.xml
        "$v/latest.json.minisig" "$v/latest.json" "$v/sh" release/latest.json.minisig release/latest.json sh)
    first=$(cd "$D/site" && find . -type f -printf '%P\n' | sort | grep -vxF -f <(tr ' ' '\n' <<<"${rounds[*]}"))
    mkdir -p "$to"
    x=$(rsync -rcn --existing --out-format=%n --files-from=- "$D/site/" "$to/" <<<"$first" | sed '/\/$/d')
    [[ -z $x ]] || refuse "a published file never changes, and these have other bytes in $to:" "$x"
    for r in "$first" "${rounds[@]}"; do tr ' ' '\n' <<<"$r" | rsync -rt --files-from=- "$D/site/" "$to/"; done
    echo "$V is in $to"
}

uploaded() {
    local n l
    n=$(number_of "$V")
    [[ -n $n ]] || refuse "$R/signed has no list of $V: release.sh signed $V comes first"
    [[ $(state "$V") != withdrawn ]] || refuse "$V is withdrawn, and stays so: make a new version"
    minisign_keys
    ours "$R/signed/$n/latest.json" "$R/signed/$n/latest.json.minisig" || refuse "neither main nor spare signed $R/signed/$n/latest.json"
    [[ -d $D/files ]] || refuse "no $D/files: put the .deb and .rpm files of $V from the site there"
    l=$(list "$n"); packages_good "$V" "$l"
    set_state uploaded
    echo "$V is uploaded: its packages stay in the lists of every later release."
}

withdrawn() {
    local was x; was=$(state "$V")
    [[ -n $(number_of "$V") ]] || refuse "$R/signed has no list of $V" "If you never signed its latest.json: rm -r $D" \
        "If you did: release.sh signed $V, then this."
    for x in "$R"/*/pass2; do
        x=$(basename "${x%/pass2}")
        [[ $was != uploaded || ! -d $R/$x/pass2 || $x == "$V" || -n $(state "$x") ]] ||
            refuse "$x's package lists already have $V." "If you never signed its latest.json: rm -r $R/$x, then this, and prepare $x again." \
                "If you did: release.sh signed $x, release.sh withdrawn $x, then this, and make a new version."
    done
    set_state withdrawn
    echo "$V is withdrawn: the next release's lists leave it out."
    [[ $was != uploaded ]] || echo "$V is still offered, and automatic updates still install it, until the next release is on the site. Make that one now;" \
        "--images-of saves the image round. Don't delete $V's files from the site: system updates would fail."
}

# renewed DIR (docs/release-keys.md, "Sign the old releases again").
renewed() {
    local dir=$1 s n v f to last="" ns="" site=""
    minisign_keys
    for s in "$dir"/*/latest.json.minisig; do
        n=$(basename "$(dirname "$s")")
        [[ -f $s && -f $R/signed/$n/latest.json ]] || refuse "$dir must hold N/latest.json.minisig, with each N a number in $R/signed"
        ours "$R/signed/$n/latest.json" "$s" || refuse "$s isn't a signature of $R/signed/$n/latest.json by main or spare"
        ns+="$n"$'\n'
    done
    for n in $(numbers); do v=$(version_of "$n"); [[ $(state "$v") != uploaded ]] || last=$v; done
    for n in $(sort -n <<<"$ns"); do
        s=$dir/$n/latest.json.minisig v=$(version_of "$n")
        for to in "$R/signed/$n" "$R/$v/site/release/$v" "$R/$v/site/release"; do
            [[ ! -d $to ]] || { cp "$s" "$to/new.part"; mv "$to/new.part" "$to/latest.json.minisig"; }
        done
        echo "$n ($v): renewed"
        [[ $(state "$v") != uploaded ]] || site+="  release/$v/latest.json.minisig, by $s"$'\n'
        [[ $v != "$last" ]] || site+="  release/latest.json.minisig, by $s"$'\n'
    done
    [[ -z $site ]] || printf 'Now replace these files of the site:\n%s' "$site"
}

show() {
    local v n d where next vs
    vs=$(for n in $(numbers); do version_of "$n"; done; find "$R" -mindepth 2 -maxdepth 2 -name from ! -path '*.part/*' -printf '%h\n' | sed 's|.*/||')
    for v in $(sort -uV <<<"$vs"); do
        D=$R/$v next="" d=-
        n=$(number_of "$v")
        if [[ -n $n ]]; then d=$(list "$n" | sed -n '1s/.* //p'); else n=$(get number); fi
        case $(state "$v") in
            uploaded) where="on the site" ;;
            withdrawn) where=withdrawn ;;
            *)
                if [[ -d $D/site ]]; then where="signed and ready" next="release.sh stage $v DEST. Once it is on the site: release.sh uploaded $v"
                elif [[ -d $D/pass2 ]]; then where="waits for the second signing" next="release.sh signed $v"
                elif [[ -f $D/from ]]; then where="waits for the first signing" next="release.sh signed $v"
                else where="signed, and its folder is gone" next="release.sh uploaded $v, or: release.sh withdrawn $v"; fi ;;
        esac
        echo "$v: number $n, $d, $where${next:+. Next: $next}"
    done
}

WORD=${1:-} V=${2:-}
case $WORD in
    prepare) ;;
    signed | uploaded | withdrawn) [[ $# == 2 ]] || die "$WORD V" ;;
    stage) [[ $# == 3 ]] || die "stage V DEST" ;;
    renewed) [[ $# == 2 && -d $V ]] || die "renewed DIR" ;;
    show) [[ $# == 1 ]] || die "show, and nothing more" ;;
    *) die "say one of: prepare, signed, stage, uploaded, withdrawn, renewed, show (the first lines of $0)" ;;
esac
[[ $WORD == renewed || $WORD == show ]] || is_version "$V" || die "V: X.Y.Z, not '$V'"
D=$R/$V
mkdir -p "$R/signed"
if [[ $WORD != show ]]; then
    command -v flock >/dev/null || refuse "missing on this host: flock" "Install: sudo apt-get -y install util-linux"
    exec 9>"$R/.lock"
    flock -n 9 || refuse "another release.sh works in $R"
fi
[[ -n ${TMPDIR:-} && -d $TMPDIR ]] || TMPDIR=$([[ -d /mnt/bko-ram ]] && echo /mnt/bko-ram || echo /tmp)
T=$(mktemp -d "$TMPDIR/release.XXXXXX")
case $WORD in
    prepare) prepare "${@:3}" ;;
    stage) stage "$3" ;;
    renewed) renewed "$2" ;;
    *) "$WORD" ;;
esac
