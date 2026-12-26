#!/bin/bash
# Install antiX 26.1 (x64-full) on a real machine from another running Linux
# (the BackOtter rescue stick), the way antiX's own installer, minstall
# (gazelle-installer 26.09.21, the ISO's antix-installer), does a custom
# layout of root and swap on a legacy-BIOS machine, for BackShot1
# (docs/design/antix.md).  The installer's commands are replayed step by
# step from its code (gazelle-installer at f945ad61a1: partman.cpp,
# base.cpp, oobe.cpp, bootman.cpp) and the ISO's own scripts
# (/usr/sbin/live-to-installed), and the tools it runs on the live system
# (blkdiscard, parted, mkfs.ext4, tune2fs, mkswap, cp, grub-install) are the
# live system's own: the ISO's /antiX/linuxfs under a tmpfs overlay, chrooted
# into, with the squashfs at /live/aufs and /live/linux as antiX's live
# init has them.  As root, on the rescue:
#
#   antix-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       antiX-26.1_x64-full.iso, its signature already checked (gpg, on
#             the build hosts); its sha256 is checked here
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login) and ssh_host_ed25519_key{,.pub} (the fixed host key)
#
# The disk, as minstall's partman makes a new layout on a BIOS machine (DOS
# table: its default on BIOS for a drive under 2 TB), the person's custom
# layout being root then swap:
#   the first and last 4 MiB blanked (blkdiscard -fv, or -fvz with no
#   discard), parted mklabel msdos, then "mkpart primary" from 1 MiB: p1 the
#   rest less the swap and partman's 2 MiB safety, p2 SWAP_MIB of swap; p1
#   "set 1 boot on"; partx -u.  Both partitions keep parted's type 0x83 (a
#   new layout's types aren't set).  p1 ext4 (mkfs.ext4 -F, label
#   rootantiX26, then tune2fs -c0 -C0 -i1m), p2 swap (mkswap -q, label
#   swapantiX).  fstab: makeFstab's header, then by UUID "/ ext4
#   noatime,lazytime 1 1" and "swap swap discard=once 0 0" (defaults when
#   the disk can't discard); crypttab empty.  GRUB for i386-pc in the MBR
#   and the gap after it, run from the live system with
#   --boot-directory=/mnt/antiX/boot; grub-pc/install_devices in debconf.
#
# The system: the squashfs copied by cp -av (boot, bin, dev, etc, lib, media,
# mnt, root, sbin, usr, var, lib64, opt, home: base.cpp's list), then
# live-to-installed, the machine-id made new by dbus-uuidgen, the host name
# (/etc/hosts' 127.0.1.1 line, hostname, mailname, defaultdomain
# example.dom), update-locale LANG=en_US.UTF-8, papersize letter, the time
# zone Europe/Paris, /etc/adjtime UTC, the 12-hour clock in the window
# managers' skel files (Qt's en_US time format), the user "tester" made from
# the live user demo as setUserInfo does (chpasswd, sed demo -> tester in
# passwd, group and the rest, /etc/skel copied to its home, autologin off),
# root's password locked (RootAccountDefault=false).  A random password in
# /root/tester-password (mode 600, printed nowhere).  Then update-grub
# (GRUB_CMDLINE_LINUX_DEFAULT "quiet selinux=0") and update-initramfs -u -t
# -k all, for both kernels (5.10 "Legacy" and 6.6 "Modern").  runit is
# PID 1, as the ISO has it.  Then, for BackShot1 only: root by key only, the
# fixed host key, avahi-daemon linked into runit's /etc/service as antiX's
# runit-service-manager does (ssh already is).  Prints BKO-ANTIX-INSTALL-OK.
# Needs no network.
#
# Where this is not the installer: no live session ran, so its boot-time
# state isn't there (the live init's edits, the live user's /home/demo,
# non-live-cmdline's output, stood in for by "quiet", which the default live
# boot gives); no hwclock --hctosys on the rescue; no zram; update-grub runs
# with os-prober off (a build-time grub.d drop-in, removed after), so the
# stick and the backup drive aren't listed; /etc/minstall.conf and
# /var/log/minstall.log are stand-ins.  docs/design/antix.md says each.

