# shellcheck shell=sh
# bash with completion, ddrescue, nano, rsync and smartctl on the BSDs' rescue
# images, from their own packages (stick/bsd_pkgs.py fetches and checks them).
# Sourced by the four build.sh as root in the build VM, with $in (the in/
# directory) set; in/ has the packages, their tools.list, and bashrc
# (stick/layer's start-up file for bash).  die is build.sh's.
#
#   tools_stage          unpack the packages into TOOLS_STAGE, trimmed
#   tools_kib            what is there, in KiB
#   tools_install ROOT   put it into ROOT, the image's root, and check it there
#   tools_check ROOT     run the tools in ROOT (chroot), and leave nothing behind
#
# On its own, in a guest of the image's system: sh tools.sh ROOT, as root, with
# the packages, tools.list and bashrc beside this file.  ROOT: an unpacked copy
# of an image's root (`build.sh list` gives one), of the guest's own release.
#
# Not pkg_add or pkg: they would need the image's package database, run the
# packages' scripts, and put in all of what this leaves out.

TOOLS_OS=$(uname -s)
TOOLS_LIB=/usr/local/lib/backotter
case $TOOLS_OS in
    NetBSD) TOOLS_PREFIX=usr/pkg ;;
    *) TOOLS_PREFIX=usr/local ;;
esac
case ${0##*/} in
    tools.sh)
        set -eu
        in=$(cd "$(dirname "$0")" && pwd)
        die() { echo "tools.sh: $*" >&2; exit 1; } ;;
