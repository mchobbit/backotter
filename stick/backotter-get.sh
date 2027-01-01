#!/bin/sh
# backotter-get: installs BackOtter, upgrades and removes it, gets its rescue
# image, or lets you try it (docs/design/distribution.md, "The script").
# https://kotter.dev/sh is this file with the list of one release in it (the
# block RELEASE LINES).  The bundle and the packages carry it without a list,
# as backotter-get.
#
# How to read it:
# - Everything is in functions, and the last line starts main: a download that
#   was cut short runs nothing.
# - It runs as you, and downloads as you.  All that runs as root is the text in
#   shared_code and root_code, sent to root's /bin/sh, and two programs in root's
#   own folders (setup, the trial shell).  "As root:" is printed before each.
# - Root copies what was downloaded into a folder of its own, checks the copy and
#   uses only that.
# - It sends nothing about this computer.
#
# Plain POSIX sh: dash, bash, busybox sh.  No `local`: a function's own variables
# begin with a letter of its name and "_".
# shellcheck disable=SC2015,SC2017,SC2317 # "a && b || c" with a c that ends the script; kB are enough; code called by name
set -u

# RELEASE LINES: begin (stick/release_script.py fills this in; the copy in the bundle and the packages has none)
release_lines() {
    cat <<'END_RELEASE'
END_RELEASE
}
# RELEASE LINES: end

usage() {
    say 'usage:
  backotter-get                         a menu
  backotter-get install [--yes] [--package | --tarball] [--version V]
  backotter-get image   [--yes] [--version V] [--to FOLDER] [--platform P] [--arch A]
  backotter-get try     [--yes]
  backotter-get remove  [--yes]
  backotter-get --help
From the site: curl -fsSL https://kotter.dev/sh | sh -s -- install

  install   installs BackOtter, or upgrades it
  image     downloads the rescue image, which starts a computer from a USB stick,
            and offers to write the stick
  try       shows how BackOtter sees this computer, without installing it
  remove    removes BackOtter; your backups, settings and password stay

  --yes         go on without asking. It never starts setup, never writes a stick,
                never changes between package and tarball, and gets no image after
                an install
  --package     install the .deb or .rpm         --tarball   install the plain programs
  --version V   this version (X.Y.Z), also an older one
  --to FOLDER   put the image there, as a plain file
  --platform P  the image of: linux freebsd netbsd openbsd dragonfly illumos haiku
  --arch A      amd64 or arm64
Exit status: 0 done; 1 failed; 2 bad usage, or a question and no terminal;
3 refused; 4 busy; 130 interrupted.'
}

# ---- Used by both parts, yours and root's ----

shared_code() {
    cat <<'END_SHARED'
# shellcheck disable=SC2015,SC2017,SC2034,SC2317
PACKAGE=/usr/libexec/backotter       # the package's folder
TARBALL=/usr/local/lib/backotter     # the folder of the tarball's copy; users read "the plain programs"
CACHE=/var/cache/backotter/images    # the rescue images, and root's work folder
SERVICE=/etc/systemd/system/bko-backup.service
CRON=/etc/cron.d/bko-backup
KEY_FILE=/usr/share/backotter/backotter-packages.asc   # the package's: the key of the system's updates
SITE='curl -fsSL https://kotter.dev/sh | sh'

say() { printf '%s\n' "$@" >&2; }
stop() { s_status=$1; shift; say "$@"; exit "$s_status"; }   # STATUS LINE...
fail() { stop "$FAILED" "$@"; }

is_version() {
    case $1 in
        *[!0-9.]* | .* | *. | *..* | *.*.*.* | ????????????????????*) return 1 ;;
        *.*.*) return 0 ;;
    esac
    return 1
}

# lower A B: version A is lower than version B, by their three numbers.
lower() {
    l_ifs=$IFS; IFS=.
    # shellcheck disable=SC2086 # split at the dots
    set -- $1 $2
    IFS=$l_ifs
    [ "$1" -eq "$4" ] || { [ "$1" -lt "$4" ]; return; }
    [ "$2" -eq "$5" ] || { [ "$2" -lt "$5" ]; return; }
    [ "$3" -lt "$6" ]
}

# highest: the highest of the versions on stdin, one a line; nothing when there is none.
highest() {
    h_v=''
    while read -r h_x; do
        is_version "$h_x" || continue
        if [ -z "$h_v" ] || lower "$h_v" "$h_x"; then h_v=$h_x; fi
    done
    echo "$h_v"
}

# pick KIND PLATFORM ARCH: that file's line in LIST, as F_VERSION, F_SIZE, F_SUM, F_NAME and F_URL.
pick() {
    while read -r p_word p_kind p_platform p_arch F_VERSION F_SIZE F_SUM F_NAME F_URL p_rest; do
        [ "$p_word $p_kind $p_platform $p_arch" = "file $1 $2 $3" ] || continue
        case $F_NAME in [A-Za-z0-9]*) ;; *) F_NAME= ;; esac
        case $F_NAME$F_SUM in *[!A-Za-z0-9._-]*) F_NAME= ;; esac
        case $F_SUM in *[!0-9a-f]*) F_NAME= ;; esac
        case $F_SIZE in '' | *[!0-9]* | ????????????????*) F_NAME= ;; esac
        [ -n "$F_NAME" ] && [ "${#F_SUM}" = 64 ] && is_version "$F_VERSION" && [ -n "$F_URL" ] ||
            fail "The list of the release has a line that this script can't read. Nothing was used."
        return 0
    done <<END_LIST
$LIST
END_LIST
    return 1
}

# part_of FOLDER: one of the files of a BackOtter is in it.
part_of() {
    for p_file in bko-backup bko-holt rustic-bko SHA256SUMS backotter-get; do
        [ ! -e "$1/$p_file" ] || return 0
    done
    return 1
}

# strangers KIND: ends when TARBALL holds files that aren't BackOtter's: they would go with it.  An
# install of the plain programs (KIND tar) replaces the folder even when no BackOtter is in it.
strangers() {
    [ "$1" = tar ] || part_of "$TARBALL" || return 0
    # shellcheck disable=SC2010 # only to name them
    s_names=$(ls -A "$TARBALL" 2>/dev/null |
        grep -vx -e bko-backup -e bko-holt -e rustic-bko -e SHA256SUMS -e backotter-get | sed -n '1,5p;6s/.*/.../p')
    [ -z "$s_names" ] || stop 3 "$TARBALL also has files that aren't BackOtter's, and they would be deleted with it:" \
        "$s_names" "Move them away, then run this again. Nothing was changed."
}

# whole FOLDER: the three programs and their sums are there, and the sums are right.  No program of a
# copy that isn't whole is ever started.
whole() {
    for w_file in bko-backup bko-holt rustic-bko; do
        [ -f "$1/$w_file" ] && grep -qs "^[0-9a-f]\{64\}  $w_file\$" "$1/SHA256SUMS" || return 1
    done
    ( cd "$1" && sha256sum -c SHA256SUMS ) >/dev/null 2>&1
}

# version_of FOLDER: of a whole copy.
version_of() { "$1/bko-backup" --version 2>/dev/null | sed -n 's/^bko-backup \([0-9.]*\).*/\1/p' | highest; }

# package_kind: deb, rpm or none, by the package manager that is there and in use: an older PCLinuxOS has
# an apt-get for .rpm, a dpkg or rpm that was only added to another system has an empty database, and
# a 32-bit Debian takes no .deb of ours.
package_kind() {
    if command -v apt-get >/dev/null 2>&1 && dpkg-query -W dpkg >/dev/null 2>&1 &&
        [ "$(dpkg --print-architecture 2>/dev/null)" = "$ARCH" ]; then
        echo deb
    elif { command -v zypper || command -v dnf; } >/dev/null 2>&1 && rpm -q rpm >/dev/null 2>&1; then
        echo rpm
    else
        echo none
    fi
}

# rpm_versions: a line for each BackOtter in rpm's database.
rpm_versions() {
    rpm -q backotter >/dev/null 2>&1 || return 0
    rpm -q --qf '%{VERSION}\n' backotter 2>/dev/null
}

# package_known KIND: the package manager's database has our package, whatever its state.
package_known() {
    case $1 in
        deb)
            case $(dpkg-query -W -f '${db:Status-Status}' backotter 2>/dev/null) in
                '' | not-installed | config-files) return 1 ;;
            esac
            ;;
        rpm) [ -n "$(rpm_versions)" ] ;;
        *) return 1 ;;
    esac
}

# package_version KIND: the version that its database gives.
package_version() {
    package_known "$1" || return 0
    case $1 in
        deb) dpkg-query -W -f '${Version}\n' backotter 2>/dev/null ;;
        rpm) rpm_versions ;;
    esac | highest
}

# package_good KIND VERSION: its database holds it as wholly installed.
package_good() {
    case $1 in
        deb) [ "$(dpkg-query -W -f '${db:Status-Status}' backotter 2>/dev/null)" = installed ] ;;
        rpm) [ "$(rpm_versions)" = "$2" ] ;;
        *) return 1 ;;
    esac
}

# source_file KIND: the file by which the package manager finds BackOtter's new versions.
source_file() {
    if [ "$1" = deb ]; then echo /etc/apt/sources.list.d/backotter.sources
    elif command -v zypper >/dev/null 2>&1; then echo /etc/zypp/repos.d/backotter.repo
    else echo /etc/yum.repos.d/backotter.repo
    fi
}

# source_state KIND: on, off (the user turned it off), none (it isn't there), or - (the plain programs, or
# no folder for it).
source_state() {
    s_file=$(source_file "$1")
    if [ "$1" = tar ] || [ ! -d "${s_file%/*}" ]; then echo -
    elif [ ! -e "$s_file" ]; then echo none
    # (`dnf config-manager setopt` writes to a file of dnf5's own, which is read last.)
    elif turned_off "$1" "$s_file" /etc/dnf/repos.override.d/*.repo; then echo off
    else echo on
    fi
}

# turned_off KIND FILE...: the last word in these files turns BackOtter's updates off, or the first file has
# only comments.
turned_off() {
    t_kind=$1
    shift
    grep -q '^[^#]' "$1" || return 0
    case $(
        if [ "$t_kind" = deb ]; then sed -n 's/^[Ee][Nn][Aa][Bb][Ll][Ee][Dd]:[[:space:]]*//p' "$1"
        else cat "$@" |
            sed -n '/^\[/h;/^enabled[[:space:]]*[=:]/{G;s/^enabled[[:space:]]*[=:][[:space:]]*\(.*\)\n\[backotter].*/\1/p;}'
        fi 2>/dev/null | sed -n '$p'
    ) in
        0* | [Nn]* | [Ff]* | [Oo][Ff]* | [Dd][Ii][Ss]* | [Ww][Ii][Tt][Hh][Oo]*) return 0 ;;
    esac
    return 1
}