set -euo pipefail
USAGE="usage: antix-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_SHA256=293381af0b7c48399abe015da8f67d41fd34372b73c4aafcf53747fbaed22371
ISO_VERSION="antiX-26.1_x64-full Stephen Kapos 28 September 2026"
# What a person picks in minstall's pages: root and swap by hand (custom
# partitioning), the swap partition SwapMan's recommended size for 8 GiB of
# RAM (round(sqrt(8)) GiB); the rest the defaults.
SWAP_MIB=3072
SAFETY_MIB=2     # partman.h's PARTMAN_SAFETY
ROOT_LABEL=rootantiX26
SWAP_LABEL=swapantiX
TZONE=Europe/Paris
LOCALE=en_US.UTF-8
USERNAME=tester
DOMAIN=example.dom
LIVE_USER=demo
TL=/mnt/antiX
W=/run/bko-antix
umask 022

die() { echo "antix-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# --- The installer's rules, as functions (the unit tests run them) -----------------------

# root_mib DISK_BYTES: p1's size: what's left of the disk less the swap and
# partman's safety (the custom page's maximum for the last-sized partition).
root_mib() { echo $(( $1 / 1048576 - SAFETY_MIB - SWAP_MIB )); }

# mkpart_args DISK_BYTES: preparePartitions' parted mkpart arguments, one
# partition a line: from 1 MiB, each end the start plus its size.
mkpart_args() {
    local r s=1
    r=$(root_mib "$1")
    echo "mkpart primary ${s}MiB $((s + r))MiB"
    s=$((s + r))
    echo "mkpart primary ${s}MiB $((s + SWAP_MIB))MiB"
}

# blank_args DISK_BYTES DISC_GRAN PHY_SEC: the two blkdiscard argument lists
# preparePartitions uses to blank the first and last 4 MiB (rounded up and
# down to the larger of the two granularities); -fvz when the disk can't
# discard.
blank_args() {
    local mb=1048576 gran=$2 opts=-fv
    (( $3 > gran )) && gran=$3
    [[ $2 != 0 ]] || opts=-fvz
    echo "$opts -l $(( (4 * mb + gran - 1) / gran * gran ))"
    echo "$opts -o $(( ($1 - 4 * mb) / gran * gran ))"
}

# swap_options DISC_GRAN: autoFill's options for a swap partition.
swap_options() { if [[ $1 != 0 ]]; then echo discard=once; else echo defaults; fi; }

# mount_options OPTIONS: mountPartitions' options for an ext4 mount: fstab's
# less ro, defaults, atime and relatime, plus noinit_itable, async,
# noiversion, noatime and lazytime where missing.
mount_options() {
    local o x out=() have opts
    IFS=, read -ra opts <<<"$1"
    for o in "${opts[@]}"; do
        case $o in ro|defaults|atime|relatime) continue ;; esac
        out+=("$o")
    done
    for o in noinit_itable async noiversion noatime lazytime; do
        have=no
        for x in ${out[@]+"${out[@]}"}; do [[ $x != "$o" ]] || have=yes; done
        [[ $have == yes ]] || out+=("$o")
    done
    local IFS=,
    echo "${out[*]}"
}

# fstab_text ROOT_UUID SWAP_UUID SWAP_OPTIONS: makeFstab's /etc/fstab, its
# mounts by mount point ("/" sorts before "swap").
fstab_text() {
    echo "# Pluggable devices are handled by uDev, they are not in fstab"
    echo "UUID=$1 / ext4 noatime,lazytime 1 1"
    echo "UUID=$2 swap swap $3 0 0"
}

# copy_sources ROOT: copyLinux's cp sources under ROOT (/live/aufs), in its
# order, those that exist: boot first, then base.cpp's rootSources, home last.
copy_sources() {
    local s
    for s in boot bin dev etc lib media mnt root sbin usr var initrd.img vmlinuz libx32 lib64 opt home; do
        [[ ! -e $1/$s && ! -L $1/$s ]] || echo "$1/$s"
    done
}

# hosts_entry HOST DOMAIN: setComputerName's 127.0.1.1 names.
hosts_entry() { if [[ -z $2 ]]; then echo "$1"; else echo "$1.$2 $1"; fi; }

