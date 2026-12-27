#!/usr/bin/env bash
# Promote the shared binary sets of ~/backotter-work, bko-bin, cmp-bin,
# holt-bin, rescue-bin and backup-bin, from a build host to the other KVM test hosts, each file checked
# there by its sha256.  Run it here, on the Mac, by hand: it changes the sets
# that every host's images (img-one.sh), comparisons (cmp-run.sh) and tests
# take, so no test run starts it.
#
# Usage: promote-bins.sh [--dry-run] [--delete] [--from HOST] [--sets LIST] HOST... | all
#
# HOST: a host of testvm/hosts.json (all: every enabled amd64 host but the
# source).  An arm64 host (hosts.json's arch: bigfoot), named, gets only each
# set's arm64 directories (*-arm64/: linux-arm64/, docs/design/arm64.md A2,
# each with its own SHA256SUMS, backup-bin's too), never an amd64 binary; a set with none
# (cmp-bin) is left alone there, and said.  An amd64 host gets each set
# whole, as ever.
# --from: the source, any enabled amd64 host with the build role, of either
# class, whose sets check there (below).  Every build host ends a round with
# the whole bin (stick/build-round.sh's distribution), and once images are
# dealt over the farm they are built on any build host, so a small one serves
# as well as a big one (docs/design/img-speed.md F20; until 2026-11-27 it had
# to be big).  The default is still the table's first build host (chopin):
# a default that moved would promote another host's older set, so name the
# host whose sets are the ones to spread.
# --sets: comma-separated, of bko-bin cmp-bin holt-bin rescue-bin backup-bin
# (default all five).
#
# rescue-bin is bko-rescue's set (stick/img-refresh-rescue.sh writes it,
# PLATFORM/bko-rescue and PLATFORM/COMMIT for eight platforms, linux-arm64
# among them, and one SHA256SUMS at its top; docs/design/rescue-tui.md, RT9),
# read by the images as holt-bin is, so it goes as holt-bin does (the image
# locks, the round's refusal).  Two more checks before it goes: a source with
# no PLATFORM/bko-rescue (no rescue-bin, or an empty one) promotes nothing
# and, when --sets names rescue-bin, FAILS the set (every image carries
# bko-rescue since 2026-12-14: fill the source's rescue-bin first,
# stick/img-refresh-rescue.sh; the other sets still go).  With no --sets it
# says so (rescue-bin: NOT PROMOTED) and isn't a failure: a routine bko-bin or
# holt-bin promotion's exit status speaks for those, and the image builds and
# the round refuse a platform without bko-rescue anyway.  And a source whose
# SHA256SUMS is missing (a refresh cut short) or lacks a line for one of its
# PLATFORM/bko-rescue is promoted nowhere: an unsealed set would pass the
# sha256 checks and be refused by the next image round.
#
# holt-bin's linux/ and linux-arm64/ hold bko-mondo beside bko-holt, of the
# same commit (stick/img-refresh-holt.sh; the Linux image carries both).  A
# source whose bko-mondo has no line in SHA256SUMS, or whose record of the two,
# holt-mondo, isn't of that folder's COMMIT, bko-holt and bko-mondo, is
# promoted nowhere.  A folder with no bko-mondo (from before it, or
# linux-arm64/ not refreshed since): it goes, the folder and the image that
# can't be built from it are named, and a target's bko-mondo in that folder is
# removed (--delete or not), so that none is left beside another commit's
# bko-holt.
#
# backup-bin is bko-backup's bundle (stick/img-refresh-backup.sh writes it,
# linux-amd64/ and linux-arm64/, each bko-backup, bko-holt and rustic-bko,
# and one SHA256SUMS at its top; docs/design/bko-backup.md, BB13).  No image
# build reads it, so it takes no images/.lock-PLATFORM, but the round's plan
# checks it, so a round that holds a host refuses it there as it does the
# images' sets.  A source with none promotes nothing (said; a failure only
# when --sets names it).  One that isn't one round's sealed bundle is
# promoted nowhere, by stick/backup-set.sh's backup_set_check: no SHA256SUMS,
# or not exactly the three of each linux-ARCH/, or no COMMIT, HOLT_COMMIT,
# rustic-commit or VERSION; two architectures of different commits; or a
# bko-holt or rustic-bko that isn't the one in the source's own holt-bin or
# bko-bin, or that they no longer have.  A set with one architecture alone
# goes, and is said.  Promote it with or after those two, never before them.
#
# For each set: on the source, every SHA256SUMS in the set must check
# (sha256sum -c), and a manifest of every file's sha256 (and every symlink's
# target) is made: what the copies are checked by (cmp-bin has no SHA256SUMS
# of its own).  A host whose files already match it is left alone.  Else the
# set goes to HOST:~/backotter-work/.promote-SET.PID by rsync, host to host,
# else through this Mac when the source can't reach the host; it is checked
# there against the manifest; then, holding images/.lock-PLATFORM for each
# PLATFORM/ the set has (img-one.sh's lock: no image build reads a half
# promoted set; one that is held refuses that host's set), it is copied into
# place with rsync --delay-updates (every changed file renamed in at the
# end), and checked again.  While an image round holds a host
# (images/.round.lock there, img-speed.md C10, D16: stick/img-round.sh run,
# from its facts to the end of its fan-out), its bko-bin, holt-bin and rescue-bin are
# refused and left as they were, said with the round's name: a set that moved
# between two of the round's units would mix its images' binaries.  The
# install holds a shared flock on that file, so no round starts meanwhile;
# cmp-bin is not the images' and goes as ever.  The source's files go as they are, BUILD-INFO and
# SHA256SUMS included, so every host ends with the same SHA256SUMS.  Files a
# host has that the source doesn't stay, and are counted, unless --delete
# removes them.  The bko-bin that a host had is kept there as
# bko-bin.prev-YYYYMMDD, the first one of a day (stick/bko-bin-install.sh does
# the same on the source).  --dry-run reads only: per host and set, what would be copied
# and what is extra.  BKO_WORK_REMOTE names the hosts' directory instead
# (relative to the login's home; default backotter-work).
#
# bko-bin's netbsd/restic-bko must embed a Go with golang/go#80285's NetBSD
# AVX fix (testvm/go-netbsd-fix.sh: go1.26.8 or newer on 1.26, go1.27.0 or
# newer; go version FILE on the source, else its restic-commit's "go version"
# line): one built by go1.25.10 (rel6 to rel11) stores wrong bytes on NetBSD
# that restic check --read-data passes (t2s-20261115T1944-05fb).  Without it
# the set is promoted nowhere; BKO_ALLOW_FIXLESS_GO=1 promotes it anyway, with
# a WARNING.
#
# Exit 0; 1 when a host's set failed (the others still go); 2 bad usage.
#
# Needs: bash 3.2 or newer, ssh, rsync and python3 (testvm/hosts.sh) here;
# on the hosts bash, rsync, sha256sum, flock, find, sort, xargs, readlink.

