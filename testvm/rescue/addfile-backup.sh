#!/bin/sh
# addfile-backup.sh: the backup tool's backup off Linux, for reference
# (docs/design/holt-json.md's open question 23; docs/design/stick-config.md,
# "LUKS2 headers in the backup", step 2, "Off Linux").  stage-backup.sh is
# the Linux one (a staging root in a private mount namespace); off Linux it
# runs this instead.  The backup tool isn't built: when it is, it does what
# this does, and this script is its test's yardstick.
#
# Usage (root; FreeBSD, NetBSD, OpenBSD, DragonFly, illumos, Haiku; on Linux
# only with BKO_ADDFILE_ON_LINUX=1, for tests):
#   addfile-backup.sh --fs / [--fs PATH]... [--headers DIR]
#                     [--system-json FILE] [--as-path P]
#                     [--exclude /PATTERN]...
#                     -- ARCHIVER [ARGS...] backup [BACKUP-ARGS...]
#
# Off Linux there is no private mount namespace (FreeBSD's nullfs or
# illumos' lofs would be seen by the whole system; OpenBSD and Haiku have no
# bind mount at all), so nothing is staged and nothing is mounted.  The
# archiver walks the system's own paths, from /, and adds the backup tool's
# files with --add-file PATH=FILE (both archivers, BackOtter's patch of
# 2026-12-07): read-only, from where the tool keeps them, in RAM:
#
#   - --system-json FILE goes in at /.bko-holt/system.json, and each file of
#     --headers DIR (bko-holt dump --luks-header-dir's, mode 0700) at
#     /.bko-holt/luks-headers/NAME (none off Linux today: those disks keep no
#     LUKS2 header).  Each keeps its own mode, owner, times and extended
#     attributes; /.bko-holt and /.bko-holt/luks-headers are made, mode
#     0700, owned and timed as the first file below them (by path).  A
#     /.bko-holt of the root file system's own (one an older backup left?)
#     is excluded, with a note: the name is the backup tool's;
#   - the file systems backed up are the --fs ones, / among them.  Every
#     other mount point in the mount table is kept as a directory, its
#     contents excluded (rustic-bko --glob '!M/*', restic-bko --exclude
#     'M/*'), as -x keeps a mount point.  Its node is the mounted file
#     system's root's (no bind shows the directory under it off Linux).  A
#     --fs below a mount that isn't given is refused, and so is a mount
#     point an exclude pattern can't name exactly (one with * ? [ or \);
#   - --exclude /PATTERN, a system path, is the archiver's own: rustic-bko
#     --glob '!/PATTERN', restic-bko --exclude /PATTERN.
#
# Then the archiver backs / up:
#
#   rustic-bko   ARCHIVER ARGS... backup BACKUP-ARGS... [--as-path P] /
#                (--as-path P with P not /: the snapshot's paths are ["P"],
#                and the added files go under P)
#   restic-bko   ARCHIVER ARGS... backup BACKUP-ARGS... /
#                (paths ["/"]; --as-path is refused: restic-bko has none,
#                holt-json.md's open question 27)
#
# As stage-backup.sh: neither archiver may get --one-file-system (-x; the
# file systems are chosen by the excludes), nor an absolute --glob or
# --exclude after -- (give --exclude before --, so one command line works
# on Linux too).  Which archiver it is comes from what it says it is
# (rustic-bko's --version, restic-bko's `version`).  The archiver runs as
# this script's child and gets its SIGTERM and SIGHUP; a terminal's ^C
# reaches it itself.  Nothing is mounted, so nothing is left to unmount; a
# process the archiver leaves (an sftp backend's ssh) isn't stopped.  Its
# exit status is the archiver's (2 when this refuses its arguments, 1 when
# what it finds is wrong).
#
# POSIX sh and the base system's own tools (mount, awk, sed, ls, id, uname).
set -eu
umask 022

prog=addfile-backup
die() { echo "$prog: $*" >&2; exit 2; }
fail() { echo "$prog: $*" >&2; exit 1; }
say() { echo "$prog: $*" >&2; }

usage() {
    sed -n '/^# Usage/,/-- ARCHIVER/p' "$0" | sed 's/^# \{0,1\}//' >&2
    exit 2
}

nl='
'
FS='' EXCLUDES='' HEADERS='' SYSJSON='' ASPATH=/
while [ $# -gt 0 ]; do
    case $1 in
        --fs) [ $# -ge 2 ] || usage; FS=$FS$2$nl; shift 2 ;;
        --headers) [ $# -ge 2 ] || usage; HEADERS=$2; shift 2 ;;
        --system-json) [ $# -ge 2 ] || usage; SYSJSON=$2; shift 2 ;;
        --as-path) [ $# -ge 2 ] || usage; ASPATH=$2; shift 2 ;;
        --exclude) [ $# -ge 2 ] || usage; EXCLUDES=$EXCLUDES$2$nl; shift 2 ;;
        --bind) die "--bind needs a bind mount: only Linux's staging (stage-backup.sh) has one" ;;
        --stage) die "--stage: off Linux nothing is staged" ;;
        --) shift; break ;;
        -h|--help) usage ;;
        *) die "unknown option $1 (the archiver's command goes after --)" ;;
    esac
