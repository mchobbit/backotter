#!/usr/bin/env bash
# Mondo 3.2.2 with Mindi 3.0.2 in a throwaway test guest, the same way on
# every distribution (docs/design/mondo-testing.md, "The backup recipe").
#
#   recipe.sh install [star]        build and install; star: star 1.6 as well
#   recipe.sh backup NAME OPTION... run mondoarchive, ISOs into $WORK/iso;
#                                   WITHOUT names wrappers to leave out, for a control run
#
# MONDO=3.3, for both: the snapshot of 2026-03-07 instead, as src33.sh makes it.
#
# Runs as root in the guest, with the fixed set of files (SUMS) in the
# directory of this script, and refuses to on a real machine.  Everything but the installed
# programs lies in $WORK, a disk of its own that the backup leaves out.
# Compilers and libraries come from the guest's own distribution; Mondo's
# servers are never contacted.
set -u
WORK=${WORK:-/mnt/work} HERE=$(cd "$(dirname "$0")" && pwd)
BIN=$WORK/bin      # the wrappers, first in PATH while Mondo runs
SUMS='70c07545dc2434e14a292bc32a43ca141c820b9c379896e5eb6b3a9107d1a361  mondo-3.2.2-mindi-3.0.2.tar.gz
c64ca14109df547e25702c9f3a9ca877881cd4bf38dcbe90fbd09c8d294f42b9  afio_2.5.2.orig.tar.gz
1b18662ebae6c3509020953d4464e654c7ded4752774de987d8dc307dc43f776  star-1.6.tar.bz2
17aefff10109272f284b0629b086db3b54b1dffa5db527c032c50c12a9fa2227  syslinux-6.04-files.tar.gz
3d9f2889d6782537624a4e1a10e68a2ddd53e0ee8bac02676f27308f42ec6bf6  busybox-static-amd64'

MONDO=${MONDO:-3.2.2} TAR=mondo-3.2.2-mindi-3.0.2.tar.gz SRC=$WORK/build/m322
if [ "$MONDO" = 3.3 ]; then
    TAR=mondo-3.3-20260307.tar.gz SRC=$WORK/build/m33
    SUMS="bb5d3d896f7436cc333dc17e51ae84c17ec84e5ae84ac6da3c2ed7fc03f50b4e  $TAR
$(tail -n +2 <<< "$SUMS")"
fi

die() { echo "recipe: $*" >&2; exit 1; }
# Whether this is a virtual machine.  Without systemd: the CPU says so on x86,
# and QEMU's firmware elsewhere.
in_vm() {
    if command -v systemd-detect-virt >/dev/null; then systemd-detect-virt --quiet --vm; return; fi
    grep -qw '^flags.* hypervisor' /proc/cpuinfo || grep -qsi qemu /sys/class/dmi/id/sys_vendor
}
in_guest() {
    in_vm || die "this isn't a virtual machine: only in a throwaway guest"
    if [ "$(id -u)" != 0 ] || ! mountpoint -q "$WORK"; then
        die "as root in a guest, with a disk of its own at $WORK"
    fi
}
# step NAME CMD...: CMD, its output in $WORK/log/NAME, and the time it took.
step() {
    local n=$1 s=$SECONDS; shift
    "$@" > "$WORK/log/$n" 2>&1 || { tail -n 15 "$WORK/log/$n" >&2; die "$n failed ($WORK/log/$n)"; }
    echo "$n $((SECONDS - s)) s"
}