set -uo pipefail

here=$(cd "$(dirname "$0")" && pwd)
W=${BKO_WORK_REMOTE:-backotter-work}
ALL_SETS="bko-bin cmp-bin holt-bin rescue-bin backup-bin"
PLATFORMS="linux linux-arm64 freebsd netbsd openbsd dragonfly illumos haiku"
die() { echo "promote-bins: $*" >&2; exit 2; }
log() { echo "$(date '+%H:%M:%S') $*"; }
usage() { sed -n '8p' "$0" | sed 's/^# //' >&2; exit 2; }
# shellcheck source=hosts.sh
. "$here/hosts.sh"
# shellcheck source=go-netbsd-fix.sh
. "$here/go-netbsd-fix.sh"

dry=no del=no from="" sets=$ALL_SETS named=no
while [[ $# -gt 0 ]]; do
    case $1 in
        --dry-run) dry=yes ;;
        --delete) del=yes ;;
        --from) from=${2:-}; shift ;;
        --sets) sets=$(echo "${2:-}" | tr ',' ' ') named=yes; shift ;;
        -h|--help) usage ;;
        -*) die "unknown option $1" ;;
        *) break ;;
    esac
    shift
done
[[ $# -gt 0 ]] || usage
[[ $W =~ ^[A-Za-z0-9._/-]+$ && $W != /* ]] || die "BKO_WORK_REMOTE: a path relative to the home, not '$W'"
for s in $sets; do [[ " $ALL_SETS " == *" $s "* ]] || die "--sets: of $ALL_SETS, not '$s'"; done
[[ -n ${sets// /} ]] || die "--sets: of $ALL_SETS"

# The source is an amd64 build host, of either class (F20): each holds the
# whole round's bin, and its sets are checked below before anything goes.
builders=" $(hosts_names --role build --arch amd64 | tr '\n' ' ')" ||
    die "no build hosts from testvm/hosts.json"
[[ -n ${builders// /} ]] || die "no enabled amd64 host has the build role in testvm/hosts.json"
[[ -n $from ]] || from=$(echo $builders | cut -d' ' -f1)
[[ $builders == *" $from "* ]] ||
    die "--from $from: not an amd64 build host in testvm/hosts.json (build hosts:${builders% })"
src=$(hosts_get "$from" ssh) || die "--from $from: no ssh in testvm/hosts.json"

targets=""
if [[ $# -eq 1 && $1 == all ]]; then
    for h in $(hosts_names --arch amd64); do [[ $h == "$from" ]] || targets+=" $h"; done
else
    for h; do
        [[ $h == "$from" ]] && die "$h is the source (--from)"
        hosts_get "$h" ssh >/dev/null || die "no such enabled host $h ($(hosts_phrase))"
        a=$(hosts_arch "$h") && [[ $a == amd64 || $a == arm64 ]] || die "$h is an ${a:-unknown} host (testvm/hosts.json's arch)"
        [[ " $targets " == *" $h "* ]] || targets+=" $h"
    done
fi
targets=${targets# }
[[ -n $targets ]] || die "no host to promote to"

# What a whole backup-bin is: this checkout's rule, not the host's copy of it.
SETLIB=$(cat "$here/../stick/backup-set.sh") || die "no $here/../stick/backup-set.sh"

# The hosts' side: a script on ssh's stdin, OP W ARGS... as bash -s's arguments
# (M: a manifest, for verify).  Every path is relative to ~/W.
read -r -d '' REMOTE <<'EOF' || true
set -u
op=$1 W=$2; shift 2
cd && cd "$W" 2>/dev/null || { echo "no ~/$W" >&2; exit 3; }
sums() {  # DIR: its manifest, "SHA256  ./PATH" and "link  ./PATH -> TARGET" lines
    [ -d "$1" ] || { echo "no ~/$W/$1" >&2; return 3; }
    (cd "$1" && find . -name '.~tmp~' -prune -o -type f -print0 | LC_ALL=C sort -z | xargs -0 -r sha256sum &&
        find . -name '.~tmp~' -prune -o -type l -print | LC_ALL=C sort |
        while IFS= read -r l; do printf 'link  %s -> %s\n' "$l" "$(readlink "$l")"; done)
}
selfcheck() {  # DIR: every SHA256SUMS in it checks
    [ -d "$1" ] || { echo "no ~/$W/$1" >&2; return 3; }
    find "$1/" -name '.~tmp~' -prune -o -type f -name SHA256SUMS -print | {
        bad=0
        while IFS= read -r f; do
            (cd "$(dirname "$f")" && sha256sum -c --quiet --strict SHA256SUMS) || { echo "$f doesn't check" >&2; bad=1; }
        done
        exit $bad
    }
}
verify() {  # DIR: its files are M's
    local files links l p t bad=0
    [ -d "$1" ] || { echo "no ~/$W/$1" >&2; return 3; }
    files=$(printf '%s\n' "$M" | grep -v '^link  ')
    links=$(printf '%s\n' "$M" | grep '^link  ')
    if [ -n "$files" ]; then
        printf '%s\n' "$files" | (cd "$1" && sha256sum -c --quiet --strict -) || bad=1
    fi
    if [ -n "$links" ]; then
        while IFS= read -r l; do
            l=${l#link  }; p=${l%% -> *}; t=${l#* -> }
            [ "$(readlink "$1/$p")" = "$t" ] || { echo "$1/$p: not a link to $t" >&2; bad=1; }
        done <<LINKS
$links
LINKS
    fi
    return $bad
}
round_free() {  # SET [FD]: 0 unless an image round holds this host and SET is one its images read
    case $1 in bko-bin|holt-bin|rescue-bin|backup-bin) ;; *) return 0 ;; esac
    [ -d images ] || return 0
    eval "exec ${2:-3}>>images/.round.lock" || return 0
    flock -n -s "${2:-3}" && return 0
    echo "image round $(head -n 1 images/.round.lock 2>/dev/null | cut -c1-120) holds this host (images/.round.lock): $1 left as it was; promote once the round has ended" >&2
    return 5
}
sealed() {  # SET: 4 when it has no PLATFORM/bko-rescue; else 0 when its SHA256SUMS has a line for each
    local n f bad=0
    [ -d "$1" ] || return 4
    n=$(cd "$1" && find . -mindepth 2 -maxdepth 2 -type f -name bko-rescue | wc -l)
    [ "$n" -gt 0 ] || return 4
    [ -f "$1/SHA256SUMS" ] || { echo "$1 has $((n)) bko-rescue and no SHA256SUMS (a refresh cut short: rerun stick/img-refresh-rescue.sh)" >&2; return 1; }
    for f in $(cd "$1" && find . -mindepth 2 -maxdepth 2 -type f -name bko-rescue | sed 's|^\./||' | LC_ALL=C sort); do
        awk -v f="$f" '{ n = $2; sub(/^\*/, "", n) } n == f { ok = 1 } END { exit !ok }' "$1/SHA256SUMS" ||
            { echo "$1/$f has no line in $1/SHA256SUMS (rerun stick/img-refresh-rescue.sh)" >&2; bad=1; }
    done
    return $bad
}
paired() {  # SET: 4 when a linux*/bko-holt of it has no bko-mondo (stdout: each such folder); 1 when a bko-mondo isn't sealed with its bko-holt and COMMIT
    local p f c s n bad=0 none=0
    for p in linux linux-arm64; do
        f=$1/$p/bko-mondo
        if [ ! -f "$f" ]; then [ ! -f "$1/$p/bko-holt" ] || { echo "$p"; none=4; }; continue; fi
        c=$(head -n 1 "$1/$p/COMMIT" 2>/dev/null)
        [ -n "$c" ] && [ "$(head -n 1 "$1/$p/holt-mondo" 2>/dev/null)" = "commit $c" ] ||
            { echo "$1/$p/holt-mondo is missing, or isn't of $1/$p/COMMIT's commit, ${c:-none} (rerun stick/img-refresh-holt.sh)" >&2; bad=1; }
        for n in bko-holt bko-mondo; do
            s=$(sha256sum "$1/$p/$n" 2>/dev/null | cut -d' ' -f1)
            grep -qxF "$s  /usr/local/bin/$n" "$1/$p/holt-mondo" 2>/dev/null ||
                { echo "$1/$p/$n isn't the one in the record $1/$p/holt-mondo (rerun stick/img-refresh-holt.sh)" >&2; bad=1; }
        done
        awk -v s="$s" -v n="$p/bko-mondo" '$1 == s && $2 == n { ok = 1 } END { exit !ok }' "$1/SHA256SUMS" 2>/dev/null ||
            { echo "$f has no line in $1/SHA256SUMS (rerun stick/img-refresh-holt.sh)" >&2; bad=1; }
    done
    [ $bad = 0 ] || return 1
    return $none
}
install_set() {  # SET STAGE DELETE: STAGE's files into SET, under the image builds' locks
    local set_=$1 stage=$2 n=4 p
    case $stage in .promote-*) ;; *) echo "bad stage $stage" >&2; return 2 ;; esac
    [ -d "$stage" ] || { echo "no ~/$W/$stage" >&2; return 3; }
    round_free "$set_" 3 || return 5   # (fd 3 held to the end: no round starts under the copy)
    if [ -d images ] && [ "$set_" != backup-bin ]; then   # (no image build reads backup-bin)
        for p in $PLATFORMS; do
            [ -d "$stage/$p" ] || [ -d "$set_/$p" ] || continue
            eval "exec $n>images/.lock-$p" && flock -n $n ||
                { echo "images/.lock-$p is held (an image build of $p is under way): $set_ left as it was" >&2; return 4; }
            n=$((n + 1))
        done
    fi
    if [ "$set_" = holt-bin ]; then   # (no other commit's bko-mondo beside the new bko-holt)
        for p in linux linux-arm64; do
            [ -f "$stage/$p/bko-holt" ] && [ ! -f "$stage/$p/bko-mondo" ] || continue
            rm -f "$set_/$p/bko-mondo" "$set_/$p/holt-mondo" || return 1
        done
    fi
    # DECISION(bko-bin-prev): keep the set that a promotion replaces, on every host. Alternative: only Chopin has one. User, 2026-12-27.
    if [ "$set_" = bko-bin ] && [ -d bko-bin ]; then
        p=bko-bin.prev-$(date +%Y%m%d)
        # (under another name until it is whole; cp shares the blocks where it can)
        [ -e "$p" ] || { cp -a bko-bin "$p.part.$$" && mv "$p.part.$$" "$p"; } ||
            { rm -rf "$p.part.$$"; echo "bko-bin not copied to $p: left as it was" >&2; return 6; }
    fi
    mkdir -p "$set_/" &&
        rsync -rlp --checksum --delay-updates $([ "$3" = yes ] && echo --delete-after) "$stage/" "$set_/" &&
        rm -rf "$stage"
}
case $op in
    sums) sums "$1" ;;
    selfcheck) selfcheck "$1" ;;
    sealed) sealed "$1" ;;
    paired) paired "$1" ;;
    bundled) backup_set_check "$1" holt-bin bko-bin ;;   # (stick/backup-set.sh, sent before this)
    verify) verify "$1" ;;
    stage) case $1 in .promote-*) rm -rf "$1" && mkdir -p "$1" ;; *) exit 2 ;; esac ;;
    drop) case $1 in .promote-*) rm -rf "$1" ;; *) exit 2 ;; esac ;;
    install) install_set "$1" "$2" "$3" ;;
    round) round_free "$1" ;;
    *) echo "no such op $op" >&2; exit 2 ;;