done
[ $# -ge 2 ] || die "no archiver command after --"
[ -n "$FS" ] || die "nothing to back up: give --fs / (and --fs for each other file system)"
os=$(uname -s)
if [ "$os" = Linux ] && [ "${BKO_ADDFILE_ON_LINUX:-}" != 1 ]; then
    die "on Linux the backup is staged: use stage-backup.sh"
fi
[ "$(id -u)" = 0 ] || die "needs root (it reads the whole system)"

# A path as the snapshot names it: absolute, no empty, . or .. part, no
# trailing slash, no tab or newline.
canon() {
    case $1 in /) return 0 ;; /*) ;; *) return 1 ;; esac
    case $1 in */|*//*|*/./*|*/../*|*/.|*/..|*"$nl"*|*'	'*) return 1 ;; esac
}
# p is t or below it.
at_or_below() {
    [ "$2" = / ] && return 0
    case $1 in "$2"|"$2"/*) return 0 ;; esac
    return 1
}
canon "$ASPATH" || die "--as-path $ASPATH isn't an absolute path"
old_ifs=$IFS
IFS=$nl
set -f
for x in $EXCLUDES; do
    case $x in /?*) ;; *) die "--exclude $x isn't an absolute pattern (a system path, from /)" ;; esac
done
have_root=
for d in $FS; do
    canon "$d" || die "--fs $d isn't an absolute path"
    case $d in /.bko-holt|/.bko-holt/*) die "--fs $d: /.bko-holt is the backup tool's own" ;; esac
    if [ ! -d "$d" ] || [ -L "$d" ]; then die "--fs $d isn't a directory"; fi
    [ "$d" = / ] && have_root=1
done
IFS=$old_ifs
set +f
[ -n "$have_root" ] || die "off Linux the backup is of the whole system: give --fs /"

has_backup=
prev=
for a in "$@"; do
    case $a in
        -x|--one-file-system|--one-file-system=*)
            die "the archiver can't be given $a: the excludes choose the file systems" ;;
        --as-path|--as-path=*) die "the archiver's --as-path is this script's (--as-path before --)" ;;
        --add-file|--add-file=*) die "the archiver's --add-file is this script's (--headers, --system-json)" ;;
        --glob=/*|--glob=!/*|--iglob=/*|--iglob=!/*|--exclude=/*|--iexclude=/*)
            die "$a: give an absolute exclude before -- (--exclude), as stage-backup.sh takes it" ;;
        backup) has_backup=1 ;;
        --*) ;;
        -*x*)
            # Short options bundled (-vx): letters only, so not a value.
            case $a in -*[!a-zA-Z]*) ;; *) die "the archiver can't be given $a (-x): the excludes choose the file systems" ;; esac ;;
    esac
    case $prev in
        --glob|-g|--iglob|--exclude|-e|--iexclude)
            case $a in /*|!/*) die "$prev $a: give an absolute exclude before -- (--exclude), as stage-backup.sh takes it" ;; esac ;;
    esac
    prev=$a
done
[ -n "$has_backup" ] || die "no backup command in the archiver's arguments"

# rustic-bko says what it is with --version, restic-bko with `version`.
ver=$("$1" --version 2>/dev/null | sed -n 1p) || true
case $ver in
    rustic\ *) kind=rustic ;;
    *)
        ver=$("$1" version 2>/dev/null | sed -n 1p) || true
        case $ver in
            restic\ *) kind=restic ;;
            *) die "$1 is neither restic-bko nor rustic-bko (its --version or version: ${ver:-nothing})" ;;
        esac ;;
esac
if [ "$kind" = restic ] && [ "$ASPATH" != / ]; then
    die "--as-path $ASPATH: restic-bko has no --as-path, so a SUBPATH backup off Linux needs rustic-bko (holt-json.md's open question 27)"
fi

if [ -n "$HEADERS" ]; then
    if [ ! -d "$HEADERS" ] || [ -L "$HEADERS" ]; then die "--headers $HEADERS isn't a directory"; fi
    case $(ls -ld "$HEADERS") in drwx------*) ;; *) die "--headers $HEADERS isn't mode 0700 (the headers are key material)" ;; esac
fi
if [ -n "$SYSJSON" ]; then
    if [ ! -f "$SYSJSON" ] || [ -L "$SYSJSON" ]; then die "--system-json $SYSJSON isn't a file"; fi
    case $SYSJSON in *"$nl"*) die "--system-json: a path with a newline" ;; esac
fi

# The mount table's mount points, one a line (escapes such as \040 for a
# space decoded where the table has them).
octal_awk='
function dec(s,    out, i, c) {
    out = ""
    for (i = 1; i <= length(s); i++) {
        c = substr(s, i, 1)
        if (c == "\\" && substr(s, i + 1, 3) ~ /^[0-7][0-7][0-7]$/) {
            out = out sprintf("%c", (substr(s, i + 1, 1) * 64) + (substr(s, i + 2, 1) * 8) + substr(s, i + 3, 1))
            i += 3
        } else out = out c
    }
    return out
}'
mounts() {
    case $os in
        Linux) awk "$octal_awk"' { print dec($5) }' /proc/self/mountinfo ;;
        FreeBSD|DragonFly) mount -p | awk "$octal_awk"' { print dec($2) }' ;;
        NetBSD|OpenBSD) mount | sed -n 's/^.* on \(\/.*\) type [^ ]* (.*)$/\1/p' ;;
        SunOS) awk -F '	' '{ print $2 }' /etc/mnttab ;;
        Haiku) df | awk 'NR > 1 && $1 ~ /^\// { print $1 }' ;;
        *) fail "no mount table reader for $os" ;;
    esac
}
table=$(mounts) || fail "can't read the mount table"
[ -n "$table" ] || fail "the mount table is empty"

# Mount points not given: their contents excluded, the outermost ones only.
SKIP=''
IFS=$nl
set -f
for m in $(printf '%s\n' "$table" | sort -u); do
    [ "$m" != / ] || continue
    canon "$m" || fail "mount point $m: an exclude pattern can't name it exactly"
    given=
    for d in $FS; do [ "$d" = "$m" ] && given=1; done
    [ -z "$given" ] || continue
    covered=
    for s in $SKIP; do at_or_below "$m" "$s" && covered=1; done
    [ -z "$covered" ] || continue
    case $m in *[*?[\\]*) fail "mount point $m: an exclude pattern can't name it exactly" ;; esac
    SKIP=$SKIP$m$nl
done
for d in $FS; do
    for s in $SKIP; do
        at_or_below "$d" "$s" && fail "--fs $d is below the mount $s, which isn't given: only Linux's staging can do that"
    done
done
IFS=$old_ifs
set +f

# The tree's top in the snapshot: P under rustic-bko's --as-path, else /.
TOP=
[ "$ASPATH" = / ] || TOP=$ASPATH

# Each file the archiver adds, as PATH=FILE.
ADDS=''
nadd=0
if [ -n "$HEADERS" ]; then
    for f in "$HEADERS"/* "$HEADERS"/.[!.]* "$HEADERS"/..?*; do
        [ -e "$f" ] || [ -L "$f" ] || continue
        name=${f##*/}
        if [ ! -f "$f" ] || [ -L "$f" ]; then fail "--headers: $f isn't a regular file"; fi
        case $name in *=*|*"$nl"*) fail "--headers: $name can't be named in --add-file (= or a newline)" ;; esac
        ADDS=$ADDS$TOP/.bko-holt/luks-headers/$name=$f$nl
        nadd=$((nadd + 1))
    done
    say "/.bko-holt/luks-headers from $HEADERS, read-only ($nadd files)"