esac
TOOLS_STAGE=${in%/*}/tools-stage

# tools_unpack FILE DIR.  By its first bytes: NetBSD's .tgz are xz.  Through a
# file, not a pipe, whose first half could fail unseen.  NetBSD's tar doesn't
# know its own packages' extended headers: it warns of each, and unpacks it as
# a file in a PaxHeader directory.  They say nothing we need, unless one held
# the real name of its file.
tools_unpack() {
    case $(dd if="$1" bs=2 count=1 2>/dev/null | od -An -t x1 | tr -d ' \n') in
        1f8b) z=gzip ;;
        fd37) z=xz ;;
        28b5) z=zstd ;;
        *) die "$1: not a package" ;;
    esac
    $z -dc <"$1" >"$TOOLS_STAGE.tar" && (cd "$2" && tar -xpf "$TOOLS_STAGE.tar") 2>"$TOOLS_STAGE.err" ||
        { cat "$TOOLS_STAGE.err" >&2; die "can't unpack $1"; }
    rm -f "$TOOLS_STAGE.tar" "$TOOLS_STAGE.err"
    find "$2" -type d -name PaxHeader >"$TOOLS_STAGE.pax"
    while IFS= read -r x; do
        ! grep -rq 'path=' "$x" || die "$1: this tar can't read its long file names"
        rm -rf "$x"
    done <"$TOOLS_STAGE.pax"
    rm -f "$TOOLS_STAGE.pax"
}

# tools_same A B: both the same link, or files with the same bytes.
tools_same() {
    if [ -h "$1" ] || [ -h "$2" ]; then
        [ -h "$1" ] && [ -h "$2" ] && [ "$(readlink "$1")" = "$(readlink "$2")" ]
    else
        [ -f "$1" ] && [ -f "$2" ] && cmp -s "$1" "$2"
    fi
}

# tools_move FROM TO: every file of FROM into TO, over nothing: a file that TO
# has stays, and must be the same.  (The system's own programs use its files.)
tools_move() {
    (cd "$1" && find . -type d) | while IFS= read -r d; do
        [ -d "$2/$d" ] || mkdir "$2/$d" || exit 1
    done || die "can't make the packages' directories in $2"
    (cd "$1" && find . ! -type d) | while IFS= read -r f; do
        if [ -e "$2/$f" ] || [ -h "$2/$f" ]; then
            tools_same "$1/$f" "$2/$f" && continue
            echo "${f#.}: there is another one already" >&2
            exit 1
        fi
        mv "$1/$f" "$2/$f" || exit 1
    done || die "the packages' files don't go into $2"
}

tools_stage() (
    umask 022
    [ -s "$in/tools.list" ] || die "no $in/tools.list"
    rm -rf "$TOOLS_STAGE"
    mkdir -p "$TOOLS_STAGE/part"        # root, once it is whole
    while read -r name _ file _ _ only; do
        p=$TOOLS_STAGE/pkg
        rm -rf "$p"
        mkdir -p "$p/$TOOLS_PREFIX"
        # pkg's archives hold /usr/local/..., the others' names are under the prefix.
        case $file in *.pkg) d=$p ;; *) d=$p/$TOOLS_PREFIX ;; esac
        tools_unpack "$in/$file" "$d"
        rm -f "$d"/+*
        # Left out: what only a build or info(1) reads, other languages, the
        # manuals' second copies, and the scripts that start rsync as a service.
        # Licences and man pages stay.
        (cd "$p/$TOOLS_PREFIX" && rm -rf include info share/info share/doc share/gtk-doc \
            share/locale lib/pkgconfig libdata/pkgconfig share/pkgconfig lib/cmake share/cmake \
            etc/rc.d share/examples/rc.d && find . -type f \( -name '*.a' -o -name '*.la' \) -exec rm -f {} +)
        if [ "$only" != - ]; then
            mkdir "$TOOLS_STAGE/only"
            for o in $(echo "$only" | tr , ' '); do
                [ -e "$p/$o" ] || die "$file has no $o"
                mkdir -p "$TOOLS_STAGE/only/${o%/*}"
                mv "$p/$o" "$TOOLS_STAGE/only/$o"
            done
            rm -rf "$p"
            mv "$TOOLS_STAGE/only" "$p"
        fi
        tools_move "$p" "$TOOLS_STAGE/part"
        rm -rf "$p"
    done <"$in/tools.list"
    find "$TOOLS_STAGE/part" -exec chown -h 0:0 {} +
    s=$(find "$TOOLS_STAGE/part" -type f \( -perm -4000 -o -perm -2000 \))
    [ -z "$s" ] || die "setuid or setgid files in the packages: $s"
    mv "$TOOLS_STAGE/part" "$TOOLS_STAGE/root"
)

tools_kib() { du -sk "$TOOLS_STAGE/root" | cut -f1; }

tools_install() (
    umask 022
    r=$1
    [ -d "$r/etc" ] && [ "$(cd "$r" && pwd)" != / ] || die "$r isn't an image's root"
    [ -d "$TOOLS_STAGE/root" ] || tools_stage
    echo "Tools: $(tools_kib) KiB from $(wc -l <"$in/tools.list" | tr -d ' ') packages"
    tools_move "$TOOLS_STAGE/root" "$r"
    rm -rf "$TOOLS_STAGE"
    # FreeBSD's memstick has directories of mode 0 in /usr/local (share, etc):
    # only root could read bash's completions.
    find "$r/$TOOLS_PREFIX" -type d -perm 0 -exec chmod 755 {} \;
    mkdir -p "$r$TOOLS_LIB"
    install -m 644 "$in/bashrc" "$r$TOOLS_LIB/bashrc"
    [ ! -e "$r/root/.bashrc" ] || die "there is a /root/.bashrc already"
    echo ". $TOOLS_LIB/bashrc" >"$r/root/.bashrc"
    # What the image passes on, and where it is from (docs/design/distribution.md, "Source code").
    while read -r name version _ _ url _; do echo "$name $version $url"; done \
        <"$in/tools.list" >"$r$TOOLS_LIB/tools.txt"
    tools_check "$r"
)

# tools_dev ROOT: a /dev for the chroot, since the image's own is filled at
# boot, or is under /var/tmp, mounted nodev.
tools_dev() {
    case $TOOLS_OS in
        FreeBSD | DragonFly) mount -t devfs devfs "$1/dev" ;;
        NetBSD) mount -t null /dev "$1/dev" ;;
        OpenBSD) mount_mfs -s 16m -o nosuid -P "$1/dev" swap "$1/dev" ;;
        *) die "no image of $TOOLS_OS has these tools" ;;
    esac
}

# tools_hints ROOT: the list of libraries, made as the image's rc makes it at
# boot (in memory there): the run-time linker finds /usr/local/lib by it.
# NetBSD's packages name their directory themselves.
tools_hints() {
    case $TOOLS_OS in
        NetBSD) return 0 ;;
        OpenBSD) all="/usr/local/lib" ;;
        *)
            # Evaluated, not read as text: FreeBSD 15 says ${_localbase}/lib.
            # shellcheck disable=SC2016
            all=$(chroot "$1" /bin/sh -c '. /etc/defaults/rc.conf && echo "$ldconfig_paths"') ;;
    esac
    dirs=
    for d in $all; do [ ! -d "$1$d" ] || dirs="$dirs $d"; done
    case "$dirs " in *" /usr/local/lib "*) ;; *) die "ldconfig at boot doesn't look in /usr/local/lib ($all)" ;; esac
    # shellcheck disable=SC2086
    chroot "$1" /sbin/ldconfig $dirs
}

# tools_run ROOT COMMAND...: in ROOT, as at its console.
tools_run() {
    tr_root=$1
    shift
    chroot "$tr_root" /usr/bin/env -i PATH=/sbin:/bin:/usr/sbin:/usr/bin HOME=/root TERM=vt100 HISTFILE= "$@" </dev/null
}

tools_try() {
    b=/$TOOLS_PREFIX/bin
    for c in bin/bash bin/ddrescue bin/nano bin/rsync sbin/smartctl; do
        v=$(tools_run "$1" "/$TOOLS_PREFIX/$c" --version 2>&1) || die "${c#*/} doesn't run: $v"
        echo "Tools: $(echo "$v" | sed q)"
    done
    # Its own list of drives: bsd_pkgs.py leaves the package's file of them out.
    n=$(tools_run "$1" "/$TOOLS_PREFIX/sbin/smartctl" -P showall 2>&1 | sed -n 's/^Total number of entries *: *//p')
    [ "${n:-0}" -gt 0 ] || die "smartctl has no drive database"
    echo "Tools: smartctl knows $n kinds of drives"
    for c in ifconfig ping less; do
        tools_run "$1" /bin/sh -c "command -v $c" >/dev/null || die "the base system has no $c"
    done
    # Both ways in: bko-rescue's shell, and "bash" typed by hand (/root/.bashrc).
    # (stderr: bash -i says there that it has no terminal.)
    # shellcheck disable=SC2016
    t='[[ -n ${BASH_COMPLETION_VERSINFO:-} ]] && complete -p | grep -c .'
    for o in "--rcfile $TOOLS_LIB/bashrc" ""; do
        # shellcheck disable=SC2086
        n=$(tools_run "$1" "$b/bash" $o -ic "$t" 2>"$TOOLS_STAGE.err") && [ "$n" -gt 0 ] ||
            { cat "$TOOLS_STAGE.err" >&2; die "bash $o has no completion"; }
    done
    echo "Tools: bash completes ($n rules before the first TAB)"
}