# rpm_ours: BackOtter's keys in rpm, by their exact name, as VERSION-RELEASE.
rpm_ours() {
    rpm -q --qf '%{VERSION}-%{RELEASE} %{PACKAGER}\n' gpg-pubkey 2>/dev/null | sed -n 's/^\([^ ]*\) BackOtter packages$/\1/p'
}

# key_fits KIND: the package's key file is there, or nothing asks for it.  (Without it no update comes.)
key_fits() {
    [ "$1" = tar ] || [ -s "$KEY_FILE" ] || { [ ! -e "$KEY_FILE" ] && [ "$(source_state "$1")" != on ]; }
}

# starts FILE: the bko-backup that a service or cron file starts.
starts() { sed -n 's|^.*[[:space:]=]\(/[^[:space:]]*/bko-backup\) run.*|\1|p' "$1" 2>/dev/null | sed -n 1p; }

# works FILE: such a file isn't there, or the program that it starts is.
works() {
    [ -e "$1" ] || return 0
    w_program=$(starts "$1")
    [ -n "$w_program" ] && [ -x "$w_program" ]
}

# in_place KIND VERSION: that copy is whole, and what belongs to it is right.  A killed package
# manager can leave whole files and an unfinished package, a killed install no links.
in_place() {
    if [ "$1" != tar ]; then
        whole "$PACKAGE" && [ "$(version_of "$PACKAGE")" = "$2" ] && package_good "$1" "$2"
        return
    fi
    whole "$TARBALL" && [ "$(version_of "$TARBALL")" = "$2" ] &&
        [ "$(readlink /usr/local/sbin/bko-backup)" = "$TARBALL/bko-backup" ] &&
        [ ! -e "${TARBALL%/*}/.backotter.new" ] && [ ! -e "${TARBALL%/*}/.backotter.old" ] || return 1
    # (A plain file of that name is the user's own.  Where others can write, the install makes no link.)
    i_link=/usr/local/bin/backotter-get
    [ ! -e "$TARBALL/backotter-get" ] || [ "$(readlink $i_link)" = "$TARBALL/backotter-get" ] ||
        { [ -e $i_link ] && [ ! -L $i_link ]; } || ! closed_up "$(cd -P ${i_link%/*} 2>/dev/null && pwd -P)"
}

# other_left KIND: something of the other kind is here: the other copy, or what a killed removal left.
other_left() {
    if [ "$1" = tar ]; then
        part_of "$PACKAGE" || package_known "$(package_kind)"
        return
    fi
    ! part_of "$TARBALL" || return 0   # (a folder of that name without them is the user's own)
    for o_path in "${TARBALL%/*}/.backotter.new" "${TARBALL%/*}/.backotter.old"; do
        [ ! -e "$o_path" ] && [ ! -L "$o_path" ] || return 0
    done
    for o_path in /usr/local/sbin/bko-backup /usr/local/bin/backotter-get; do
        case $(readlink $o_path) in "$TARBALL"/*) return 0 ;; esac
    done
    return 1
}

# free_in FOLDER: FREE, the free kB of its file system (nothing when df doesn't say), and FS, its name.
free_in() {
    f_line=$(df -Pk "$1" 2>/dev/null | sed -n '2s/^\(.*[^ ]\)  *[0-9][0-9]*  *[0-9][0-9]*  *\([0-9][0-9]*\)  *[0-9-][0-9]*%*  *\/.*$/\2 \1/p')
    FREE=${f_line%% *}
    FS=${f_line#* }
}

# room NAME FOLDER KB: ends when FOLDER hasn't KB free.
room() {
    free_in "$2"
    [ -z "$FREE" ] || [ "$FREE" -ge "$3" ] ||
        fail "Not enough room: $1 needs $((($3 * 1024 + 999999) / 1000000)) MB in $2, and $((FREE * 1024 / 1000000)) MB are free."
}

# closed FOLDER: it is a real folder of root's, and nobody else can write in it.
closed() { [ -n "$(find "$1" -prune -type d -user 0 ! -perm -020 ! -perm -002 2>/dev/null)" ]; }

# closed_up FOLDER: so are it and all folders above it.  (A path without a link in it.)
closed_up() {
    c_up=$1
    while closed "${c_up:-/}"; do
        [ -n "$c_up" ] && [ "$c_up" != / ] || return 0
        c_up=${c_up%/*}
    done
    return 1
}

# roots_home: sudo may keep the user's HOME.  Root's curl, wget, dpkg and rpm must not obey settings
# files that the user can write.
roots_home() {
    HOME=/root
    [ -d $HOME ] || HOME=/
    export HOME
    unset CURL_HOME WGETRC XDG_CONFIG_HOME XDG_CACHE_HOME
}

# make_cache [FOLDER...]: the images' folder, and FOLDERs in it, made where they are missing.
# shellcheck disable=SC2120
make_cache() {
    [ -d /var/cache ] || ( umask 022; mkdir -p /var/cache ) || fail "Nothing was changed."
    for m_dir in "${CACHE%/*}" "$CACHE" "$@"; do
        [ -d "$m_dir" ] || mkdir -m 700 "$m_dir" || [ -d "$m_dir" ] || fail "Nothing was changed."
        closed "$m_dir" ||
            fail "$m_dir isn't a folder that only root can change (or it is a link). Nothing was changed."
    done
}

this_arch() {
    case $(uname -m) in
        x86_64) echo amd64 ;;
        aarch64) echo arm64 ;;
    esac
}
END_SHARED
}

# ---- Root's part ----

# DECISION(get-root-code-by-pipe): what runs as root is text in this script, sent to root's /bin/sh
# through a pipe. Alternative: start a file (one that the user could change), or give the text as an
# argument (sudo would write all of it to its log). Default, not asked.
root_code() {
    shared_code
    cat <<'END_ROOT'
# root_main SUDO ADDRESS ACTION ARG...: ends with 9 for "failed", so that a 1 is sudo's own.
root_main() {
    FAILED=9
    PATH=/usr/sbin:/usr/bin:/sbin:/bin:/run/current-system/sw/bin:/run/current-system/profile/bin
    LC_ALL=C
    export PATH LC_ALL
    roots_home
    unset CDPATH
    umask 077
    SUDO=${1:+$1 }
    ADDRESS=$2
    ACTION=$3
    shift 3
    # (It goes into a file that root's package manager reads.)
    case $ADDRESS in *[!A-Za-z0-9:/._-]*) fail "backotter-get: not an address: $ADDRESS" ;; esac
    ARCH=$(this_arch)
    trap 'exit 130' INT TERM HUP

    # The work folder is beside the images, so that an image gets its place by a rename.  It isn't
    # in /run or /tmp: on many systems no program starts from there.  Backups leave it out.
    # shellcheck disable=SC2119
    make_cache
    cd -P "$CACHE" || fail "Nothing was changed."
    CACHE=$(pwd -P)
    if command -v flock >/dev/null 2>&1; then
        exec 9>.lock
        flock -n 9 || stop 4 "Another backotter-get is at work. Nothing was changed: run this again once it has ended."
    fi
    KEEP=''
    clear "$CACHE/.work"
    trap leave 0
    case $ACTION in
        remove | try-end) ;;
        *) mkdir -m 700 .work && cd .work || fail "Nothing was changed." ;;
    esac
    case $ACTION in
        release) root_release "$@" ;;
        install) root_install "$@" ;;
        finish) root_finish "$@" ;;
        updates) root_updates "$@" ;;
        image) root_image "$@" ;;
        image-kept) root_image_kept "$@" ;;
        try-start) root_try "$@" ;;
        try-end) tidy ;;
        remove) root_remove "$@" ;;
        *) fail "backotter-get: no such action: $ACTION" ;;
    esac
    exit 0
}

leave() {
    l_status=$?
    trap - 0
    trap '' INT TERM HUP
    cd / || :
    [ -n "$KEEP" ] || clear "$CACHE/.work"
    exit "$l_status"
}

# clear FOLDER: the only way a folder of BackOtter's is removed here, and only these kinds.  rm would empty a
# drive that is mounted in it, so that is looked at first.
clear() {
    case $1 in
        "$CACHE"/.work | "$CACHE"/[0-9]* | "${TARBALL%/*}"/.backotter.???) ;;
        *) fail "backotter-get: not a folder to remove: $1" ;;
    esac
    # (/proc/self/mounts writes these characters in another way, so a drive there wouldn't be seen.)
    c_real=$(cd -P "${1%/*}" 2>/dev/null && pwd -P)/${1##*/}
    case $c_real in
        *[[:space:]\\]*) fail "$1 is really $c_real: BackOtter can't work in a path with a space or a backslash. Nothing was removed." ;;
    esac
    [ -e "$1" ] || [ -L "$1" ] || return 0
    [ -r /proc/self/mounts ] || fail "/proc/self/mounts can't be read, so $1 isn't removed."
    while read -r c_dev c_mount c_rest; do
        case $c_mount in
            "$c_real" | "$c_real"/*)
                fail "Something is mounted on $c_mount." \
                    "Unmount it (umount $c_mount), then run this again. Nothing was removed."
                ;;
        esac
    done </proc/self/mounts
    rm -rf "${1:?}" || fail "$1 couldn't be removed. Run this again."
}

# tidy: the images' folder goes when nothing of use is in it.
tidy() {
    cd / || fail "Run this again."
    clear "$CACHE/.work"
    for t_file in .lock latest.json latest.json.minisig; do rm -f "${CACHE:?}/.download/$t_file"; done
    rmdir "$CACHE/.download" 2>/dev/null
    [ "$(ls -A "$CACHE")" = .lock ] || return 0
    rm -f "${CACHE:?}/.lock"
    rmdir "$CACHE" "${CACHE%/*}" 2>/dev/null
    return 0
}

# outside COMMAND...: a program that may leave files of the system, so with the usual umask.  It
# doesn't get the locks: what it starts may outlive this script.
outside() { ( umask 022; exec 8>&- 9>&-; exec "$@" ); }

# DECISION(get-not-during-a-backup): while a backup, a check or setup runs, nothing is changed, not
# even by a package. Alternative: upgrade meanwhile; that is safe, but on ext4 and XFS that backup
# would end "inconsistent". Default, not asked.
busy() {
    b_lock=/run/backotter/bko-backup.lock
    [ -e $b_lock ] && command -v flock >/dev/null 2>&1 || return 0
    ( flock -n 8 ) 8<$b_lock || stop 4 \
        "A backup, a check or setup is running now (${SUDO}bko-backup status shows it). Nothing was changed: run this again once it has ended."
}

# ended STATUS LINE...: for a program of BackOtter's that didn't end with 0; its own words are above.
ended() {
    e_status=$1
    shift
    case $e_status in
        3 | 4 | 130) ;;
        126) set -- "Programs can't be started from ${CACHE%/*} (is it mounted noexec?)." "$@"; e_status=9 ;;
        *) e_status=9 ;;
    esac
    stop "$e_status" "$@"
}

# verify ARG...: the installed BackOtter checks a release; never one that was just downloaded.
verify() {
    if whole "$PACKAGE"; then v_folder=$PACKAGE
    elif whole "$TARBALL"; then v_folder=$TARBALL
    else fail "No working BackOtter is installed here to check the release with."
    fi
    outside "$v_folder/bko-backup" verify-release "$@"
}

# signed_list FROM OLDER: root's copy of the release's list, checked, in LIST.
signed_list() {
    OLD=''
    [ "$2" != yes ] || OLD=--older
    for s_file in latest.json latest.json.minisig; do   # (1 MiB is more than verify-release takes)
        [ -f "$1/$s_file" ] && head -c 1048576 "$1/$s_file" >$s_file || fail "Nothing was changed."
    done
    # shellcheck disable=SC2086 # OLD: one word or none
    LIST=$(verify --list $OLD latest.json) || {
        s_status=$?
        [ "$s_status$OLD" != 3 ] || say "(backotter-get has no --older. For an older version on purpose, add --version V.)"
        ended $s_status "Nothing was changed."
    }
}

# listed KIND NAME VERSION: LIST gives that file for this computer.
listed() {
    pick "$1" linux "$ARCH" && [ "$F_NAME $F_VERSION" = "$2 $3" ] ||
        fail "The release doesn't list $2 for this computer. Nothing was changed."
}

# take FROM NAME TIMES: root's own copy, still to be checked.  A copy, never a move or a link: who has
# the file open could go on writing to it.  TIMES: how often its size is needed here.
take() {
    case $2 in */* | '') fail "backotter-get: not a file's name: $2" ;; esac
    [ -f "$1/$2" ] || fail "$1/$2 isn't there. Nothing was changed."
    t_size=$(wc -c <"$1/$2")
    room "$2" "$CACHE" $((t_size / 1024 * $3 + 32768))
    cp "$1/$2" "$2" || fail "$2 couldn't be copied. Nothing was changed."
}