esac
EOF

# HOST OP ARGS... [-- MANIFEST]: the hosts' side of OP on HOST (an ssh destination).
remote() {
    local h=$1 op=$2 m="" a=()
    shift 2
    while [[ $# -gt 0 ]]; do
        if [[ $1 == -- ]]; then m=$2; break; fi
        a+=("$1"); shift
    done
    {
        printf 'PLATFORMS="%s"\n' "$PLATFORMS"
        printf "IFS= read -r -d '' M <<'BKO_MANIFEST_END' || true\n%s\nBKO_MANIFEST_END\n" "$m"
        printf '%s\n' "$SETLIB" "$REMOTE"
    } | ssh -o BatchMode=yes -o ServerAliveInterval=60 "$h" "bash -s -- $op $W ${a[*]+${a[*]}}"
}
paths() { sed -E 's/^link  //; s/^[0-9a-f]{64}  //; s/ -> .*$//'; }
# A manifest's lines of the arm64 directories (./*-arm64/...): an arm64 host's share.
arm_only() { grep -E '^(link  |[0-9a-f]{64}  )\./[^/]+-arm64/' || true; }
# The top directories of a manifest's paths, one a line.
top_dirs() { paths | sed -E 's|^\./([^/]+)/.*$|\1|' | LC_ALL=C sort -u; }
some() {  # the first lines of stdin, on one line
    awk -v n="${1:-8}" 'NR <= n { printf "%s%s", (NR > 1 ? ", " : ""), $0 } END { if (NR > n) printf ", ... (%d in all)", NR }'
}

dssh="ssh -o BatchMode=yes -o ConnectTimeout=8"
tmp=""
cleanup() { [[ -z $tmp ]] || rm -rf "$tmp"; }
trap cleanup EXIT
failed=""
log "promoting ${sets// /, } from $from ($src:$W) to $targets$([[ $dry == yes ]] && echo " (dry run: nothing is written)")"
for set in $sets; do
    if [[ $set == rescue-bin ]]; then
        remote "$src" sealed "$set"
        rc=$?
        case $rc in
            0) ;;
            4) why="none on $from (no PLATFORM/bko-rescue in $from:$W/$set), and every image carries bko-rescue: fill it there first (stick/img-refresh-rescue.sh COMMIT, from build-holt.sh's HOLT_CRATE=rescue builds): promoted nowhere"
               if [[ $named == yes ]]; then
                   log "$set: FAILED: $why"
                   failed+=" $set@$from"
               else
                   log "$set: NOT PROMOTED: $why (not a failure without --sets; --sets rescue-bin fails on it)"
               fi
               continue ;;
            *) log "$set: FAILED: $from:$W/$set isn't sealed (its SHA256SUMS is missing or lacks a bko-rescue; exit $rc): promoted nowhere"
               failed+=" $set@$from"
               continue ;;
        esac
    fi
    if [[ $set == holt-bin ]]; then
        bare=$(remote "$src" paired "$set")
        case $? in
            0) ;;
            4) for p in $bare; do
                   case $p in
                       linux) no="no amd64 Linux image can be built from it" ;;
                       *) no="no arm64 Linux image can be built by hand from it (the amd64 image doesn't use it)" ;;
                   esac
                   log "$set: note: $from:$W/$set/$p has no bko-mondo, so $no (stick/img-refresh-holt.sh COMMIT CODE $p puts one there); a target's $p/bko-mondo is removed"
               done ;;
            *) log "$set: FAILED: $from:$W/$set's bko-mondo doesn't go with its bko-holt (above): promoted nowhere"
               failed+=" $set@$from"
               continue ;;
        esac
    fi
    if [[ $set == backup-bin ]]; then
        remote "$src" bundled "$set"
        rc=$?
        case $rc in
            0) ;;
            4) why="none on $from (no linux-ARCH/ in $from:$W/$set): stick/img-refresh-backup.sh COMMIT writes it"
               if [[ $named == yes ]]; then
                   log "$set: FAILED: $why"
                   failed+=" $set@$from"
               else
                   log "$set: NOT PROMOTED: $why (not a failure without --sets)"
               fi
               continue ;;
            *) log "$set: FAILED: $from:$W/$set isn't one round's sealed bundle (above; exit $rc): promoted nowhere"
               failed+=" $set@$from"
               continue ;;
        esac
    fi
    if ! remote "$src" selfcheck "$set"; then
        log "$set: FAILED: a SHA256SUMS in $from:$W/$set doesn't check (or it has no $set): promoted nowhere"
        failed+=" $set@$from"
        continue
    fi
    if [[ $set == bko-bin ]]; then
        # The Go netbsd's restic-bko embeds ("none" when the set has none).
        # shellcheck disable=SC2016,SC2029  # $HOME and go expand there, W here
        gv=$(ssh -o BatchMode=yes -o ConnectTimeout=20 "$src" 'b=$HOME/'"$W"'/bko-bin/netbsd
            [ -f "$b/restic-bko" ] || { echo none; exit 0; }
            go=$(command -v go 2>/dev/null) || go=$(ls -d "$HOME"/sdk/go*/bin/go 2>/dev/null | sort -V | tail -n 1)
            if [ -n "$go" ] && [ -x "$go" ] && "$go" version "$b/restic-bko" 2>/dev/null; then :
            else grep -m 1 "^go version " "$b/restic-commit" 2>/dev/null; fi') || gv=""
        if [[ $gv != none ]] && ! go_netbsd_avx_fixed "$gv"; then
            if [[ ${BKO_ALLOW_FIXLESS_GO:-} != 1 ]]; then
                log "$set: FAILED: $from:$W/$set/netbsd/restic-bko embeds ${gv:-no Go version we can read}, without golang/go#80285's NetBSD AVX fix ($GO_NETBSD_FIX_RULE): it stores wrong bytes on NetBSD; promoted nowhere (BKO_ALLOW_FIXLESS_GO=1 promotes it anyway)"
                failed+=" $set@$from"
                continue
            fi
            log "$set: WARNING: $from:$W/$set/netbsd/restic-bko embeds ${gv:-no Go version we can read}, without golang/go#80285's NetBSD AVX fix: promoted anyway (BKO_ALLOW_FIXLESS_GO=1)"
        fi
    fi
    man=$(remote "$src" sums "$set") && [[ -n $man ]] ||
        { log "$set: FAILED: no manifest of $from:$W/$set"; failed+=" $set@$from"; continue; }
    full=$man
    relayed=""
    for h in $targets; do
        t=$(hosts_get "$h" ssh)
        # An arm64 host's share: the set's arm64 directories (arm, their names).
        man=$full arm=""
        if [[ $(hosts_arch "$h") == arm64 ]]; then
            man=$(printf '%s\n' "$full" | arm_only)
            [[ -n $man ]] || { log "$h $set: nothing for an arm64 host ($from:$W/$set has no *-arm64/): left alone"; continue; }
            arm=$(printf '%s\n' "$man" | top_dirs | tr '\n' ' ')
        fi
        nfiles=$(printf '%s\n' "$man" | wc -l | tr -d ' ')
        tman=$(remote "$t" sums "$set" 2>/dev/null)
        trc=$?
        if [[ $trc != 0 && $trc != 3 ]]; then
            log "$h $set: FAILED: can't read $t:$W/$set (exit $trc)"; failed+=" $set@$h"; continue
        fi
        # comm in C's order too, as the lists are sorted: under the caller's locale
        # (en_US.UTF-8: ./SHA256SUMS after ./dragonfly/) it called them unsorted.
        todo=$(LC_ALL=C comm -23 <(printf '%s\n' "$man" | LC_ALL=C sort) <(printf '%s\n' "$tman" | LC_ALL=C sort) | grep -v '^$')
        extra=$(LC_ALL=C comm -13 <(printf '%s\n' "$man" | paths | LC_ALL=C sort -u) \
            <(printf '%s\n' "$tman" | grep -v '^$' | paths | LC_ALL=C sort -u))
        nextra=$(printf '%s' "$extra" | grep -c . || true)
        xnote=""
        [[ $nextra == 0 ]] || xnote="; $nextra there that $from hasn't ($(printf '%s\n' "$extra" | some 5))$(
            [[ $del == yes ]] && echo ", deleted" || echo ", kept")"
        if [[ -z $todo && ( $nextra == 0 || $del == no ) ]]; then
            log "$h $set: up to date ($nfiles files$xnote)"
            continue
        fi
        ntodo=$(printf '%s' "$todo" | grep -c . || true)
        if ! why=$(remote "$t" round "$set" 2>&1); then
            if [[ $dry == yes ]]; then log "$h $set: would be REFUSED: ${why##*$'\n'}"; continue; fi
            log "$h $set: REFUSED: ${why##*$'\n'}"; failed+=" $set@$h"; continue
        fi
        if [[ $dry == yes ]]; then
            log "$h $set: would copy $ntodo of $nfiles files ($(printf '%s\n' "$todo" | paths | some 8))$xnote"
            continue
        fi
        stage=.promote-$set.$$
        if ! remote "$t" stage "$stage"; then
            log "$h $set: FAILED: can't make $t:$W/$stage"; failed+=" $set@$h"; continue
        fi
        # What goes: the set whole, or an arm64 host's directories of it.
        what="$W/$set/"
        if [[ -n $arm ]]; then what=""; for d in $arm; do what+=" $W/$set/$d"; done; fi
        # shellcheck disable=SC2029  # the paths are meant to expand here
        if ! ssh -o BatchMode=yes -o ServerAliveInterval=60 "$src" \
            "cd && rsync -rlp -e '$dssh' $what $t:$W/$stage/" >/dev/null 2>&1; then
            log "$h $set: $from can't copy to $t: through the Mac"
            if [[ $relayed != "$set" ]]; then
                [[ -n $tmp ]] || tmp=$(mktemp -d "${TMPDIR:-/tmp}/bko-promote.XXXXXX") || die "no temporary directory"
                rsync -rlp -e "$dssh" "$src:$W/$set/" "$tmp/$set/" && relayed=$set || relayed=no
            fi
            if [[ -n $arm ]]; then mwhat=(); for d in $arm; do mwhat+=("$tmp/$set/$d"); done; else mwhat=("$tmp/$set/"); fi
            if [[ $relayed != "$set" ]] || ! rsync -rlp -e "$dssh" "${mwhat[@]}" "$t:$W/$stage/"; then
                log "$h $set: FAILED to copy"; remote "$t" drop "$stage"; failed+=" $set@$h"; continue
            fi
        fi
        if ! remote "$t" verify "$stage" -- "$man"; then
            log "$h $set: FAILED: the copy in $t:$W/$stage isn't $from's: left as it was"
            remote "$t" drop "$stage"; failed+=" $set@$h"; continue
        fi
        if ! remote "$t" install "$set" "$stage" "$del"; then
            log "$h $set: FAILED to put it in place"; remote "$t" drop "$stage"; failed+=" $set@$h"; continue
        fi
        if ! remote "$t" verify "$set" -- "$man"; then
            log "$h $set: FAILED: $t:$W/$set isn't $from's after the copy"; failed+=" $set@$h"; continue
        fi
        log "$h $set: $ntodo of $nfiles files copied from $from${arm:+ (its arm64 directories: ${arm% })}, all $nfiles checked by sha256$xnote"
    done
done
[[ -z $failed ]] || { log "FAILED:$failed"; exit 1; }
log "done"