# What Mondo needs to be built and to run.  No mdadm, lvm2 or busybox: a
# package that a machine hasn't got would put files into its records.
do_packages() {
    if command -v apt-get; then
        export DEBIAN_FRONTEND=noninteractive NEEDRESTART_SUSPEND=1
        local apt=(apt-get -y -q -o DPkg::Lock::Timeout=600)
        "${apt[@]}" update && "${apt[@]}" install --no-install-recommends \
            gcc make libc6-dev libnewt-dev perl gawk parted fdisk file attr acl bc \
            psmisc cpio binutils bzip2 dosfstools eject kbd pciutils xorriso
    elif command -v dnf; then
        # crb: Rocky's own repository of -devel packages (Fedora has none, and
        # its dnf stops at an unknown name).  The kernel stays.
        local crb=(); if grep -qs '^\[crb\]' /etc/yum.repos.d/*.repo; then crb=(--enablerepo=crb); fi
        dnf -y "${crb[@]}" --setopt=install_weak_deps=False --exclude='kernel-core,kernel-modules*' install \
            gcc make newt-devel perl perl-podlators gawk parted file attr acl bc which tar diffutils \
            psmisc cpio binutils bzip2 dosfstools eject kbd pciutils xorriso
    elif command -v pacman; then
        pacman -S --needed --noconfirm \
            gcc make libnewt perl gawk parted file attr acl bc which diffutils \
            psmisc cpio binutils bzip2 dosfstools kbd pciutils libisoburn
    elif command -v zypper; then
        # 102, 103: all is installed, and a restart is advised.
        zypper --non-interactive install --no-recommends \
            gcc make glibc-devel newt-devel perl gawk parted util-linux file attr acl bc which tar gzip xz diffutils \
            psmisc cpio binutils bzip2 dosfstools kbd pciutils xorriso
        case $? in 0 | 102 | 103) ;; *) return 1 ;; esac
        # Leap 15 has /sbin beside /usr/sbin, and not everything in both.
        [ -e /sbin/fdisk ] || ln -s /usr/sbin/fdisk /sbin/fdisk
    else
        echo "no package manager this recipe knows"; return 1
    fi
}

do_mindi() {
    cd "$SRC/mindi" || return 1
    : > mindi.8      # not in the source: made from a manual that isn't there
    PREFIX=/usr CONFDIR=/etc LIBDIR=/usr/lib CACHEDIR=/var/cache/mindi MANDIR=/usr/share/man SBINDIR=/usr/sbin \
        bash install.sh || return 1
    # Mindi's own busybox isn't in the source either: Debian's static one.
    local rf=/usr/lib/mindi/rootfs a
    mkdir -p $rf/bin $rf/sbin $rf/usr/bin $rf/usr/sbin
    install -m 755 "$HERE/busybox-static-amd64" $rf/usr/bin/busybox
    install -m 755 "$HERE/busybox-static-amd64" $rf/bin/busybox
    # (Not linuxrc: Mindi makes that link itself, and stops at one that leads
    # to a /usr/bin/busybox which the machine hasn't got.)
    for a in $("$HERE/busybox-static-amd64" --list-full | grep -vx linuxrc); do
        mkdir -p "$rf/$(dirname "$a")"
        [ -e "$rf/$a" ] || [ -h "$rf/$a" ] || ln -s /usr/bin/busybox "$rf/$a"
    done
    # The initrd is bigger today than Mindi's 80 MB.
    echo EXTRA_SPACE=1600000 >> /etc/mindi/mindi.conf
    # The original wants Mondo's Perl modules, which aren't in the source.
    # From util-linux 2.22 on it passes fdisk's output through.
    printf '#!/bin/sh\nexec /sbin/fdisk "$@"\n' > /usr/sbin/mr-parted2fdisk
    chmod 755 /usr/sbin/mr-parted2fdisk && cp /usr/sbin/mr-parted2fdisk $rf/usr/sbin/
    # Where Mindi looks for syslinux.  Few distributions still have it all.
    mkdir -p /usr/share/syslinux && tar -xzf "$HERE/syslinux-6.04-files.tar.gz" -C /usr/share --no-same-owner
}

do_mondo() {
    cd "$SRC/mondo" || return 1
    # One time for all, or make wants the autotools of 2015.
    find . -exec touch -r configure {} +
    chmod +x configure install-sh config.guess config.sub missing depcomp compile
    # 3.3 frees what a pointer had before it was set: that has to be nothing (gcc 12).
    local new=""; [ "$MONDO" != 3.3 ] || new=" -ftrivial-auto-var-init=zero"
    CFLAGS="-O2 -g -fcommon -std=gnu99$new" ./configure --prefix=/usr --sysconfdir=/etc --localstatedir=/var &&
        make -j4 && make install && mondoarchive -v
}

do_afio() {
    command -v afio && return
    cd "$WORK"/build/afio-2.5.2 && make afio && install -m 755 afio /usr/bin/afio
}

do_star() {
    cd "$WORK/build/star-1.6" && mkdir -p cc || return 1
    # Its configure is C of 1990, which gcc 14 refuses unless told.
    printf '#!/bin/sh\nexec /usr/bin/gcc -std=gnu89 -fpermissive -w "$@"\n' | tee cc/gcc > cc/cc
    chmod 755 cc/*
    PATH=$PWD/cc:$PATH make -j1 && PATH=$PWD/cc:$PATH make install INS_BASE="$WORK/schily"
}

do_wrappers() {
    mkdir -p "$BIN" && cd "$BIN" || return 1
    cat > ./cp <<'S'
#!/bin/bash
# coreutils' cp --parents fails for absolute sources unless it runs in /.
# Mindi 3.0.2 copies ".../ldlinux.e64/../libutil.c32", which no system can.
[ "$1" = --parents ] && case ${3:-} in /*) cd /;; esac
a=(); for x; do a+=("${x/ldlinux.e64\/..\//}"); done
exec /bin/cp "${a[@]}"
S
    cat > ./star <<S
#!/bin/bash
# star 1.6 took the name -xattr away; -xattr-linux is what it meant.
a=(); for x; do [ "\$x" = -xattr ] && x=-xattr-linux; a+=("\$x"); done
exec $WORK/schily/bin/star "\${a[@]}"
S
    [ -x "$WORK/schily/bin/star" ] || rm star
    # Mindi 3.0.2 stops on UEFI unless the ESP is mounted at /boot/efi or
    # "mount /boot/efi" works.  Where it is elsewhere, bind it there for the
    # moment.  A line in fstab would do too, but would change a record.
    cat > ./mount <<'S'
#!/bin/sh
if [ "$*" = /boot/efi ] && ! /bin/mount /boot/efi 2>/dev/null; then
    for e in /efi /boot; do
        [ "$(findmnt -nro FSTYPE "$e")" = vfat ] || continue
        echo "wrapper: binding $e at /boot/efi" >&2
        mkdir -p /boot/efi && exec /bin/mount --bind "$e" /boot/efi
    done
    exit 1
fi
[ "$*" = /boot/efi ] || exec /bin/mount "$@"
S
    # shellcheck disable=SC2016  # the wrapper's own words
    printf '#!/bin/sh\n/bin/umount "$@" || exit\n[ "$1" != /boot/efi ] || rmdir /boot/efi 2>/dev/null || :\n' > umount
    # Nothing is written to a tape or burnt here, but Mondo wants both.
    command -v buffer || printf '#!/bin/sh\nexec cat\n' > buffer
    command -v wodim || printf '#!/bin/sh\nexit 1\n' > wodim
    chmod 755 ./*
}

case ${1:-} in
install)
    in_guest
    (cd "$HERE" && echo "$SUMS" | sha256sum -c --quiet) || die "the files aren't the fixed set"
    mkdir -p "$WORK/log" "$WORK/build"
    step packages do_packages     # first: a minimal system has no tar or bzip2
    for t in "$TAR" afio_2.5.2.orig.tar.gz ${2:+star-1.6.tar.bz2}; do
        tar -xf "$HERE/$t" -C "$WORK/build" --no-same-owner || die "$t"
    done
    step mindi do_mindi
    step mondo do_mondo
    step afio do_afio
    [ "${2:-}" != star ] || step star do_star
    step wrappers do_wrappers
    ;;
backup)
    in_guest
    [ $# -ge 2 ] || die "backup needs a name"
    name=$2; shift 2
    mkdir -p "$WORK/iso" "$WORK/scratch" "$WORK/tmp"
    for w in ${WITHOUT:-}; do rm "$BIN/$w" || die "no wrapper $w"; done
    export PATH=$BIN:$PATH TERM=linux
    # 3.3 doesn't keep the kernel's name that it finds, and Mindi then stops.
    [ "$MONDO" != 3.3 ] || set -- -k "/boot/vmlinuz-$(uname -r)" "$@"
    cd / && s=$SECONDS
    # -O back up, -i to ISO files, -N no network file systems, -z with xattrs
    # and ACLs, -K 5 a talkative log.
    mondoarchive -O -i -N -z -d "$WORK/iso" -p "$name" -S "$WORK/scratch" -T "$WORK/tmp" \
        -E "$WORK" -K 5 "$@" > "$WORK/log/mondoarchive" 2>&1 < /dev/null
    rc=$?
    echo "mondoarchive rc=$rc $((SECONDS - s)) s"
    exit $rc
    ;;
*) sed -n '2,/^set /s/^# \{0,1\}//p' "$0" >&2; exit 2 ;;
esac