# taken_signed NAME, taken_sum NAME SUM: that copy is the released file.
taken_signed() {
    # shellcheck disable=SC2086 # OLD: one word or none
    verify $OLD latest.json "$1" >/dev/null || ended $? "Nothing was changed."
}
taken_sum() {
    [ "$(sha256sum "$1")" = "$2  $1" ] || fail "$1 isn't the released file. Nothing was used."
}

# release FROM VERSION: checks the list, prints it, and a line for each image that is kept.
root_release() {
    if [ "$2" = latest ]; then signed_list "$1" no; else signed_list "$1" yes; fi
    r_version=$(printf '%s\n' "$LIST" | sed -n 's/^release [0-9]* \([0-9.]*\) .*/\1/p')
    [ "$2" = latest ] || [ "$2" = "$r_version" ] ||
        fail "The site gave version $r_version where $2 was asked for. Nothing was changed."
    printf '%s\n' "$LIST"
    for r_file in "$CACHE"/*/*.img; do
        r_dir=${r_file%/*}
        ! is_version "${r_dir##*/}" || [ ! -f "$r_file" ] || echo "kept ${r_dir##*/} ${r_file##*/}"
    done
}

# ---- Root: install ----

# set_kind KIND: KEPT, the folder that it installs, and OTHER, the other known one.
set_kind() {
    KIND=$1 KEPT=$PACKAGE OTHER=$TARBALL
    [ "$KIND" != tar ] || { KEPT=$TARBALL; OTHER=$PACKAGE; }
}

# install KIND FROM NAME VERSION OLDER signed | sum SUM NUMBER
root_install() {
    set_kind "$1"
    VERSION=$4
    strangers "$KIND"
    busy
    [ "$5" = yes ] || not_older "${8-}"
    i_times=1
    [ "$KIND" != tar ] || i_times=3
    if [ "$6" = signed ]; then
        signed_list "$2" "$5"
        listed "$KIND" "$3" "$VERSION"
        take "$2" "$3" "$i_times"
        taken_signed "$3"
    else
        take "$2" "$3" "$i_times"
        taken_sum "$3" "$7"
    fi
    case $KIND in
        deb) put_deb "$PWD/$3" ;;
        rpm) put_rpm "$PWD/$3" ;;
        tar) put_tar "$3" ;;
    esac
    whole "$KEPT" && [ "$(version_of "$KEPT")" = "$VERSION" ] ||
        fail "BackOtter $VERSION isn't whole in $KEPT. Run this again."
    finish
}

# not_older NUMBER: people keep a downloaded script, and after a removal or a damage no program is
# here that knows what was seen.  NUMBER: the script's release; empty when a signed list is used.
not_older() {
    n_seen=/var/lib/backotter/release-seen
    if [ -n "$1" ] && [ -e $n_seen ]; then
        read -r n_number <$n_seen || :
        case $n_number in
            '' | *[!0-9]* | ???????????????????*)
                fail "$n_seen isn't a whole number. It keeps the number of the newest release seen here. If you know why it is so, remove it." ;;
        esac
        [ "$n_number" -le "$1" ] || stop 3 \
            "This script is of release $1, but this computer has already seen release $n_number. Get the new script: $SITE." \
            "To install this older one all the same, add --version $VERSION."
    fi
    n_version=''
    [ "$KIND" = tar ] || n_version=$(package_version "$KIND")
    [ -z "$n_version" ] || ! lower "$VERSION" "$n_version" || stop 3 \
        "This is BackOtter $VERSION, but this computer has the package of $n_version. Get the new script: $SITE." \
        "To install this older one all the same, add --version $VERSION."
}

manager_failed() { fail "$1 failed (its own words are above). If they say what to do, do that. Then run this again."; }

# The two options make it work for a package that is absent, broken, older or newer.
put_deb() {
    outside env DEBIAN_FRONTEND=noninteractive apt-get -y -o APT::Sandbox::User=root -o DPkg::Lock::Timeout=600 \
        --reinstall --allow-downgrades install "$1" >&2 || manager_failed apt-get
}

# rpm's database says which command, not the files that are there.
put_rpm() {
    p_version=$(package_version rpm)
    if [ -z "$p_version" ] || lower "$p_version" "$VERSION"; then p_word=install
    elif [ "$p_version" = "$VERSION" ]; then p_word=reinstall
    else p_word=downgrade
    fi
    # Some systems take a package only when they know its key, so rpm gets it out of this checked file first.
    # Where that gives none (no cpio), only such a system then refuses the package.
    rpm2cpio "$1" 2>/dev/null | cpio -i --quiet --to-stdout "*$KEY_FILE" >key.asc 2>/dev/null
    [ ! -s key.asc ] || rpm_keys "$PWD/key.asc" || :   # (add_source says what came of it)
    if command -v zypper >/dev/null 2>&1; then
        case $p_word in
            reinstall) set -- -f "$1" ;;
            downgrade) set -- --oldpackage "$1" ;;
        esac
        # (--no-gpg-checks is for this one file, which root has checked.)
        outside zypper --non-interactive --no-gpg-checks --no-refresh --no-remote install "$@" >&2 || manager_failed zypper
    else
        outside dnf -y '--disablerepo=*' $p_word "$1" >&2 || manager_failed dnf
    fi
    rpm_left
}

# rpm_left: a killed rpm, or dnf after a Ctrl-C, leaves what it was writing, as bko-holt;5f1c2d3e, and
# never clears it.  Called once our own rpm has ended: a running one still needs these.  The names are
# those of the package's files (stick/backup-package.sh).
rpm_left() {
    for r_file in "$PACKAGE/bko-backup" "$PACKAGE/bko-holt" "$PACKAGE/rustic-bko" "$PACKAGE/SHA256SUMS" "$PACKAGE/backotter-get" \
        /usr/bin/backotter-get /usr/sbin/bko-backup /usr/share/licenses/backotter/LICENSE "$KEY_FILE"; do
        rm -f "${r_file:?};"[0-9a-f]*
    done
}

# rpm_keys [FILE]: each key of BackOtter's goes out of rpm, and FILE's come in.
# DECISION(rpm-key-goes): rpm never forgets a key by itself, and a stolen one would be trusted for ever. So
# every install takes the old ones out, and a removal takes all. Alternative: they stay. Default, not asked.
rpm_keys() {
    for r_key in $(rpm_ours); do
        # (rpm 6 calls the first way old, so its words are shown only when both fail.)
        r_said=$(outside rpm -e --allmatches "gpg-pubkey-$r_key" 2>&1) ||
            r_said=$(outside rpmkeys --delete "${r_key%-*}" 2>&1) || { say "$r_said"; return 1; }
    done
    [ -z "${1-}" ] || outside rpm --import "$1" >&2 || return 1
    rm -rf /var/cache/dnf/backotter-* /var/cache/libdnf5/backotter-*   # (dnf's own copies)
}

put_tar() {
    unpack "$1" programs
    install_bundle "$TOP/linux-$ARCH"
}

# install_bundle FOLDER: its bko-backup puts the bundle in TARBALL, with the links.
install_bundle() {
    i_switch=''
    ! part_of "$PACKAGE" || i_switch=--switch
    # shellcheck disable=SC2086 # i_switch: one word or none
    outside "$1/bko-backup" install $i_switch >&2 || ended $? "BackOtter $VERSION isn't installed."
}