tools_check() (
    r=$(cd "$1" && pwd)
    hints=$r/var/run/ld-elf.so.hints
    [ "$TOOLS_OS" != OpenBSD ] || hints=$r/var/run/ld.so.hints
    find "$r" -xdev | sort >"$TOOLS_STAGE.before"
    [ ! -e "$hints" ] || cp -p "$hints" "$TOOLS_STAGE.hints"
    tools_dev "$r" || die "can't give $r a /dev"
    rc=0
    (tools_hints "$r" && tools_try "$r") || rc=1
    umount "$r/dev" || { sleep 2; umount "$r/dev"; } || die "can't unmount $r/dev"
    rm -f "$hints" "$TOOLS_STAGE.err"
    [ ! -e "$TOOLS_STAGE.hints" ] || mv "$TOOLS_STAGE.hints" "$hints"
    [ $rc -eq 0 ] || die "the tools don't work in $r"
    find "$r" -xdev | sort >"$TOOLS_STAGE.after"
    cmp -s "$TOOLS_STAGE.before" "$TOOLS_STAGE.after" ||
        { diff "$TOOLS_STAGE.before" "$TOOLS_STAGE.after" >&2; die "the check left files in $r"; }
    rm -f "$TOOLS_STAGE.before" "$TOOLS_STAGE.after"
)

case ${0##*/} in
    tools.sh)
        [ $# -eq 1 ] || die "usage: sh tools.sh ROOT"
        tools_install "$1" ;;
esac