# grub_cmdline [PARAM...]: bootman's GRUB_CMDLINE_LINUX_DEFAULT from
# non-live-cmdline's and the live /etc/default/grub's parameters (split on
# single spaces, so empty ones too): resume= and resume_offset= dropped,
# duplicates dropped (the first kept), vga=ask, toram=min, toram=store,
# BOOT_IMAGE=/antiX/vmlinuz and empty ones dropped.
grub_cmdline() {
    local p q out=() have
    for p in "$@"; do
        case ${p,,} in resume=*|resume_offset=*) continue ;; esac
        case $p in ''|vga=ask|toram=min|toram=store|BOOT_IMAGE=/antiX/vmlinuz) continue ;; esac
        have=no
        for q in ${out[@]+"${out[@]}"}; do [[ $q != "$p" ]] || have=yes; done
        [[ $have == yes ]] || out+=("$p")
    done
    echo "${out[*]}"
}

# grub_default_params FILE: GRUB_CMDLINE_LINUX_DEFAULT's value in FILE, as
# MIni reads it (the last assignment, its quotes taken off), one a line.
grub_default_params() {
    local v
    v=$(sed -n 's/^[[:space:]]*GRUB_CMDLINE_LINUX_DEFAULT[[:space:]]*=[[:space:]]*//p' "$1" | tail -n 1)
    v=${v#\"}; v=${v%\"}
    tr ' ' '\n' <<<"$v"
}

# debconf_disk: udevadm info's lines on stdin; the disk's name bootman gives
# debconf: the first "S: disk/by-uuid" link, else by-id, else by-path, else
# any, less its "S: ".
debconf_disk() {
    awk 'BEGIN { split("S: disk/by-uuid|S: disk/by-id|S: disk/by-path|S: ", t, "|"); stop = 5 }
         { for (i = 1; i < stop; i++) if (index($0, t[i]) == 1) { d = substr($0, 4); stop = i } }
         END { if (d != "") print d }'
}

# dir_mode ADDUSER_CONF: setUserInfo's mode for the new home: DIR_MODE, else 0700.
dir_mode() {
    local m
    m=$(sed -n 's/^[[:space:]]*DIR_MODE[[:space:]]*=[[:space:]]*//p' "$1" 2>/dev/null | tail -n 1 | tr -d '"') || m=
    echo "${m:-0700}"
}

# clock_12h SKEL: setUserClockFormat with the 12-hour clock (en_US's), on
# SKEL's files that exist (sed -i rewrites each, changed or not).
clock_12h() {
    local s=$1
    [[ ! -e $s/.config/xfce4/panel/xfce4-orageclock-plugin-1.rc ]] || sed -i '/data0=/c\data0=%l:%M' "$s/.config/xfce4/panel/xfce4-orageclock-plugin-1.rc"
    [[ ! -e $s/.config/xfce4/panel/datetime-1.rc ]] || sed -i '/time_format=/c\time_format=%l:%M' "$s/.config/xfce4/panel/datetime-1.rc"
    [[ ! -e $s/.config/xfce4/xfconf/xfce-perchannel-xml/xfce4-panel.xml ]] || sed -i 's/%H/%l/' "$s/.config/xfce4/xfconf/xfce-perchannel-xml/xfce4-panel.xml"
    [[ ! -e $s/.config/plasma-org.kde.plasma.desktop-appletsrc ]] || sed -i '/use24hFormat=/c\use24hFormat=0' "$s/.config/plasma-org.kde.plasma.desktop-appletsrc"
    [[ ! -e $s/.config/tint2/tint2rc ]] || sed -i '/time1_format/c\time1_format=%l:%M' "$s/.config/tint2/tint2rc"
    [[ ! -e $s/.icewm/preferences ]] || sed -i 's/%H:%M/%l:%M/g' "$s/.icewm/preferences"
    [[ ! -e $s/.fluxbox/init ]] || sed -i 's/%k:%M/%l:%M/g' "$s/.fluxbox/init"
    [[ ! -e $s/.jwm/tray ]] || sed -i 's/%H:%M/%l:%M/g' "$s/.jwm/tray"
}

# replace_in OLD NEW FILE: replaceStringInFile (sed s/OLD/NEW/g), FILE
# skipped when it doesn't exist.
replace_in() { [[ ! -e $3 ]] || sed -i "s/$1/$2/g" "$3"; }

# --- Arguments --------------------------------------------------------------------------
[[ $# -eq 4 ]] || die "$USAGE"
SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
[[ $EUID -eq 0 ]] || die "run it as root"
[[ -s $ISO ]] || die "no $ISO"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
for t in lsblk findmnt blkid blockdev udevadm sha256sum chroot losetup find cmp; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true
# The rescue may have booted by UEFI (the stick) while the new system boots
# by BIOS (CSM): grub-install --target=i386-pc doesn't care which.
if [[ -d /sys/firmware/efi ]]; then fw=UEFI; else fw=BIOS; fi
echo "this rescue booted by $fw; the new system boots by BIOS (CSM on the A100)"

step "checking $(basename "$ISO")"
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256 (antiX-26.1_x64-full.iso)"

# The disk, by serial and nothing else: not USB, nor the one holding the ISO
# or the keys (the backup drive), nor the stick's.
holder() { lsblk -snlpo NAME,TYPE "$1" 2>/dev/null | awk '$2 == "disk" { print $1 }'; }
disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$SERIAL" '$2 == "disk" && $3 == s { print $1 }')
[[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] || die "not exactly one disk has serial $SERIAL (found: $(paste -sd ' ' - <<<"${disks:-none}"))"
DISK=$disks
[[ $(lsblk -dno TRAN "$DISK" | tr -d ' ') != usb ]] || die "$DISK (serial $SERIAL) is a USB disk"
for p in "$ISO" "$KEYS"; do
    [[ $(holder "$(findmnt -nro SOURCE --target "$p")") != "$DISK" ]] || die "$p is on $DISK"
done
if src=$(findmnt -nro SOURCE /cdrom 2>/dev/null) && [[ -n $src ]]; then
    [[ $(holder "$src") != "$DISK" ]] || die "the stick is on $DISK"
fi
if lsblk -nro MOUNTPOINTS "$DISK" | grep -q .; then die "something on $DISK is mounted"; fi
part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }
ROOTP=$(part 1) SWAPP=$(part 2)
bytes=$(blockdev --getsize64 "$DISK")
(( $(root_mib "$bytes") >= 16384 )) || die "$DISK is $((bytes / 1048576)) MiB: antiX's root wants 16 GiB besides the swap"
(( bytes < 2 * 1000 ** 4 )) || die "$DISK is 2 TB or more: minstall would make a GPT there"

# --- The live system: the ISO's squashfs under a tmpfs, chrooted into -----------------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.  The target is mounted inside the live root, at the
# installer's /mnt/antiX, so the live tools see it there.
in_chroot_procs() {
    local p r
    for p in /proc/[0-9]*; do
        r=$(readlink "$p/root" 2>/dev/null) || continue
        [[ $r == "$W"/* ]] && echo "${p#/proc/}"
    done
    return 0
}
teardown() {
    local pids
    findmnt -rn "$W" >/dev/null || return 0
    pids=$(in_chroot_procs)
    if [[ -n $pids ]]; then
        echo "stopping $(wc -w <<<"$pids") processes left in the chroots"
        # shellcheck disable=SC2086
        kill $pids 2>/dev/null || true
        sleep 2
        pids=$(in_chroot_procs)
        # shellcheck disable=SC2086
        [[ -z $pids ]] || kill -9 $pids 2>/dev/null || true
    fi
    umount -R "$W" 2>/dev/null || umount -R -l "$W" || true
}
cleanup() {
    set +e
    teardown
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "antix-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-antix "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
SQFS=$W/iso/antiX/linuxfs
[[ -f $SQFS && -f $W/iso/version ]] || die "$ISO has no antiX/linuxfs or version"
[[ $(head -n 1 "$W/iso/version") == "$ISO_VERSION" ]] || die "$ISO's version is \"$(head -n 1 "$W/iso/version")\", not $ISO_VERSION"
mount -t squashfs -o loop,ro "$SQFS" "$W/lower"
SQ=$W/lower L=$W/live
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
[[ $(cat "$L/etc/antix-version") == "$ISO_VERSION" ]] || die "the ISO's live root isn't $ISO_VERSION"
grep -qx 'VERSION_ID="13"' "$L/usr/lib/os-release" || die "the ISO's live root isn't Debian 13 underneath"
echo "image: $(cat "$L/etc/antix-version"), $(. "$L/usr/lib/os-release" && echo "$PRETTY_NAME") underneath"
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
# antiX's live init: the squashfs at /live/linux, the live root's union at
# /live/aufs (here the squashfs itself: no live session changed anything).
mkdir -p "$L/live/linux" "$L/live/aufs"
mount --bind -o ro "$SQ" "$L/live/linux"
mount --bind -o ro "$SQ" "$L/live/aufs"
live() { chroot "$L" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
for t in blkdiscard parted partx mkfs.ext4 tune2fs mkswap blkid cp grub-install update-locale dbus-uuidgen live-to-installed; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done
live id "$LIVE_USER" >/dev/null || die "the live root has no user $LIVE_USER"

# --- partman: the table, the file systems --------------------------------------------
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
for n in $(lsblk -lnpo NAME "$DISK"); do swapoff "$n" 2>/dev/null || true; done
gran=$(lsblk -dbno DISC-GRAN "$DISK" | tr -d ' ')
physec=$(lsblk -dbno PHY-SEC "$DISK" | tr -d ' ')
mapfile -t blank < <(blank_args "$bytes" "$gran" "$physec")
echo "discard granularity $gran, physical sector $physec: blkdiscard ${blank[0]} / ${blank[1]}"
# shellcheck disable=SC2086
if ! live blkdiscard ${blank[0]} "$DISK"; then
    # The installer's fallback: zeroes when the discard fails.
    blank[0]=${blank[0]/-fv /-fvz } blank[1]=${blank[1]/-fv /-fvz }
    # shellcheck disable=SC2086
    live blkdiscard ${blank[0]} "$DISK"
fi
# shellcheck disable=SC2086
live blkdiscard ${blank[1]} "$DISK"
live parted -s "$DISK" mklabel msdos
step "partitioning: root $(root_mib "$bytes") MiB from 1 MiB, swap $SWAP_MIB MiB"
while read -r -a a; do
    live parted -s --align optimal "$DISK" "${a[@]}"
done < <(mkpart_args "$bytes")
live parted -s "$DISK" set 1 boot on
live partx -u "$DISK"
udevadm settle
for _ in $(seq 20); do [[ -b $ROOTP && -b $SWAPP ]] && break; sleep 1; udevadm settle; done
[[ -b $ROOTP && -b $SWAPP ]] || die "no $ROOTP and $SWAPP after partitioning"

step "file systems, with the live system's tools (formatPartitions)"
live mkfs.ext4 -F "$ROOTP" -L "$ROOT_LABEL"
live tune2fs -c0 -C0 -i1m "$ROOTP"
live mkswap -q "$SWAPP" -L "$SWAP_LABEL"
udevadm settle
uuid() { live blkid -s UUID -o value "$1"; }
ROOT_UUID=$(uuid "$ROOTP") SWAP_UUID=$(uuid "$SWAPP")
[[ -n $ROOT_UUID && -n $SWAP_UUID ]] || die "no UUID for $ROOTP or $SWAPP"
SWAP_OPTS=$(swap_options "$(lsblk -dbno DISC-GRAN "$SWAPP" | tr -d ' ')")

# --- mount --------------------------------------------------------------------------------
T=$L$TL
MOPTS=$(mount_options noatime,lazytime)
step "mounting the target at $TL ($MOPTS)"
mkdir -p "$T"
mount -t ext4 -o "$MOPTS" "$ROOTP" "$T"

# --- base: copyLinux, live-to-installed, installTabs ----------------------------------
step "copyLinux: cp -av of /live/aufs to $TL"
mapfile -t srcs < <(copy_sources "$L/live/aufs" | sed "s|^$L||")
echo "sources: ${srcs[*]}"
t0=$(date +%s)
n=$(live cp -av "${srcs[@]}" "$TL" | wc -l)
echo "copied $n entries in $(( $(date +%s) - t0 )) s, $(du -sh -x "$T" | cut -f1) in /"
[[ -d $T/opt ]] || install -d -m 755 "$T/opt"
mkdir -p "$T/tmp"; chmod 1777 "$T/tmp"
# Files written below from outside the target: none may be a link out of it
# (an absolute link would land on the stick's own file).
for f in etc/fstab etc/crypttab etc/hosts etc/hostname etc/mailname etc/defaultdomain etc/papersize \
    etc/timezone etc/adjtime etc/minstall.conf etc/default/grub etc/default/grub.d/zz-bko-build-no-os-prober.cfg \
    etc/passwd etc/group etc/shadow etc/gshadow etc/subuid etc/subgid etc/slimski.local.conf root/tester-password \
    var/log/minstall.log; do
    [[ ! -L $T/$f || $(readlink "$T/$f") != /* ]] || die "the image's /$f is a link to $(readlink "$T/$f")"
done
step "live-to-installed $TL"
# From the live user's home, as the desktop's Installer starts minstall:
# the script's relative globs (etc/*.bak, etc/*-) then match nothing there.
live sh -c "cd /root && /usr/sbin/live-to-installed $TL"
fstab_text "$ROOT_UUID" "$SWAP_UUID" "$SWAP_OPTS" >"$T/etc/fstab"
: >"$T/etc/crypttab"
sed 's/^/    /' "$T/etc/fstab"

step "the chroot, machine-id, the live user's home"
mkdir -p "$T/dev" "$T/sys" "$T/proc" "$T/run"
mount --rbind --make-rslave /dev "$T/dev"
mount --rbind --make-rslave /sys "$T/sys"
mount --rbind /proc "$T/proc"
mount -t tmpfs -o size=100m,nodev,mode=755 tmpfs "$T/run"
if [[ -d /run/udev ]]; then mkdir -p "$T/run/udev"; mount --rbind /run/udev "$T/run/udev"; fi
in_root() { chroot "$T" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root LANG=C.UTF-8 DEBIAN_FRONTEND=noninteractive "$@"; }
if [[ -x $T/usr/bin/desktop-menu || -x $T/usr/sbin/desktop-menu ]]; then in_root desktop-menu --write-out-global; fi
[[ -d $L/live/linux/home/$LIVE_USER ]] || rm -rf "${T:?}/home/${LIVE_USER:?}"
in_root rm -f /var/lib/dbus/machine-id /etc/machine-id
in_root dbus-uuidgen --ensure=/etc/machine-id
in_root dbus-uuidgen --ensure
[[ -s $T/etc/machine-id ]] || die "dbus-uuidgen made no /etc/machine-id"
for m in "rc5.d/S*virtualbox-guest-utils rc5.d/K01virtualbox-guest-utils" "rc4.d/S*virtualbox-guest-utils rc4.d/K01virtualbox-guest-utils" \
    "rc3.d/S*virtualbox-guest-utils rc3.d/K01virtualbox-guest-utils" "rc2.d/S*virtualbox-guest-utils rc2.d/K01virtualbox-guest-utils" \
    "rcS.d/S*virtualbox-guest-x11 rcS.d/K21virtualbox-guest-x11"; do
    for f in $T/etc/${m%% *}; do [[ ! -e $f ]] || mv -f "$f" "$T/etc/${m#* }"; done
done
for d in "$T"/media/sd*/; do [[ ! -d $d ]] || rmdir --ignore-fail-on-non-empty "$d"; done

# --- oobe: setComputerName, setLocale, setUserInfo -------------------------------------
step "host name $HOST, locale $LOCALE, time zone $TZONE"
entry=$(hosts_entry "$HOST" "$DOMAIN")
sed -E -i "s/^127\.0\.1\.1\s+.*/127.0.1.1    $entry/" "$T/etc/hosts"
grep -qE '^127\.0\.1\.1\s' "$T/etc/hosts" || echo "127.0.1.1    $entry" >>"$T/etc/hosts"
echo "$HOST" | cat >"$T/etc/hostname"
echo "$HOST" | cat >"$T/etc/mailname"
[[ ! -e $T/etc/dhcp/dhclient.conf ]] || sed -i "s/.*send host-name.*/send host-name \"$HOST\";/g" "$T/etc/dhcp/dhclient.conf"
echo "$DOMAIN" | cat >"$T/etc/defaultdomain"
in_root update-locale "LANG=$LOCALE"
echo letter >"$T/etc/papersize"
[[ -e $T/usr/share/zoneinfo/$TZONE ]] || die "the image has no zoneinfo for $TZONE"
ln -nfs "/usr/share/zoneinfo/$TZONE" "$T/etc/localtime"
live ln -nfs "/usr/share/zoneinfo/$TZONE" /etc/localtime
echo "$TZONE" >"$T/etc/timezone"
live sh -c "echo $TZONE > /etc/timezone"
live sh -c "printf '0.0 0 0.0\n0\nUTC\n' > /etc/adjtime"
# (the installer's hwclock --hctosys on the live system: not on the rescue)
live cp -f /etc/adjtime "$TL/etc/"
if [[ -e $L/etc/default/rcS ]]; then live cp -f /etc/default/rcS "$TL/etc/default"; fi
clock_12h "$T/etc/skel"

step "users: $USERNAME (the live user $LIVE_USER renamed), root locked"
in_root passwd -l root >/dev/null
umask 077
pw=$(head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20)
printf '%s\n' "$pw" >"$T/root/tester-password"
umask 022
chmod 600 "$T/root/tester-password"
printf '%s:%s' "$LIVE_USER" "$pw" | in_root chpasswd
unset pw
dpath=$T/home/$USERNAME
mkdir -p "$T/home"
[[ ! -e $dpath ]] || die "the image has a /home/$USERNAME"
cp -a "$T/etc/skel" "$dpath"
clock_12h "$dpath"
live chown -R "$LIVE_USER:$LIVE_USER" "$TL/home/$USERNAME"
chmod "$(dir_mode "$L/etc/adduser.conf")" "$dpath"
for f in etc/group etc/gshadow etc/passwd etc/shadow etc/subuid etc/subgid etc/slim.conf etc/slimski.local.conf \
    etc/lightdm/lightdm.conf etc/plasmalogin.conf.d/autologin.conf root/.gtkrc-2.0; do
    replace_in "$LIVE_USER" "$USERNAME" "$T/$f"
done
# Autologin left off.
replace_in auto_login '#auto_login' "$T/etc/slim.conf"
replace_in 'default_user ' '#default_user ' "$T/etc/slim.conf"
replace_in autologin_enabled '#autologin_enabled' "$T/etc/slimski.local.conf"
replace_in 'default_user ' '#default_user ' "$T/etc/slimski.local.conf"
replace_in 'autologin-user=' '#autologin-user=' "$T/etc/lightdm/lightdm.conf"
replace_in 'User=.*' 'User=' "$T/etc/sddm.conf"
replace_in 'User=.*' 'User=' "$T/etc/plasmalogin.conf.d/autologin.conf"
touch "$T/var/mail/$USERNAME"
rm -rf "${T:?}/home/$LIVE_USER"

# --- saveConfig (a stand-in), swapman (nothing: a swap partition) ------------------------
umask 077
printf '# antix-bootstrap.sh (BackOtter) installed this system from the rescue stick: minstall saves its choices here\n' >"$T/etc/minstall.conf"
umask 022
sync

# --- bootman: GRUB for BIOS, update-grub, debconf, initramfs ------------------------------
step "the boot loader: grub-install --target=i386-pc $DISK, from the live system"
for f in "$T"/boot/initrd.img-3.6*; do [[ ! -e $f ]] || rm -f "$f"; done
no_prober=$T/etc/default/grub.d/zz-bko-build-no-os-prober.cfg
[[ -d $T/etc/default/grub.d ]] || die "the image has no /etc/default/grub.d"
echo 'GRUB_DISABLE_OS_PROBER=true' >"$no_prober"
live grub-install --target=i386-pc --recheck --no-floppy --force --locales= "--boot-directory=$TL/boot" "$DISK"
# shellcheck disable=SC2016
live sh -c 'for f in /usr/share/locale/*/LC_MESSAGES/grub.mo; do [ -f "$f" ] && install -Dm644 "$f" "'"$TL"'/boot/grub/locale/$(basename $(dirname $(dirname "$f"))).mo"; done; true'
# non-live-cmdline's output for the default live boot ("quiet"), then the
# live /etc/default/grub's.
mapfile -t defparams < <(grub_default_params "$L/etc/default/grub")
cmdline=$(grub_cmdline quiet "" "${defparams[@]}")
sed -i -r "s|^(GRUB_CMDLINE_LINUX_DEFAULT=).*|\\1\"${cmdline//|/\\|}\"|" "$T/etc/default/grub"
grep -E '^GRUB_CMDLINE_LINUX_DEFAULT=' "$T/etc/default/grub" | sed 's/^/    /'
in_root update-grub 2>&1 | tail -n 3
grep -q '^[[:space:]]*linux[[:space:]]' "$T/boot/grub/grub.cfg" || die "/boot/grub/grub.cfg boots no kernel"
! grep -q '^[[:space:]]*menuentry .*(on /dev/' "$T/boot/grub/grub.cfg" ||
    die "/boot/grub/grub.cfg lists another disk's system (os-prober ran)"
dpath_id=$(in_root udevadm info "$DISK" | debconf_disk)
if [[ -n $dpath_id ]]; then
    printf 'grub-pc grub-pc/install_devices multiselect /dev/%s' "$dpath_id" | in_root debconf-set-selections
    echo "debconf: grub-pc/install_devices /dev/$dpath_id"
fi
step "update-initramfs -u -t -k all"
in_root update-initramfs -u -t -k all >"$W/update-initramfs.log" 2>&1 ||
    { tail -n 20 "$W/update-initramfs.log"; die "update-initramfs failed"; }
grep -E '^update-initramfs' "$W/update-initramfs.log" || true
for k in "$T"/boot/vmlinuz-*; do
    [[ -s $T/boot/initrd.img-${k##*/vmlinuz-} ]] || die "no /boot/initrd.img-${k##*/vmlinuz-}"
done

# --- BackShot1's SSH ---------------------------------------------------------------------
step "SSH for BackShot1: root by key only, the fixed host key, avahi-daemon under runit"
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -d -m 755 "$T/etc/ssh/sshd_config.d"
printf '# BackShot1: root by key only (antix-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
    >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_root ssh-keygen -A >/dev/null
# runit: /etc/service is runsvdir's (-> /etc/runit/runsvdir/current); a
# service is on when its link is there.  ssh's already is.
in_root test -x /etc/service/ssh/run || die "runit's /etc/service has no ssh"
[[ -d $T/etc/sv/avahi-daemon ]] || die "the image has no /etc/sv/avahi-daemon"
in_root test -e /etc/service/avahi-daemon || in_root ln -s /etc/sv/avahi-daemon /etc/service/avahi-daemon
[[ $(readlink "$T/usr/sbin/init") == */runit-init ]] || die "/usr/sbin/init isn't runit-init: $(readlink "$T/usr/sbin/init")"

# --- cleanup ------------------------------------------------------------------------------
step "tidying the build's own files"
rm -f "$no_prober"
umask 077
printf 'antix-bootstrap.sh (BackOtter) installed this system from the rescue stick: minstall copies its log here\n' >"$T/var/log/minstall.log"
umask 022
chmod 400 "$T/var/log/minstall.log"
rm -rf "${T:?}$TL"
cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" &&
    cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
! grep -q "^$LIVE_USER:" "$T/etc/passwd" || die "the live user $LIVE_USER is still in /etc/passwd"
grep -q "^$USERNAME:x:1000:1000:" "$T/etc/passwd" || die "/etc/passwd has no $USERNAME as uid 1000"
grep -q '^root:!' "$T/etc/shadow" || die "root's password isn't locked"

step "facts"
lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTTYPE,UUID "$DISK"
live sfdisk -d "$DISK" | grep -vE '^(device|unit|sector-size):'
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS "$T"
grep -E '^[[:space:]]*GRUB_(DEFAULT|SAVEDEFAULT|CMDLINE_LINUX_DEFAULT|CMDLINE_LINUX)=' "$T/etc/default/grub" || true
grep -m 4 -E '^\s*(menuentry|linux|initrd)\s' "$T/boot/grub/grub.cfg"
ls "$T/boot/grub/i386-pc/core.img" "$T"/boot/initrd.img-*
in_root debconf-show grub-pc 2>/dev/null | grep install_devices || true
in_root ls -l /etc/service/ | grep -E ' (ssh|avahi-daemon) ' || true
in_root id "$USERNAME"
cat "$T/etc/hostname"; grep -E '^127\.0\.1\.1' "$T/etc/hosts"
ls -l "$T/root/tester-password"
ssh-keygen -lf "$T/etc/ssh/ssh_host_ed25519_key.pub" 2>/dev/null || cat "$T/etc/ssh/ssh_host_ed25519_key.pub"
df -h "$T"

step "unmounting"
sync
trap - EXIT
teardown
rmdir "$W"
sync
echo BKO-ANTIX-INSTALL-OK