# unpack TARBALL FOLDER: its files, whole, in TOP.
unpack() {
    mkdir "$2" && outside tar -C "$2" -xof "$1" >&2 || fail "$1 can't be unpacked."
    TOP=$(echo "$PWD/$2"/*)
    ( cd "$TOP" && sha256sum -c SHA256SUMS ) >/dev/null 2>&1 || fail "$1: its files don't have their sums."
}

# finish KIND: what a killed install left undone, without a download.
root_finish() {
    set_kind "$1"
    [ "$KIND" = tar ] || strangers "$KIND"   # (the same plain programs aren't replaced)
    busy
    whole "$KEPT" || fail "The BackOtter in $KEPT isn't whole. Run this again."
    VERSION=$(version_of "$KEPT")
    [ "$KIND" != tar ] || install_bundle "$KEPT"
    finish
}

# finish: the end of every install.  The daily backups start this copy, then the other copy goes.  On
# stdout: whether this computer has settings.
finish() {
    f_was=$(timer_state)
    for f_file in $SERVICE $CRON; do
        point "$f_file"
        ! grep -qsF "$OTHER/bko-backup run" "$f_file" || fail "$f_file still starts $OTHER/bko-backup. Run this again."
    done
    [ "$f_was" = "$(timer_state)" ] || fail "The daily timer was \"$f_was\" and isn't any more. Run this again."
    if ! other_left "$KIND"; then :
    elif [ "$KIND" = tar ]; then remove_package "$(package_kind)"
    else
        say "The plain programs in $TARBALL are removed: the package takes their place."
        remove_copy
    fi
    # As DI2's packages do, this ends with 0: the install itself is done.
    f_off=''
    works $SERVICE && works $CRON || f_off=yes
    [ "$KIND" != tar ] || [ ! -e /var/lib/backotter/config.json ] || [ -e "${SERVICE%.service}.timer" ] || [ -e $CRON ] ||
        f_off=yes
    [ -z "$f_off" ] || say "BackOtter: this computer's settings are here, but its daily backups are OFF." \
        "To start them again, run: ${SUDO}bko-backup setup"
    if ! in_place "$KIND" "$VERSION"; then
        [ "$KIND" != rpm ] || [ "$(rpm_versions | wc -l)" -le 1 ] || say \
            "rpm lists BackOtter more than once (rpm -q backotter), as after an upgrade that was killed." \
            "Remove the older one: ${SUDO}rpm -e backotter-ITS_VERSION"
        fail "BackOtter $VERSION is in $KEPT, but its install isn't finished. Run this again."
    fi
    [ ! -e "$KEY_FILE" ] || add_source
    [ ! -e /var/lib/backotter/config.json ] || echo settings
}

# updates KIND: a package that is up to date, perhaps by the package manager alone.  That one takes no old key
# out of rpm, and dnf 4 doesn't take the new one for the list by itself.
root_updates() {
    set_kind "$1"
    busy
    VERSION=$(version_of "$KEPT")
    add_source
}

# add_source: from now on the system's own updates bring new versions.  A source file that is there stays
# as it is: it may have the user's changes.
# DECISION(repo-file-by-script): this script adds the source file, and the package owns the key; the
# package's removal takes both away. So installing a package by hand starts nothing. Alternative: the
# package adds both. Default, not asked.
add_source() {
    a_file=$(source_file "$KIND")
    a_state=$(source_state "$KIND")
    [ "$a_state" != - ] || return 0
    a_later="BackOtter $VERSION is installed, but your system doesn't get its updates yet. Run this again."
    [ "$KIND" = deb ] || rpm_keys "$KEY_FILE" || fail "$a_later"
    if [ "$a_state" = none ]; then
        a_new=${a_file%/*}/.${a_file##*/}.bko-new   # (apt says nothing about a name with a dot first)
        source_text >"$a_new" && chmod 644 "$a_new" && sync && mv "$a_new" "$a_file" && sync || fail "$a_later"
    fi
    [ "$KIND" = rpm ] && [ "$(source_state rpm)" = on ] || return 0
    # dnf 4 takes the key for the list only here.  Without it, its automatic updates pass over this source.
    # (With skip_if_unavailable it would say nothing of a list that it can't get.)
    if command -v zypper >/dev/null 2>&1; then outside zypper --non-interactive refresh backotter
    else outside dnf -y '--disablerepo=*' --enablerepo=backotter --setopt=backotter.skip_if_unavailable=0 makecache
    fi >&2 || say "BackOtter's package list couldn't be loaded now (the reason is above). Your system tries it again at its next update."
}

# source_text: the source file, as stick/backotter.sources and stick/backotter.repo have it.
source_text() {
    if [ "$KIND" = deb ]; then
        cat <<END_SOURCE
# BackOtter's updates. Removing the package backotter also removes this file. To stop the updates: Enabled: no
Types: deb
URIs: $ADDRESS/deb/
Suites: stable
Components: main
Signed-By: $KEY_FILE
END_SOURCE
    else
        cat <<END_SOURCE
# BackOtter's updates. Removing the package backotter also removes this file. To stop the updates: enabled=0
[backotter]
name=BackOtter
baseurl=$ADDRESS/rpm/\$basearch/
enabled=1
autorefresh=1
gpgcheck=1
repo_gpgcheck=1
gpgkey=file://$KEY_FILE
metadata_expire=6h
skip_if_unavailable=1
END_SOURCE
    fi
}

timer_state() {
    [ ! -d /run/systemd/system ] || outside systemctl is-enabled bko-backup.timer 2>/dev/null || :
}

# point FILE: if it starts OTHER's program, it starts KEPT's instead.  Written beside it, then
# renamed; the syncs keep a power cut from leaving an empty file once OTHER is gone.
point() {
    p_new=${1%/*}/.${1##*/}.bko-new
    rm -f "${p_new:?}"
    grep -qsF "$OTHER/bko-backup run" "$1" || return 0
    sed "s|$OTHER/bko-backup run|$KEPT/bko-backup run|g" "$1" >"$p_new" && chmod 644 "$p_new" && sync &&
        mv "$p_new" "$1" && sync || fail "$1 couldn't be changed. Run this again."
    [ ! -d /run/systemd/system ] || outside systemctl daemon-reload || fail "Run this again."
    say "The daily backups now start $KEPT/bko-backup."
}

# ---- Root: remove ----

remove_package() {
    case $1 in
        deb) outside env DEBIAN_FRONTEND=noninteractive apt-get -y -o DPkg::Lock::Timeout=600 remove backotter ;;
        rpm)
            if command -v zypper >/dev/null 2>&1; then outside zypper --non-interactive remove backotter
            else outside dnf -y remove backotter
            fi
            ;;
        *) fail "BackOtter's package is here, but not the package manager that this script would use. Remove it with the one that installed it." ;;
    esac >&2 || fail "The package couldn't be removed (the package manager's words are above)."
    ! part_of "$PACKAGE" || fail "$PACKAGE still has BackOtter's files."
    [ "$1" = rpm ] || return 0
    rpm_left
    rmdir "$PACKAGE" /usr/share/licenses/backotter "${KEY_FILE%/*}" 2>/dev/null
    no_keys
}

no_keys() { rpm_keys || say "rpm still has BackOtter's key (the reason is above)."; }