fi
if [ -n "$SYSJSON" ]; then
    ADDS=$ADDS$TOP/.bko-holt/system.json=$SYSJSON$nl
    say "/.bko-holt/system.json from $SYSJSON, read-only"
fi

# What the archiver gets.
IFS=$nl
set -f
for s in $SKIP; do
    if [ "$kind" = rustic ]; then set -- "$@" --glob "!$s/*"; else set -- "$@" --exclude "$s/*"; fi
done
for x in $EXCLUDES; do
    if [ "$kind" = rustic ]; then set -- "$@" --glob "!$x"; else set -- "$@" --exclude "$x"; fi
done
if [ -e /.bko-holt ] || [ -L /.bko-holt ]; then
    say "/.bko-holt is the root file system's own (one an older backup left?): left out, the name is the backup tool's"
    if [ "$kind" = rustic ]; then set -- "$@" --glob '!/.bko-holt'; else set -- "$@" --exclude /.bko-holt; fi
fi
for a in $ADDS; do
    set -- "$@" --add-file "$a"
done
IFS=$old_ifs
set +f
nskip=$(printf '%s' "$SKIP" | grep -c . || true)
say "/ walked, $nskip other mount points kept empty"
if [ "$kind" = rustic ] && [ "$ASPATH" != / ]; then
    set -- "$@" --as-path "$ASPATH" /
else
    set -- "$@" /
fi

# The archiver, as our child: our TERM and HUP are passed on to it; a
# terminal's ^C reaches it itself, in our process group, so we outlive it.
"$@" &
apid=$!
trap 'kill -TERM "$apid" 2>/dev/null || :' TERM
trap 'kill -HUP "$apid" 2>/dev/null || :' HUP
trap : INT
while :; do
    rc=0
    wait "$apid" || rc=$?
    # A trapped signal ends the wait early (over 128), the archiver still
    # running; or it ended meanwhile, and the next wait gives its status.
    [ "$rc" -gt 128 ] || break
    if ! kill -0 "$apid" 2>/dev/null; then
        r=0
        wait "$apid" 2>/dev/null || r=$?
        [ "$r" = 127 ] || rc=$r
        break
    fi
done
trap - TERM INT HUP
exit "$rc"