# units_off PROGRAM: what setup wrote to start the daily backups, if it starts PROGRAM.  In this order
# for the reason that stick/backup-package-remove.sh gives: the timer's file first, the service's last.
units_off() {
    u_stopped=''
    if grep -qsF "$1 run" $SERVICE; then
        u_units=${SERVICE%/*}
        rm -f "${u_units:?}/bko-backup.timer" "${u_units:?}/timers.target.wants/bko-backup.timer"
        [ ! -d /run/systemd/system ] || u_said=$(outside systemctl --quiet stop bko-backup.timer 2>&1) || say "$u_said"
        rm -f "${SERVICE:?}" /var/lib/systemd/timers/stamp-bko-backup.timer
        if [ -d /run/systemd/system ]; then
            outside systemctl daemon-reload
            outside systemctl --quiet reset-failed bko-backup.service 2>/dev/null
        fi
        u_stopped=yes
    fi
    if grep -qsF "$1 run" $CRON; then
        rm -f "${CRON:?}"
        u_stopped=yes
    fi
    [ -z "$u_stopped" ] || say "BackOtter: the daily backups are stopped."
}

# remove_copy: the tarball's copy, or what a killed removal or install left of it.
remove_copy() {
    if [ -f /run/backotter/bko-backup.lock ] && command -v flock >/dev/null 2>&1; then
        exec 8</run/backotter/bko-backup.lock   # held to the end: no backup starts meanwhile
        flock -n 8 || stop 4 "A backup, a check or setup has begun. Run this again once it has ended."
    fi
    units_off "$TARBALL/bko-backup"
    for r_link in /usr/local/sbin/bko-backup /usr/local/bin/backotter-get; do
        case $(readlink $r_link) in "$TARBALL"/*) rm -f "${r_link:?}" ;; esac
    done
    # Aside first, in one step, to a name that the next install or removal clears.
    r_aside=${TARBALL%/*}/.backotter.new
    clear "$r_aside"
    if part_of "$TARBALL"; then
        mv "$TARBALL" "$r_aside" || fail "$TARBALL couldn't be removed. Run this again."
    fi
    clear "$r_aside"
    clear "${TARBALL%/*}/.backotter.old"
}

# remove PACKAGE_KIND|none
# DECISION(get-removal-keeps-images): kept rescue images stay, and the command to delete them is
# shown. Alternative: delete them too. Default, not asked.
root_remove() {
    strangers "$1"
    busy
    if [ "$1" != none ]; then remove_package "$1"; fi
    remove_copy
    units_off "$PACKAGE/bko-backup"   # (left by a package whose files were deleted by hand)
    if [ "$1" = none ]; then
        no_keys   # (a package manager alone leaves them)
        # (The package's own script says all this.)
        for r_file in $SERVICE $CRON; do
            [ ! -e "$r_file" ] || say "BackOtter: $r_file wasn't written for this copy and is left as it is." \
                "Check that it still works: it may start nothing now."
        done
        if [ -e /var/lib/backotter/password ]; then
            say "BackOtter: your backups are untouched, and these stay on this computer:" \
                "  /var/lib/backotter    its settings and the password of the backups. This may be" \
                "                        your only copy: without a password nobody can read them." \
                "  /var/log/backotter, /var/cache/backotter    logs and a cache"
        elif [ -d /var/lib/backotter ]; then
            say "BackOtter: these stay on this computer:" \
                "  /var/lib/backotter, /var/log/backotter, /var/cache/backotter"
        fi
    fi
    tidy
    for r_file in "$CACHE"/*/*.img; do
        [ -f "$r_file" ] || continue
        r_kb=$(du -sk "$CACHE")
        r_kb=${r_kb%%[!0-9]*}
        say "The rescue images stay in $CACHE ($((r_kb * 1024 / 1000000)) MB)." "To delete them: ${SUDO}rm -r $CACHE"
        break
    done
}

# ---- Root: the rescue image ----

# image FROM NAME VERSION OLDER: from the user's folder to CACHE/VERSION, with the release's list and
# signature beside it, by which it can be checked later (bko-backup stick write finds it by these names).
root_image() {
    signed_list "$1" "$4"
    listed image "$2" "$3"
    take "$1" "$2" 1
    taken_signed "$2"
    mkdir -m 700 new && mv "$2" latest.json latest.json.minisig new/ && chmod 644 new/* && sync ||
        fail "The image couldn't be put in its folder. Run this again."
    clear "$CACHE/$3"
    mv new "$CACHE/$3" && sync || fail "The image couldn't be put in its folder. Run this again."
    keep_two "$3"
}

# image-kept FROM NAME VERSION OLDER: whether the kept one is good; prints kept or gone.  It is
# checked by the list beside it.  If that no longer holds (the key was changed, or a renewal was cut),
# by the new list, which then takes its place.
root_image_kept() {
    signed_list "$1" "$4"
    listed image "$2" "$3"
    k_sum=$F_SUM k_fresh=$LIST k_status=0
    cd "$CACHE" || fail "Nothing was changed."   # (verify-release takes no path with ".." in it)
    if LIST=$(verify --older --list "$3/latest.json" "$3/$2" 2>/dev/null) && pick image linux "$ARCH" &&
        [ "$F_NAME $F_SUM" = "$2 $k_sum" ]; then :
    else
        LIST=$k_fresh
        verify --older .work/latest.json "$3/$2" >/dev/null || k_status=$?
        if [ $k_status = 1 ]; then
            clear "$CACHE/$3"
            say "The kept image was damaged, and is removed."
            echo gone
            return
        fi
        [ $k_status = 0 ] || ended $k_status "Nothing was changed."
        for k_file in latest.json latest.json.minisig; do
            cp ".work/$k_file" "$3/$k_file.new" && chmod 644 "$3/$k_file.new" || fail "Run this again."
        done
        sync && mv "$3/latest.json.new" "$3/latest.json" &&
            mv "$3/latest.json.minisig.new" "$3/latest.json.minisig" && sync || fail "Run this again."
    fi
    keep_two "$3"
    echo kept
}

# keep_two VERSION: the image just used, and the newest other one.  (By its name, not its time: the
# clock may be wrong.)
keep_two() {
    touch "$CACHE/$1" || fail "Run this again."
    k_other=''
    # shellcheck disable=SC2045 # only version numbers are used
    for k_dir in $(ls -1t "$CACHE"); do
        is_version "$k_dir" && [ -d "$CACHE/$k_dir" ] && [ "$k_dir" != "$1" ] || continue
        [ -n "$k_other" ] || { k_other=$k_dir; continue; }
        clear "$CACHE/$k_dir"
        say "The older rescue image $k_dir is removed."
    done
}

# ---- Root: try it ----

# try-start PRINT installed | FROM NAME SUM: the programs and this computer's layout, in .work/try.
# With PRINT the layout is printed too.  Ends with 0, or with 3 when the layout can't be read; the
# folder then stays for the shell, and try-end removes it.
root_try() {
    mkdir try || fail "Nothing was changed."
    if [ "$2" = installed ]; then
        if whole "$PACKAGE"; then t_folder=$PACKAGE; else t_folder=$TARBALL; fi
        t_then='layout.json is then removed.'
    else
        take "$2" "$3" 2
        taken_sum "$3" "$4"
        unpack "$3" try/programs
        t_folder=$TOP/linux-$ARCH
        t_then='the programs and layout.json are then removed.'
    fi
    t_status=0
    outside "$t_folder/bko-holt" dump >try/layout.json || t_status=$?
    [ $t_status != 126 ] || ended 126
    if [ $t_status != 0 ]; then
        say "BackOtter can't read this computer's disk layout (the reason is above)."
        t_status=3
    fi
    [ -z "$1" ] || cat try/layout.json
    # The shell holds the lock, so that no other run clears its folder, and starts in root's home, so
    # that nothing made in it lands in the folder.
    cat >try/shell <<END_SHELL || fail "Nothing was changed."
trap : INT QUIT
exec 9>>'$CACHE/.lock'
! command -v flock >/dev/null 2>&1 || flock -n 9 || { echo 'Another backotter-get is at work.' >&2; exit 4; }
PATH='$t_folder':$PATH HOME=$HOME
export PATH HOME
unset XDG_CONFIG_HOME XDG_CACHE_HOME
cd
cat <<'END_HINTS'
You are root in this shell. Type exit to leave it; $t_then
  less $CACHE/.work/try/layout.json   this computer's disks, as a backup keeps them
  rustic-bko -r /mnt/DRIVE/try --no-cache init       a trial backup: a new repository on a drive of yours
  rustic-bko -r /mnt/DRIVE/try --no-cache backup /etc     back up a folder to it
A backup of the whole computer needs an install and setup.
END_HINTS
( umask 022; exec /bin/sh 9>&- )
exit 0
END_SHELL
    KEEP=yes
    exit $t_status
}
{ root_main "$@" </dev/null; }
END_ROOT
}

# as_root WHY ACTION ARG...
as_root() {
    say "As root: $1."
    shift
    # shellcheck disable=SC2086 # ROOT_BY: one word or none
    root_code | $ROOT_BY /bin/sh -s -- "$ROOT_BY" "$ADDRESS" "$@"
    a_status=$?
    case $a_status in
        0 | 3 | 4 | 130) return "$a_status" ;;
        9) ;;
        1)
            # (Debian with a root password: sudo is there, but the user isn't in its group.)
            say "$ROOT_BY didn't let you become root (its reason is above). Become root another way (su -), then run this again:" \
                "  $AGAIN"
            ;;
        *) say "Root's step ended early (status $a_status). Run this again." ;;
    esac
    return 1
}

# as_root_here WHY PROGRAM ARG...: one of root's own programs, with the terminal.
as_root_here() {
    say "As root: $1."
    shift
    # shellcheck disable=SC2086 # ROOT_BY: one word or none
    ( umask 022; exec 8>&-; exec $ROOT_BY "$@" ) </dev/tty
}

# DECISION(get-no-sudo): without sudo, doas and run0, root runs the script again, and it then
# downloads as root too. Alternative: print each of root's commands. Default, not asked.
need_root() {
    [ -z "$ROOT_BY" ] && [ "$(id -u)" != 0 ] || return 0
    fail "BackOtter needs root for this, and sudo, doas and run0 aren't here. Become root (su -), then run this again:" \
        "  $AGAIN" "(It then downloads as root too.)"
}

# ---- Questions ----

# ask QUESTION DEFAULT: 0 for yes.  The end of input is no.
ask() {
    while :; do
        printf '%s ' "$1" >&2
        read -r a_answer </dev/tty || { say ''; return 1; }
        case ${a_answer:-$2} in
            [Yy] | [Yy][Ee][Ss]) return 0 ;;
            [Nn] | [Nn][Oo]) return 1 ;;
        esac
    done
}

# go_on QUESTION DEFAULT: ends the script when the answer is no.
# DECISION(get-yes-is-small): --yes says yes to "Go on?" and "Finish it?" only; it starts no setup,
# changes no kind and gets no image after an install. Alternative: yes to everything. Default, not asked.
go_on() {
    [ -z "$YES" ] || return 0
    [ -n "$TTY" ] || stop 2 "There is no terminal to ask on. To go on without a question, add --yes. Nothing was changed."
    ask "$1" "$2" || stop 0 "Nothing was changed."
}

# ---- What this computer is ----

os_release() {
    for o_file in /etc/os-release /usr/lib/os-release; do
        [ -r $o_file ] || continue
        sed -n "s/^$1=//p" $o_file | sed -n '1{s/^["'\'']//;s/["'\'']$//;p;}' | tr -d '[:cntrl:]'
        return
    done
}

# refused_system: the code of a system that bko-backup setup refuses (backup/src/special.rs).
refused_system() {
    r_id=$(os_release ID)
    r_virt=$(systemd-detect-virt --container 2>/dev/null)
    case $r_virt in '' | none) ;; *) echo container; return ;; esac
    if [ -e /run/.containerenv ] || [ -e /.dockerenv ]; then echo container
    elif [ "$r_id" = deepin ]; then echo deepin
    elif [ -e /run/ostree-booted ] || grep -qs '^composefs[^ ]* / overlay ' /proc/self/mounts; then echo ostree
    elif [ -e /usr/share/abroot/abroot.json ] || [ -e /etc/abroot/abroot.json ]; then echo abroot
    elif [ "$r_id" = steamos ]; then echo steamos
    elif [ "$r_id" = org.gnome.os ] || [ "$r_id" = kde-linux ]; then echo sysupdate
    elif [ -e /etc/DISTRO_SPECS ] || [ -e /etc/rc.d/PUPSTATE ]; then echo puppy
    elif [ -e /etc/kernel/proxmox-boot-uuids ]; then echo proxmox_boot
    elif [ -e /data/freenas-v1.db ] && [ -e /usr/local/bin/truenas-grub.py ]; then echo truenas
    elif [ "$r_id" = ubuntu-core ]; then echo snapcore
    elif [ "$r_id" = nixos ] || [ "$r_id" = guix ]; then echo "$r_id"
    elif [ "$r_id" = qubes ] || [ "$r_id" = zimaos ]; then echo raw_volume
    fi
}

# refused_name: that system in words.  Where os-release names only the system that it is built on, they
# are bko-backup's own.
refused_name() {
    case $(refused_system) in
        '') ;;
        container) echo "a container" ;;
        proxmox_boot) echo "Proxmox with proxmox-boot-tool" ;;
        truenas) echo "TrueNAS" ;;
        *) echo "$NAME" ;;
    esac
}

# immutable: a package can't be installed here, or would be lost.
immutable() {
    [ ! -e /usr/sbin/transactional-update ] && [ ! -e /usr/bin/transactional-update ] || return 0
    for i_dir in /usr/libexec /usr /; do
        i_options=$(sed -n "s|^[^ ]* $i_dir [^ ]* \([^ ]*\) .*|\1|p" /proc/self/mounts | sed -n '$p')
        [ -n "$i_options" ] || continue
        case ,$i_options, in *,ro,*) return 0 ;; esac
        return 1
    done
    return 1
}

# look: what is installed.  HAVE: package, tarball, both or none; P_VERSION and T_VERSION; HERE, the
# higher of them; WHOLE: yes when a whole one is there; MANAGER: package_kind's answer.
look() {
    P_VERSION='' T_VERSION='' WHOLE='' HAVE=none MANAGER=$(package_kind)
    if part_of "$PACKAGE"; then
        HAVE=package
        if whole "$PACKAGE"; then WHOLE=yes P_VERSION=$(version_of "$PACKAGE"); else P_VERSION=$(package_version "$MANAGER"); fi
    fi
    if part_of "$TARBALL"; then
        if [ $HAVE = none ]; then HAVE=tarball; else HAVE=both; fi
        if whole "$TARBALL"; then WHOLE=yes T_VERSION=$(version_of "$TARBALL"); fi
    fi
    HERE=$(printf '%s\n' "$P_VERSION" "$T_VERSION" | highest)
}

# what_is_here: in words.
what_is_here() {
    case $HAVE in
        none) echo 'not installed' ;;
        package) echo "${HERE:-a damaged one} is here, the package" ;;
        tarball) echo "${HERE:-a damaged one} is here, the plain programs in $TARBALL" ;;
        both) echo "here twice, the package (${P_VERSION:-damaged}) and the plain programs in $TARBALL (${T_VERSION:-damaged})" ;;
    esac
}

# ---- Downloads ----

# own FILE: it isn't there, or is a plain file of the caller's own.
own() {
    [ -e "$1" ] || [ -L "$1" ] || return 0
    [ -n "$(find "$1" -prune -type f -user "$(id -u)" 2>/dev/null)" ] ||
        fail "$1 is there and isn't a plain file of yours. Move it away, then run this again."
}

# hold: one script at a time in a folder, by the file open as 8.  (Only status 1 means "taken".)
hold() {
    ! command -v flock >/dev/null 2>&1 || flock -n 8 || [ $? -ne 1 ] ||
        stop 4 "Another backotter-get is downloading now. Nothing was changed: run this again once it has ended."
}

# open_downloads: D, where downloads for root go.  As root itself a folder of root's: sudo may keep
# the user's HOME, where that user could put a link.
open_downloads() {
    [ -z "$D" ] || return 0
    if [ "$(id -u)" = 0 ]; then
        D=$CACHE/.download
        make_cache "$D"
    else
        [ -n "${XDG_CACHE_HOME:-${HOME-}}" ] || fail "HOME isn't set, so there is no folder to download to."
        D=${XDG_CACHE_HOME:-$HOME/.cache}/backotter
        mkdir -p "$D" || fail "$D is needed for the download."
    fi
    own "$D/.lock"
    exec 8>"$D/.lock"
    hold
    [ -z "$LIST" ] || sweep
}

# sweep: files of other releases in D.
sweep() {
    for s_file in "$D"/backotter*; do
        s_name=${s_file##*/}
        case $LIST in *" ${s_name%.part} "*) ;; *) rm -f "${s_file:?}" ;; esac
    done
}

size_of() { if [ -f "$1" ]; then echo $(($(wc -c <"$1"))); else echo 0; fi; }
right() { # FILE SIZE SUM
    [ -f "$1" ] && [ "$(size_of "$1")" = "$2" ] && r_sum=$(sha256sum <"$1") && [ "${r_sum%% *}" = "$3" ]
}

# most BYTES COMMAND...: a file that COMMAND writes can't get much bigger than that.  (ulimit counts
# 512 bytes as one.)
most() (
    m_blocks=$(($1 / 512 + 1))
    shift
    trap '' XFSZ   # a write error instead of a signal
    ulimit -f "$m_blocks" 2>/dev/null || :
    exec "$@"
)

# get URL FILE BYTES: with curl or wget; goes on where FILE ends.  A server that can't do that: from the
# start.  One that sends more than BYTES would fill the disk: that ends the script.
get() {
    case $1 in
        https://*) ;;
        *) [ -n "$BASE" ] || fail "$1 isn't an https address. Nothing was used." ;;
    esac
    g_had=$(size_of "$2")
    if command -v curl >/dev/null 2>&1; then
        g_proto='=https' g_show=-sS
        [ -z "$BASE" ] || g_proto='=http,https'
        [ ! -t 2 ] || g_show=--progress-bar
        g_code=$(most "$3" curl -fL --retry 3 --proto "$g_proto" --proto-redir "$g_proto" "$g_show" -C - -o "$2" -w '%{http_code}' "$1")
        g_status=$?
        not_more "$2" "$3"
        [ "$g_status" != 0 ] || return 0
        case $g_status:$g_code in 33:* | 36:* | *416) ;; *) return 1 ;; esac
    elif command -v wget >/dev/null 2>&1; then
        # GNU's -q hides errors too; busybox's shows them, and has no -nv.
        g_quiet=''
        if [ -t 2 ]; then :; elif wget --version >/dev/null 2>&1; then g_quiet=-nv; else g_quiet=-q; fi
        # shellcheck disable=SC2086 # g_quiet: one word or none
        most "$3" wget $g_quiet -c -O "$2" "$1"
        g_status=$?
        not_more "$2" "$3"
        [ "$g_status" != 0 ] || return 0
        say "wget ended with status $g_status."
        # GNU's says 1 when it can't go on; busybox's starts over by itself, and says 1 for everything.
        [ "$g_status" = 1 ] && wget --version >/dev/null 2>&1 || return 1
    else
        fail "This needs curl or wget. Install one, then run this again."
    fi
    [ "$g_had" -gt 0 ] || return 1
    say "The server can't go on with a part. Getting it whole."
    rm -f "${2:?}"
    get "$1" "$2" "$3"
}
not_more() { # FILE BYTES
    [ "$(size_of "$1")" -gt "$2" ] || return 0
    rm -f "${1:?}"
    n_name=${1##*/}
    fail "${n_name%.part} isn't the released file: the server sent more than it should. Nothing was used."
}

# fetch URL NAME SIZE SUM FOLDER TIMES: the file, whole and right, in FOLDER.  TIMES: how often root
# will need its size in CACHE.
# (A test's files are at BASE, each in its version's folder as on the site.)
fetch() {
    f_file=${5:?}/${2:?}
    own "$f_file"
    own "$f_file.part"
    if right "$f_file" "$3" "$4"; then
        say "$2 was downloaded already."
        return 0
    fi
    rm -f "${f_file:?}"
    [ -z "$BASE" ] || set -- "$BASE/$F_VERSION/$2" "$2" "$3" "$4" "$5" "$6"
    f_again=''
    while :; do
        f_have=$(size_of "$f_file.part")
        [ "$f_have" -le "$3" ] || { rm -f "${f_file:?}.part"; f_have=0; }
        f_here=$((($3 - f_have) / 1024 + 32768))
        if [ "$6" -gt 0 ]; then
            f_root=$(($3 / 1024 * $6 + 32768)) f_place=$CACHE
            while [ ! -d "${f_place:=/}" ]; do f_place=${f_place%/*}; done
            free_in "$5"
            f_fs=$FS
            free_in "$f_place"
            if [ "$f_fs" = "$FS" ]; then f_here=$((f_here + f_root)); else room "$2" "$f_place" "$f_root"; fi
        fi
        room "$2" "$5" "$f_here"
        if [ "$f_have" -lt "$3" ]; then
            get "$1" "$f_file.part" "$3" ||
                fail "$2 couldn't be downloaded (the reason is above). Nothing was changed. Run this again: it goes on where it stopped."
        fi
        ! right "$f_file.part" "$3" "$4" || break
        rm -f "${f_file:?}.part"
        [ "$f_have" -gt 0 ] && [ -z "$f_again" ] || fail "$2 isn't the released file. Nothing was used."
        f_again=yes
        say "The part that was here is wrong. Getting it whole."
    done
    mv "$f_file.part" "$f_file" || fail "$2 couldn't get its name. Run this again."
}

# get_list: LIST, R_NUMBER, R_VERSION, R_DATE and MODE.  An installed BackOtter checks the signed list, as root
# (MODE signed); without one, the lines in this script hold (MODE sum).
get_list() {
    if [ -n "$WHOLE" ]; then
        need_root
        open_downloads
        g_from=${BASE:-https://kotter.dev/release}${VERSION:+/$VERSION}
        for g_name in latest.json latest.json.minisig; do
            own "$D/$g_name"
            rm -f "${D:?}/$g_name"
            get "$g_from/$g_name" "$D/$g_name" 1048576 ||
                fail "The list of BackOtter${VERSION:+ $VERSION} couldn't be downloaded (the reason is above). Nothing was changed."
        done
        LIST=$(as_root "checking the release's signature with the BackOtter that is installed" \
            release "$D" "${VERSION:-latest}") || exit $?
        MODE=signed
    else
        LIST=$(release_lines)
        [ -n "$LIST" ] || stop 3 "This copy of backotter-get can't check a download by itself, and no working BackOtter is installed here to do it. Use the script from the site: $SITE"
        MODE=sum
    fi
    read -r g_word R_NUMBER R_VERSION R_DATE <<END_LIST
$LIST
END_LIST
    [ "$g_word" = release ] && is_version "$R_VERSION" || fail "The list of the release has no first line. Nothing was used."
    if [ "$MODE" = sum ] && [ -n "$VERSION" ] && [ "$VERSION" != "$R_VERSION" ]; then
        stop 3 "This script can check only BackOtter $R_VERSION on a first install. For $VERSION, use that version's own script: curl -fsSL https://kotter.dev/release/$VERSION/sh | sh"
    fi
    [ -z "$D" ] || sweep
}

# downloaded_done: root has it, or a run that was cut had already given it to root.
downloaded_done() { [ -z "$D" ] || rm -f "${D:?}/$F_NAME" "${D:?}/$F_NAME.part"; }

mb() { echo $((($1 + 999999) / 1000000)); }

# ---- Install ----

do_install() {
    need_arch
    i_refused=$(refused_name)
    [ -z "$i_refused" ] || stop 3 "BackOtter can't back up this system yet: $i_refused. Nothing was installed." \
        "You can still get the rescue image, or try BackOtter's programs:" "  $(again image)" "  $(again try)"
    look
    choose_kind
    need_root
    get_list
    pick "$KIND" linux "$ARCH" || fail "BackOtter $R_VERSION has no .$KIND file for $ARCH. Nothing was changed."
    i_new=$F_VERSION i_whole='' i_no_source='' i_there=$T_VERSION
    [ "$KIND" = tar ] || i_there=$P_VERSION
    if [ "$i_there" = "$i_new" ] && whole "$FOLDER" && key_fits "$KIND"; then
        if ! in_place "$KIND" "$i_new" || other_left "$KIND" || ! works "$SERVICE" || ! works "$CRON"; then :
        elif [ -e "$KEY_FILE" ] && [ "$(source_state "$KIND")" = none ]; then i_no_source=yes
        else
            case $KIND:$(source_state "$KIND") in
                rpm:o*) [ ! -e "$KEY_FILE" ] || as_root "putting the key of BackOtter's updates in place" updates rpm || exit $? ;;
            esac
            say "BackOtter $i_new of $R_DATE is up to date."
            downloaded_done
            offer_image
            return
        fi
        i_whole=yes
    fi
    [ "$KIND$i_whole" = taryes ] || strangers "$KIND"

    say "This computer: $NAME, $ARCH."
    i_question='Go on? [Y/n]' i_default=y i_older=no
    [ -z "$VERSION" ] || i_older=yes
    i_why="finishing the install of BackOtter $i_new"
    if [ -n "$i_no_source" ]; then
        say "BackOtter $i_new is here, but your system doesn't get its new versions yet."
        i_question="Add them to your system's updates? [Y/n]" i_why="adding BackOtter to your system's updates"
    elif [ -n "$i_whole" ]; then
        say "BackOtter $i_new is here, but its install didn't finish."
        i_question='Finish it? [Y/n]'
    elif [ -n "$HERE" ] && [ -n "$VERSION" ] && lower "$i_new" "$HERE"; then
        say "$i_new is older than the BackOtter here ($HERE). It may not read the newer settings."
        i_question='Go on? [y/N]' i_default=n
    fi
    if [ -n "$i_whole" ] && { [ "$KIND" = tar ] || package_good "$KIND" "$i_new"; }; then
        [ -n "$c_asked" ] || go_on "$i_question" y
        i_said=$(as_root "$i_why" finish "$KIND") || exit $?
        downloaded_done
    else
        [ "$HAVE" = none ] || say "BackOtter: $(what_is_here)."
        i_how="in $TARBALL" i_what="the plain programs"
        if [ "$KIND" = tar ]; then need_tar; else i_how="with $c_manager" i_what="a .$KIND package"; fi
        [ "$(source_state "$KIND")" != none ] ||
            i_how="$i_how, and adds BackOtter to your system's updates ($(source_file "$KIND"))"
        say "BackOtter $i_new of $R_DATE, $i_what, $(mb "$F_SIZE") MB. You download it, it is checked, then root installs it $i_how."
        go_on "$i_question" "$i_default"
        open_downloads
        i_times=1
        [ "$KIND" != tar ] || i_times=3
        fetch "$F_URL" "$F_NAME" "$F_SIZE" "$F_SUM" "$D" "$i_times"
        set -- install "$KIND" "$D" "$F_NAME" "$i_new" "$i_older" "$MODE"
        [ "$MODE" = signed ] || set -- "$@" "$F_SUM" "$R_NUMBER"
        i_said=$(as_root "installing BackOtter $i_new" "$@") || exit $?
        downloaded_done
    fi

    if [ "$HAVE" = none ]; then
        first_words
    elif { [ -e "${SERVICE%.service}.timer" ] && works "$SERVICE"; } || { [ -e "$CRON" ] && works "$CRON"; }; then
        say "BackOtter $i_new is installed. Your settings and daily backups go on."
    else
        say "BackOtter $i_new is installed."
    fi
    [ "$HAVE" = none ] || package_note
    [ "$i_default" = y ] ||
        say "Run now: ${SUDO}bko-backup status. If it stops with an error about config.json, run setup again."
    offer_image
}

need_arch() { [ -n "$ARCH" ] || stop 3 "BackOtter runs on x86_64 and aarch64 computers. This one is $(uname -m)."; }

need_tar() {
    command -v tar >/dev/null 2>&1 || fail "This needs tar, to unpack the programs. Install it, then run this again."
}

# choose_kind: KIND (deb, rpm or tar) and its FOLDER; c_manager; c_asked, when "which one" was asked.
# DECISION(get-keeps-the-kind): the tarball's copy stays one unless the user says so, also where a
# package fits; at a terminal it is asked, and the default is yes: a package's new versions come with
# the system's updates. Alternative: default no. Default, not asked.
choose_kind() {
    c_kind=$KIND c_fits=$MANAGER c_asked=''
    ! immutable || c_fits=none
    case ${c_kind:-$HAVE} in
        package) c_kind=package ;;
        tarball)
            if [ -z "$c_kind" ] && [ "$c_fits" != none ] && [ -n "$TTY" ] && [ -z "$YES" ] &&
                ask "A package for this system exists too. New versions then come with your system's updates. Switch to it? [Y/n]" y; then
                c_kind=package
            else
                c_kind=tarball
            fi
            ;;
        both)
            [ -n "$TTY" ] && [ -z "$YES" ] ||
                stop 3 "BackOtter is installed twice. Say --package or --tarball for the one to keep. Nothing was changed."
            say "BackOtter is $(what_is_here)."
            c_kind=package c_asked=yes
            ask "Keep the package? (No keeps the plain programs.) [Y/n]" y || c_kind=tarball
            ;;
        none) c_kind=package; [ "$c_fits" != none ] || c_kind=tarball ;;
    esac
    KIND=tar FOLDER=$TARBALL
    [ "$c_kind" != tarball ] || return 0
    [ "$c_fits" != none ] ||
        stop 3 "No package of BackOtter fits this system: it needs apt-get, dnf or zypper, and a /usr that can be changed. Nothing was changed." \
            "To install the plain programs: $(again 'install --tarball')"
    KIND=$c_fits FOLDER=$PACKAGE c_manager=apt-get
    [ "$KIND" = deb ] || { c_manager=dnf; ! command -v zypper >/dev/null 2>&1 || c_manager=zypper; }
}

# first_words: after a first install, or the first one after a removal.
first_words() {
    f_yet=' Nothing is backed up yet.'
    [ "$i_said" != settings ] || f_yet=''   # (there may be backups from before a removal)
    say "BackOtter $i_new is installed.$f_yet"
    package_note
    f_offer='Set up backups of this computer now? You need a drive or a server for them. [Y/n]'
    [ "$i_said" != settings ] || f_offer='Start the daily backups again? Setup asks for the same drive or server. [Y/n]'
    if [ -n "$TTY" ] && [ -z "$YES" ] && ask "$f_offer" y; then
        trap : INT   # (it is setup's own meanwhile)
        as_root_here "setting up the backups" "$FOLDER/bko-backup" setup
        f_status=$?
        trap 'exit 130' INT
        [ "$f_status" = 0 ] || stop "$f_status" "Setup didn't finish. To run it again: ${SUDO}bko-backup setup" \
            "The rescue image: backotter-get image"
    else
        say "To set up backups: ${SUDO}bko-backup setup"
    fi
}

# package_note: how a package's new versions come.
# DECISION(older-version-not-held): an older version that was asked for lasts until the system's next
# update, and this says how to stop that. Alternative: hold it (apt-mark hold, zypper addlock; dnf 4 needs a
# plugin for it). Default, not asked.
package_note() {
    [ "$KIND" != tar ] || return 0
    p_file=$(source_file "$KIND") p_off=enabled=0
    [ "$KIND" != deb ] || p_off='Enabled: no'
    case $(source_state "$KIND"):$VERSION in
        on:) say "New versions come when you update your system. The rescue image doesn't: then run backotter-get image." ;;
        on:*) say "Your system's next update brings the newest version again. To stay with $i_new, write \"$p_off\" in $p_file." ;;
        off:*)
            turned_off "$KIND" "$p_file" || p_file=$(grep -ls '^\[backotter]' /etc/dnf/repos.override.d/*.repo | sed -n '$p')
            say "BackOtter's updates are turned off in $p_file. To upgrade, run backotter-get install."
            ;;
        *) say "New versions don't come with your system's updates. To upgrade, run backotter-get install." ;;
    esac
}

# ---- The rescue image ----

# offer_image: after an install.  After a first one the signed list is fetched only on a yes.
offer_image() {
    if [ -z "$TTY" ] || [ -n "$YES" ]; then
        say "The rescue image: backotter-get image"
        return
    fi
    if [ "$MODE" = signed ]; then cache_image offer; return; fi
    pick image linux "$ARCH" || { say "There is no rescue image for $ARCH yet."; return; }
    image_question || return 0
    look
    get_list
    cache_image asked
}

image_question() {
    ask "The rescue image starts this computer when its own disk can't. It is $(mb "$F_SIZE") MB. Download it? [Y/n]" y ||
        { say "To get it later: backotter-get image"; return 1; }
}

# cache_image [offer | asked]: this computer's own image, in CACHE.  LIST is the signed one.
cache_image() {
    pick image linux "$ARCH" || { say "There is no rescue image for $ARCH yet."; return; }
    c_older=no
    [ -z "$VERSION" ] || c_older=yes
    case $LIST in
        *"
kept $F_VERSION $F_NAME"*)
            [ "${1-}" != offer ] || return 0
            c_said=$(as_root "checking the rescue image that is kept here" image-kept "$D" "$F_NAME" "$F_VERSION" "$c_older") || exit $?
            if [ "$c_said" = kept ]; then
                downloaded_done
                say "The rescue image $F_VERSION is here already, and checked."
                write_stick
                return
            fi
            ;;
    esac
    case ${1-} in
        asked) ;;
        offer) image_question || return 0 ;;
        *) go_on "The rescue image starts this computer when its own disk can't. It is $(mb "$F_SIZE") MB. Download it? [Y/n]" y ;;
    esac
    fetch "$F_URL" "$F_NAME" "$F_SIZE" "$F_SUM" "$D" 1
    as_root "putting the rescue image in $CACHE" image "$D" "$F_NAME" "$F_VERSION" "$c_older" || exit $?
    downloaded_done
    write_stick
}

# write_stick: the image kept here, on a USB stick.  bko-backup asks for the word ERASE itself.
# DECISION(get-stick-asks): with a terminal and without --yes it asks, default no; else it prints the
# command. Alternative: --yes starts it. Default, not asked.
write_stick() {
    w_image=$CACHE/$F_VERSION/$F_NAME w_in=$TARBALL
    ! whole "$PACKAGE" || w_in=$PACKAGE
    say "Kept only here, the image is no help when this computer's disk fails: it belongs on a USB stick."
    if ! "$w_in/bko-backup" --help 2>/dev/null | grep -q 'stick write'; then
        say "The BackOtter here can't write a stick yet. Upgrade it, then run this again: backotter-get install"
        return 0
    fi
    w_later="To write a stick later: ${SUDO}bko-backup stick write $w_image"
    if [ -z "$TTY" ] || [ -n "$YES" ] ||
        ! ask "Write it to a USB stick now? That erases the stick. Plug it in first. [y/N]" n; then
        say "$w_later"
        return 0
    fi
    trap : INT   # (it is bko-backup's own meanwhile)
    as_root_here "writing the USB stick" "$w_in/bko-backup" stick write "$w_image"
    w_status=$?
    trap 'exit 130' INT
    case $w_status in 0) return 0 ;; 5) exit 1 ;; esac   # (5: the stick is good, and it said what to do)
    stop "$w_status" "$w_later"
}

do_image() {
    WHOLE=''
    if [ -n "$LINUX" ]; then
        look
    elif [ -z "$PLATFORM" ] || [ -z "$WANT_ARCH" ]; then
        stop 2 "This is $(uname -s): say which image, with --platform and --arch."
    fi
    d_platform=${PLATFORM:-linux} d_arch=${WANT_ARCH:-$ARCH}
    [ -n "$d_arch" ] || stop 3 "There is no rescue image for $(uname -m). For another computer, add --arch."
    if [ -n "$WHOLE" ] && [ -z "$TO" ] && [ "$d_platform $d_arch" = "linux $ARCH" ]; then
        get_list
        cache_image
    else
        plain_image
    fi
}

# plain_image: an image as a file in a folder, the current one or --to's.
# DECISION(get-image-to-a-folder): without BackOtter installed, or for another system, the image is a
# plain file in the user's folder. Alternative: root's cache, which nothing would use or clean then.
# Default, not asked.
plain_image() {
    p_folder=$(cd -P -- "${TO:-.}" && pwd -P) || fail "The folder can't be used."
    if [ "$(id -u)" = 0 ]; then
        closed_up "$p_folder" ||
            stop 3 "Other users can change $p_folder, so root doesn't download there. Name a folder of root's with --to."
    fi
    get_list
    pick image "$d_platform" "$d_arch" || { say "There is no rescue image for $d_platform on $d_arch yet."; return; }
    p_file=$p_folder/$F_NAME
    own "$p_file"
    if right "$p_file" "$F_SIZE" "$F_SUM"; then
        say "$p_file is here already, and checked."
    else
        [ ! -e "$p_file" ] || fail "$p_file is there, and isn't the released file. Move it away, then run this again."
        go_on "The rescue image starts a computer when its own disk can't. It is $(mb "$F_SIZE") MB, and goes to $p_folder. Download it? [Y/n]" y
        exec 8<"$p_folder"
        hold
        fetch "$F_URL" "$F_NAME" "$F_SIZE" "$F_SUM" "$p_folder" 0
        say "The rescue image is $p_file, and checked."
    fi
    case $F_NAME in *.xz) say "Unpack it with: xz -d $F_NAME" ;; esac
    say "It is no help on the disk of the computer that fails: write it to a USB stick, with a tool you know. That erases the stick."
    [ "$d_platform $d_arch" != "linux $ARCH" ] ||
        say "BackOtter can write the stick itself once it is installed: backotter-get image"
}

# ---- Try it ----

# DECISION(get-try-shell): "try it" also offers a root shell with the programs, asked first.
# Alternative: show only the disk layout. Default, not asked.
do_try() {
    need_arch
    look
    need_root
    t_print=''
    [ -n "$TTY" ] && [ -z "$YES" ] || t_print=print
    if [ -n "$WHOLE" ]; then
        set -- "reading this computer's disk layout" try-start "$t_print" installed
        t_shell='Open a shell as root to try the programs? [Y/n]'
    else
        need_tar
        get_list
        pick tar linux "$ARCH" || fail "BackOtter $R_VERSION has no programs for $ARCH."
        say "This computer: $NAME, $ARCH." \
            "BackOtter $F_VERSION of $R_DATE, the plain programs, $(mb "$F_SIZE") MB. You download it, it is checked, and nothing is installed."
        go_on 'Go on? [Y/n]' y
        open_downloads
        fetch "$F_URL" "$F_NAME" "$F_SIZE" "$F_SUM" "$D" 2
        set -- "unpacking the programs in a folder that only root can change" try-start "$t_print" "$D" "$F_NAME" "$F_SUM"
        t_shell='Open a shell as root to try the programs? They are removed when you leave it. [Y/n]'
    fi
    TRYING=yes
    as_root "$@"
    t_status=$?
    case $t_status in
        0) say "BackOtter can read this computer's disk layout." ;;
        3) ;;
        *) TRYING=''; exit "$t_status" ;;
    esac
    [ -n "$WHOLE" ] || downloaded_done
    if [ -z "$t_print" ] && ask "$t_shell" y; then
        trap : INT   # (it is the shell's own meanwhile)
        as_root_here "a shell to try the programs" /bin/sh "$CACHE/.work/try/shell"
        trap 'exit 130' INT
    fi
    TRYING=''
    as_root "removing what was made for the trial" try-end || exit $?
    exit "$t_status"
}

# ---- Remove ----

do_remove() {
    look
    r_package=none r_what=''
    if part_of "$PACKAGE" || package_known "$MANAGER"; then
        r_package=$MANAGER
        [ "$HAVE" != none ] || HAVE=package
        [ "$MANAGER" != none ] || stop 3 "BackOtter's package is here, but not the package manager that this script would use. Remove it with the one that installed it. Nothing was changed."
    fi
    case $HAVE in
        package) r_what="the package" ;;
        tarball) r_what="the plain programs in $TARBALL" ;;
        both) r_what="both the package and the plain programs in $TARBALL" ;;
        none)
            for r_file in "$SERVICE" "$CRON"; do
                case $(starts "$r_file") in "$TARBALL"/* | "$PACKAGE"/*) r_what=left ;; esac
            done
            [ -z "$(rpm_ours)" ] || r_what=left
            [ -n "$r_what" ] || other_left deb || stop 0 "BackOtter isn't installed here."
            r_what="what is left of it here"
            ;;
    esac
    strangers "$r_package"
    need_root
    say "This removes BackOtter${HERE:+ $HERE} ($r_what). Its daily backups stop." \
        "Your backups stay, and so do the settings, the password and the logs."
    go_on 'Go on? [y/N]' n
    as_root "removing BackOtter" remove "$r_package" || exit $?
    say "BackOtter is removed."
}

# ---- The menu, and the start ----

do_menu() {
    [ -n "$TTY" ] || { usage; exit 2; }
    look
    m_install='Install BackOtter' m_try='' m_remove='' m_refused=$(refused_name)
    [ $HAVE = none ] || m_install="Upgrade BackOtter ($(what_is_here))"
    [ $HAVE != none ] || m_remove='   (not installed)'
    if [ -z "$ARCH" ]; then m_try="   (not for $(uname -m))" m_install="$m_install$m_try"
    elif [ -n "$m_refused" ]; then m_install="$m_install   (not on this system yet: $m_refused)"
    fi
    say "BackOtter backs up this computer, so that an empty disk can become it again." \
        "This computer: $NAME, ${ARCH:-$(uname -m)}. BackOtter: $(what_is_here)." '' \
        "  1  $m_install" "  2  Get the rescue image, and write it to a USB stick" "  3  Try it without installing$m_try" \
        "  4  Remove BackOtter$m_remove" "  q  Quit"
    while [ -z "$WORD" ]; do
        printf 'Choice: ' >&2
        read -r m_choice </dev/tty || { say ''; exit 0; }
        case $m_choice in
            1) WORD=install ;;
            2) WORD=image ;;
            3) WORD=try ;;
            4) WORD=remove ;;
            q | Q) exit 0 ;;
        esac
    done
}

bad_usage() { say "backotter-get: $1"; usage; exit 2; }

# read_words ARG...: the command line, in WORD, YES, KIND, VERSION, TO, PLATFORM and WANT_ARCH.
read_words() {
    WORD='' YES='' KIND='' VERSION='' TO='' PLATFORM='' WANT_ARCH='' r_given=' '
    while [ $# -gt 0 ]; do
        case $r_given in *" $1 "*) bad_usage "$1 is given twice" ;; esac
        case $1 in
            install | image | try | remove)
                [ -z "$WORD" ] || bad_usage "one word at a time: $WORD or $1"
                WORD=$1
                shift
                continue
                ;;
            --help | -h) usage; exit 0 ;;
            --yes) YES=yes ;;
            --package | --tarball)
                [ -z "$KIND" ] || bad_usage "--package or --tarball, not both"
                KIND=${1#--}
                ;;
            --version | --to | --platform | --arch) [ -n "${2-}" ] || bad_usage "$1 needs a value" ;;
            *) bad_usage "unknown: $1" ;;
        esac
        r_given="$r_given$1 "
        case $1:${2-} in
            --version:*) VERSION=$2; is_version "$2" || bad_usage "--version needs a number like 1.2.3" ;;
            --to:*) TO=$2; [ -d "$2" ] || bad_usage "--to: there is no folder $2" ;;
            --platform:linux | --platform:freebsd | --platform:netbsd | --platform:openbsd | --platform:dragonfly | \
                --platform:illumos | --platform:haiku) PLATFORM=$2 ;;
            --arch:amd64 | --arch:arm64) WANT_ARCH=$2 ;;
            --platform:* | --arch:*) bad_usage "$1: not $2" ;;
            *) shift; continue ;;
        esac
        shift 2
    done
    for r_option in $r_given; do
        case $WORD:$r_option in
            install:--yes | install:--package | install:--tarball | install:--version) ;;
            image:--yes | image:--version | image:--to | image:--platform | image:--arch) ;;
            try:--yes | remove:--yes) ;;
            :*) bad_usage "$r_option needs a word: install, image, try or remove" ;;
            *) bad_usage "$WORD doesn't take $r_option" ;;
        esac
    done
}

# again WORDS: this script with those words, as it can be typed here, also where BackOtter isn't
# installed.  (The site's script has no file to name.)
again() { if [ -n "$(release_lines)" ]; then echo "$SITE -s -- $1"; else echo "$0 $1"; fi; }

# run_again: AGAIN, the command to give root.
run_again() {
    # shellcheck disable=SC2016 # these quotes are in double ones
    AGAIN="$WORD${YES:+ --yes}${KIND:+ --$KIND}${VERSION:+ --version $VERSION}${TO:+ --to '$TO'}${PLATFORM:+ --platform $PLATFORM}${WANT_ARCH:+ --arch $WANT_ARCH}"
    AGAIN=$(again "$AGAIN")
}

# at_end: a trial that was interrupted leaves nothing.
at_end() {
    e_status=$?
    trap - 0
    trap '' INT TERM HUP
    [ -z "$TRYING" ] || as_root "removing what was made for the trial" try-end
    exit "$e_status"
}

main() {
    # shellcheck disable=SC2034 # fail uses it
    FAILED=1
    umask 077
    LC_ALL=C
    export LC_ALL
    unset CDPATH
    [ "$(id -u)" != 0 ] ||
        PATH=/usr/sbin:/usr/bin:/sbin:/bin:/run/current-system/sw/bin:/run/current-system/profile/bin
    PACKAGE='' TARBALL='' CACHE='' SERVICE='' CRON='' SITE=''   # (shared_code sets these)
    F_VERSION='' F_SIZE='' F_SUM='' F_NAME='' F_URL='' FS=''
    LIST='' MODE='' D='' TRYING='' ROOT_BY='' MANAGER=none
    eval "$(shared_code)"
    [ "$(id -u)" != 0 ] || roots_home
    trap 'exit 130' INT TERM HUP
    trap at_end 0
    read_words "$@"
    BASE=${BACKOTTER_BASE-}
    BASE=${BASE%/}
    ADDRESS=https://kotter.dev   # the package lists are beside BASE
    [ -z "$BASE" ] || ADDRESS=${BASE%/release}
    [ -z "$BASE" ] || say "Test setting: files come from $BASE. The checks are the same."
    TTY=''
    # shellcheck disable=SC2188 # only whether it opens
    ! ( : </dev/tty ) 2>/dev/null || TTY=yes
    if [ "$(id -u)" != 0 ]; then
        for m_tool in sudo doas run0; do
            [ -n "$ROOT_BY" ] || ! command -v $m_tool >/dev/null 2>&1 || ROOT_BY=$m_tool
        done
    fi
    SUDO=${ROOT_BY:+$ROOT_BY }
    ARCH=$(this_arch)
    LINUX=yes
    if [ "$(uname -s)" != Linux ]; then
        LINUX=''
        [ "$WORD" = image ] ||
            stop 3 "BackOtter runs on Linux only. This is $(uname -s). For its rescue image: $(again 'image --platform P --arch A')"
    fi
    command -v sha256sum >/dev/null 2>&1 ||
        fail "This needs sha256sum, to check what it downloads. Install it, then run this again."
    NAME=$(os_release PRETTY_NAME)
    NAME=${NAME:-$(uname -s)}
    [ -n "$WORD" ] || do_menu
    run_again
    "do_$WORD"
    exit 0
}
{ main "$@" </dev/null; }
