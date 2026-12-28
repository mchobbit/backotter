#!/bin/bash
# Install AV Linux MX Edition 25.3.1 "Ease" (AVL_MXe-25.3.1-E-XFCE4_x64.iso;
# MX Linux 25 and Debian 13 trixie underneath) on a real machine from another
# running Linux (the BackOtter rescue stick), the way its installer does
# "Regular install using the entire disk" with "Encrypt" on a UEFI machine and
# nothing else changed, for BackShot1 (docs/design/av-linux.md).  The installer
# is MX's own minstall (gazelle-installer, the ISO's mx-installer 26.11mx25),
# and this script is mx-bootstrap.sh's, changed where the layout and the image
# differ.  The installer's commands are replayed step by step from its code
# (gazelle-installer at 4eaded3803: partman.cpp, autopart.cpp, crypto.cpp,
# base.cpp, core.cpp, oobe.cpp, swapman.cpp, bootman.cpp) and the ISO's own
# /usr/bin/live-to-installed.  The tools it runs on the live system
# (blkdiscard, parted, cryptsetup, mkfs, cp, mkswap) are the live system's own:
# the ISO's /antiX/linuxfs under a tmpfs overlay, chrooted into, with the
# squashfs at /live/aufs and /live/linux and the ISO at /live/boot-dev, where
# the live init has them.  As root, on the rescue booted by UEFI with Secure
# Boot off (AV Linux's kernel isn't signed), with a network that reaches
# deb.debian.org:
#
#   avlinux-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       AVL_MXe-25.3.1-E-XFCE4_x64.iso, its signature already checked
#             (gpg, on the build hosts); its size and sha256 are checked here
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the volume's passphrase (printf '%s', no final
#             newline, printable ASCII: what a person types in the installer
#             and at each boot)
#
# The disk, as minstall lays it out (UEFI, GPT, every partition named
# "primary"): the first and last 4 MiB blanked (blkdiscard), then from 1 MiB
#   p1  256 MiB   ESP, FAT32 "EFI-SYSTEM", /boot/efi
#   p2  1024 MiB  ext4 "boot", /boot
#   p3  the rest, to 1 or 2 MiB before the disk's end: LUKS2, opened as
#       luks-UUID, holding ext4 "rootAVL-MXe25", /, with /home in it
# Each ext4 gets tune2fs -c0 -C0 -i1m.  crypttab's one line has no keyscript:
# makeCrypttab adds decrypt_keyctl only for more than one volume.  Swap is the
# file /swap/swap (round(sqrt(RAM)) GiB).  The installer also sets zram to
# 100 % of the RAM, but the image masks zramswap.service, and the installer
# leaves it masked.
#
# The names come from AV Linux's own settings for the installer, the image's
# /etc/gazelle-installer-data/installer.conf, which minstall reads in place of
# MX's in /usr/share (app.cpp:171): Name and ShortName are both "AVL-MXe".  So
# GRUB with the signed shim is EFI/AVL-MXe, the boot entry is "AVL-MXe" and the
# root's label starts with rootAVL-MXe, not MX's names.
#
# The system: the squashfs copied by cp -av (base.cpp's list, which has no
# /srv), then live-to-installed, a new machine-id, the services, the host
# name (example.dom), en_US.UTF-8, letter paper, Europe/Paris, UTC in
# /etc/adjtime, the user "tester" made from the live user demo as setUserInfo
# does (automatic login off), root's password locked.  A random password in
# /root/tester-password (mode 600, printed nowhere).  The fallback copy of the
# loader in EFI/BOOT, GRUB_CMDLINE_LINUX_DEFAULT "quiet threadirqs splash".
# /sbin/init is systemd, the only init in the image.  Then, for BackShot1 only:
# Debian's openssh-server, root by key only, and the fixed host key.  ufw is
# off in the image and stays off.  Prints BKO-AVL-INSTALL-OK.
#
# Where this is not the installer: no live session ran, so its traces aren't
# there; old signatures on the disk's partitions are wiped first; no
# hwclock --hctosys and no zram swap on the rescue; crash dumps in the
# firmware's variables stay; update-grub runs with os-prober off (a build-time
# grub.d drop-in, removed after), so the stick and the drive aren't listed;
# /etc/minstall.conf and /var/log/minstall.log are stand-ins.

set -euo pipefail
USAGE="usage: avlinux-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_NAME=AVL_MXe-25.3.1-E-XFCE4_x64.iso
ISO_BYTES=5166333952
ISO_SHA256=d53ee20c9b38c270080823f3463b8cd12043baa0745fd2ac82e1dd25aae30498
ISO_VERSION="AVL_MXe-25.3.1-E-XFCE4_x64 Ease December 5, 2026"
KVER=7.3.6-1-liquorix-amd64
ZRAM_PCT=100
SAFETY_MIB=2     # partman.h's PARTMAN_SAFETY
ESP_MIB=256
BOOT_MIB=1024
# The installer wants about 12 GiB for / (base.cpp: 10.6 GiB of files, 4 KiB
# for each of 331065 inodes, 5 % more).  This leaves room for the swap file too.
ROOT_MIN_MIB=20480
# /etc/gazelle-installer-data/installer.conf: Name and ShortName AVL-MXe,
# Version 25 (partman.cpp:65-73, bootman.cpp:44).
ESP_LABEL=EFI-SYSTEM
BOOT_LABEL=boot
ROOT_LABEL=rootAVL-MXe25
EFI_ID=AVL-MXe
NVRAM_LABEL=AVL-MXe
SECURE_BOOT_VAR=/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c
EXT4_OPTS=noatime,lazytime
ESP_OPTS=noatime,lazytime,dmask=0002,fmask=0113,iocharset=ascii,utf8
# What Core::setService does here (core.cpp:135).  It looks for sysvinit's init
# in the image, not at PID 1, finds none, and so never calls update-rc.d.  For
# systemd it acts only on a unit that is a link where it is first found.  Of the
# services that installer.conf lists, and the "Samba" box's three, those are
# sudo and saned (links to /dev/null in /usr/lib/systemd/system).  The others
# are plain files, which stay as the image has them, or aren't in the image.
# zramswap is a plain file there too: its mask in /etc/systemd/system stays.
LINKED_SERVICES="sudo saned"
# homeexcludes.h: not kept in a copied home.
HOME_EXCLUDES=".cache .dbus .gvfs .Xauthority .ICEauthority .bash_history .zsh_history .python_history
    .local/share/mc/history .local/state/lesshst .local/share/xfce4/clipman .local/share/recently-used.xbel
    Live-usb-storage"
TZONE=Europe/Paris
LOCALE=en_US.UTF-8
USERNAME=tester
DOMAIN=example.dom
LIVE_USER=demo
TL=/mnt/antiX
W=/run/bko-avlinux
umask 022

die() { echo "avlinux-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# check_passphrase FILE: its shape, never its bytes: 8 to 512 of them,
# printable ASCII (typed at the boot prompt), no newline.
check_passphrase() {
    local n
    n=$(wc -c <"$1" | tr -d ' ')
    (( n >= 8 && n <= 512 )) || die "$1 is $n bytes: 8 to 512, please"
    [[ $(tail -c 1 "$1" | od -An -tx1 | tr -d ' ') != 0a ]] || die "$1 ends with a newline: it must be printf '%s' PASSPHRASE"
    [[ $(tr -dc '\r\n' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a newline or CR in it"
    [[ $(LC_ALL=C tr -d ' -~' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a character that isn't printable ASCII: it must be typeable at the boot prompt"
}

# secure_boot_on VAR: whether efivarfs's SecureBoot variable VAR (the EFI
# global variable GUID's) says on: its value, the byte after the four of
# attributes, is 1.  No variable: off; 0: off.  Fails closed: a variable
# that is there but can't be read, isn't four bytes of attributes and one
# of value, or holds anything else dies rather than passing for off.  od
# reads the whole variable, no -j or -N: the rescue's od (Ubuntu 26.10's
# uutils 0.12) fails "cannot skip past end of combined input" on an
# efivarfs file it is asked to skip in, where GNU od reads it.
secure_boot_on() {
    local out b=() x
    [[ -e $1 || -L $1 ]] || return 1
    out=$(od -An -t u1 -v "$1" 2>&1) || die "can't read $1 (${out//$'\n'/ }): whether Secure Boot is on can't be told"
    read -r -d '' -a b <<<"$out" || true
    for x in ${b[@]+"${b[@]}"}; do
        [[ $x =~ ^[0-9]+$ ]] || die "can't read $1 (od said: ${out//$'\n'/ }): whether Secure Boot is on can't be told"
    done
    (( ${#b[@]} == 5 )) || die "can't read $1: ${#b[@]} bytes, not four of attributes and one of value, so whether Secure Boot is on can't be told"
    case ${b[4]} in
        1) return 0 ;;
        0) return 1 ;;
        *) die "$1's value is ${b[4]}, not 0 or 1: whether Secure Boot is on can't be told" ;;
    esac
}

# --- The installer's rules, as functions (the unit tests run them) -----------------------

# root_mib DISK_BYTES: /'s size in MiB, the slider at 100 %, where it starts:
# all that partman's safety, the ESP and /boot leave (autopart.cpp's
# layoutHead), and no /home partition.  /boot is 1 GiB here: three times what
# the image's /boot takes is less (base.cpp:150).
root_mib() { echo $(( $1 / 1048576 - SAFETY_MIB - ESP_MIB - BOOT_MIB )); }

# mkpart_args DISK_BYTES: preparePartitions' parted mkpart arguments, one
# partition a line: from 1 MiB, each end its start plus its size.
mkpart_args() {
    local size e s=1
    for size in "$ESP_MIB" "$BOOT_MIB" "$(root_mib "$1")"; do
        e=$((s + size))
        echo "mkpart primary ${s}MiB ${e}MiB"
        s=$e
    done
}

# blank_args DISK_BYTES DISC_GRAN PHY_SEC: the two blkdiscard argument lists
# preparePartitions uses to blank the first and last 4 MiB (rounded up and
# down to the larger of the two granularities); -fvz when the disk can't
# discard.
blank_args() {
    local mb=1048576 gran=$2 opts=-fv
    (( $3 <= gran )) || gran=$3
    [[ $2 != 0 ]] || opts=-fvz
    echo "$opts -l $(( (4 * mb + gran - 1) / gran * gran ))"
    echo "$opts -o $(( ($1 - 4 * mb) / gran * gran ))"
}

# mount_options OPTIONS FSTYPE: mountPartitions' options: fstab's and its own.
mount_options() {
    case $2 in ext4) echo "$1,noinit_itable,async,noiversion" ;; *) echo "$1,async,noiversion" ;; esac
}

# fstab_text ROOT_LUKS BOOT_UUID ESP_UUID: makeFstab's /etc/fstab,
# its mounts by mount point.  The swap file's line comes later (swap_line).
fstab_text() {
    echo "# Pluggable devices are handled by uDev, they are not in fstab"
    echo "/dev/mapper/luks-$1 / ext4 $EXT4_OPTS 1 1"
    echo "UUID=$2 /boot ext4 $EXT4_OPTS 1 1"
    echo "UUID=$3 /boot/efi vfat $ESP_OPTS 0 0"
}
swap_line() { echo "/swap/swap swap swap defaults 0 0"; }

# crypttab_text LUKS_UUID ROTATIONAL DISC_GRAN: makeCrypttab's /etc/crypttab
# for one volume: no keyscript.
crypttab_text() {
    local o=luks
    [[ $2 != 0 ]] || o+=,no-read-workqueue,no-write-workqueue
    [[ $3 == 0 ]] || o+=,discard
    echo "luks-$1 UUID=$1 none $o"
}

# copy_sources ROOT: copyLinux's cp sources under ROOT (/live/aufs), in its
# order, those that exist: boot first, then base.cpp's rootSources, home last.
copy_sources() {
    local s
    for s in boot bin dev etc lib media mnt root sbin usr var initrd.img vmlinuz libx32 lib64 opt home; do
        [[ ! -e $1/$s && ! -L $1/$s ]] || echo "$1/$s"
    done
}

# hosts_rewrite HOSTS_FILE HOST DOMAIN: setComputerName's 127.0.1.1 line, in
# the place of the file's own, else at the end.
hosts_rewrite() {
    awk -v l="127.0.1.1    $2.$3 $2" '/^127\.0\.1\.1[ \t]/ { print l; f = 1; next } { print } END { if (!f) print l }' "$1"
}

# dir_mode ADDUSER_CONF: setUserInfo's mode for the new home: DIR_MODE, else 0700.
dir_mode() {
    local m
    m=$(sed -n 's/^[[:space:]]*DIR_MODE[[:space:]]*=[[:space:]]*//p' "$1" 2>/dev/null | tail -n 1 | tr -d '"') || m=
    echo "${m:-0700}"
}

# replace_in OLD NEW FILE: replaceStringInFile.
replace_in() { sed -i "s/$1/$2/g" "$3"; }

# swap_mib RAM_BYTES: SwapMan::recommended without hibernation, in MiB:
# round(sqrt(GiB)) GiB, or the RAM itself below 1 GiB.
swap_mib() { awk -v b="$1" 'BEGIN { g = 1073741824; print (b < g) ? int(b / 1048576) : int(sqrt(b / g) + 0.5) * 1024 }'; }

# zram_text PERCENT FILE: configureZRam's /etc/default/zramswap from the
# image's: MIni writes the settings again, without comments and empty lines.
zram_text() {
    awk -v p="$1" '/^[[:space:]]*#/ || !/=/ { next } /^PERCENT=/ { $0 = "PERCENT=" p } { print }' "$2"
}

# grub_cmdline [PARAM...]: bootman's GRUB_CMDLINE_LINUX_DEFAULT from
# non-live-cmdline's and the live /etc/default/grub's parameters: resume= and
# resume_offset= dropped, the first of each kept, vga=ask, toram=min,
# toram=store, BOOT_IMAGE=/antiX/vmlinuz, nosplash (installer.conf's
# RemoveNosplash) and empty ones dropped.
grub_cmdline() {
    local p q out=() have
    for p in "$@"; do
        case $p in
        ''|[Rr][Ee][Ss][Uu][Mm][Ee]=*|[Rr][Ee][Ss][Uu][Mm][Ee]_[Oo][Ff][Ff][Ss][Ee][Tt]=*) continue ;;
        vga=ask|toram=min|toram=store|BOOT_IMAGE=/antiX/vmlinuz|nosplash) continue ;;
        esac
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

# nvram_entries LABEL: efibootmgr's output on stdin; the numbers of the boot
# entries with exactly that label (bootman.cpp's pattern).
nvram_entries() {
    local l re='^Boot([0-9A-F]{4})\*?[[:space:]](.*)'$'\t''.*$'
    while IFS= read -r l; do
        if [[ $l =~ $re && ${BASH_REMATCH[2]} == "$1" ]]; then echo "${BASH_REMATCH[1]}"; fi
    done
}

# --- For BackShot1's SSH ------------------------------------------------------------------

# apt_refused: apt-get -s's output on stdin: what the chroot must not see
# apt do: remove a package, or put in another systemd or udev (the rescue's
# /dev is bound there), kernel or boot loader.
apt_refused() {
    awk '$1 == "Remv" { print "remove " $2 }
         $1 == "Inst" && $2 ~ /^(systemd|udev|libsystemd|libudev|sysvinit|initscripts|linux-|grub|shim)/ { print "install " $2 }'
}

# package_changes BEFORE AFTER: two lists of "NAME VERSION": what came in,
# was upgraded, or went.
package_changes() {
    awk 'NR == FNR { v[$1] = $2; next }
         !($1 in v) { print "new: " $1 " " $2; next }
         { if (v[$1] != $2) print "upgraded: " $1 " " v[$1] " -> " $2; delete v[$1] }
         END { for (p in v) print "removed: " p " " v[p] }' "$1" "$2"
}

# --- Arguments --------------------------------------------------------------------------
[[ $# -eq 4 ]] || die "$USAGE"
SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
[[ $EUID -eq 0 ]] || die "run it as root"
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
[[ $(cat /sys/firmware/efi/fw_platform_size 2>/dev/null || echo 64) == 64 ]] || die "the firmware isn't 64-bit: the installer would install GRUB for ia32"
[[ -s $ISO ]] || die "no $ISO"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
KEY=$KEYS/disk-passphrase
findmnt -rn /sys/firmware/efi/efivars >/dev/null || mount -t efivarfs efivarfs /sys/firmware/efi/efivars
if secure_boot_on "$SECURE_BOOT_VAR"; then
    die "Secure Boot is on: AV Linux's kernel isn't signed and wouldn't start; turn Secure Boot off in the firmware's setup"
fi
check_passphrase "$KEY"
for t in lsblk findmnt blockdev wipefs udevadm sha256sum chroot losetup cryptsetup find realpath cmp tac stat; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true

step "checking $(basename "$ISO")"
[[ $(stat -c %s "$ISO") -eq $ISO_BYTES ]] || die "$ISO is $(stat -c %s "$ISO") bytes, not $ISO_BYTES ($ISO_NAME)"
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256 ($ISO_NAME)"

# The disk, by serial and nothing else: not USB, nor the one holding the ISO
# or the keys (the backup drive), nor the stick's.
# Each check fails closed: a command that errors, or a block device whose
# disks can't be told, stops the run.
# on_disk SOURCE WHAT: dies if findmnt's SOURCE (a btrfs "[/subvol]" cut
# off) is on $DISK.  A source that is no block device (tmpfs, a network
# file system) is on no disk; a block device is on the disks under it
# (all of them: an md array or an LV may sit on several), a loop device on
# the one holding its backing file.
on_disk() {
    local s=${1%%\[*} d t l bf
    [[ -n $s ]] || die "can't tell what $2 is mounted from"
    [[ -b $s ]] || return 0
    d=$(lsblk -snlpo NAME,TYPE "$s" | awk '$2 == "disk" || $2 == "loop" { print $2, $1 }') ||
        die "lsblk can't tell which disk holds $2 ($s)"
    [[ -n $d ]] || die "can't tell which disk holds $2 ($s)"
    while read -r t l; do
        if [[ $t == disk ]]; then [[ $l != "$DISK" ]] || die "$2 is on $DISK"; continue; fi
        # shellcheck disable=SC2015  # die exits: no fall-through
        bf=$(losetup -nO BACK-FILE "$l" | sed 's/[[:space:]]*$//') && [[ $bf == /* ]] ||
            die "can't tell what file backs $l ($2)"
        bf=$(findmnt -nro SOURCE --target "$bf") || die "findmnt can't tell what holds $l's backing file ($2)"
        on_disk "$bf" "$2"
    done <<<"$d"
}
disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$SERIAL" '$2 == "disk" && $3 == s { print $1 }')
[[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] || die "not exactly one disk has serial $SERIAL (found: $(paste -sd ' ' - <<<"${disks:-none}"))"
DISK=$disks
tran=$(lsblk -dno TRAN "$DISK") || die "lsblk can't tell how $DISK (serial $SERIAL) is attached"
[[ ${tran//[[:space:]]/} != usb ]] || die "$DISK (serial $SERIAL) is a USB disk"
for p in "$ISO" "$KEYS"; do
    src=$(findmnt -nro SOURCE --target "$p") || die "findmnt can't tell what holds $p"
    on_disk "$src" "$p"
done
if src=$(findmnt -nro SOURCE /cdrom 2>/dev/null) && [[ -n $src ]]; then on_disk "$src" "the stick"; fi
mps=$(lsblk -nro MOUNTPOINTS "$DISK") || die "lsblk can't list what is mounted from $DISK"
if grep -q . <<<"$mps"; then die "something on $DISK is mounted"; fi
part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }
ESP=$(part 1) BOOTP=$(part 2) ROOTP=$(part 3)
bytes=$(blockdev --getsize64 "$DISK")
root_size=$(root_mib "$bytes")
(( root_size >= ROOT_MIN_MIB )) || die "$DISK is $((bytes / 1048576)) MiB: / would get $root_size MiB of it, and AV Linux needs $ROOT_MIN_MIB"

# --- The live system: the ISO's squashfs under a tmpfs, chrooted into -----------------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.  Its 2 GiB hold the overlay's writes: apt's lists and
# openssh-server's packages.  The system is copied from the squashfs straight
# to the disk.  The target is mounted inside the live root, at the
# installer's /mnt/antiX, so the live tools see it there.
OPENED=""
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
    [[ -z $OPENED || ! -e /dev/mapper/$OPENED ]] || cryptsetup close "$OPENED"
    if findmnt -rno TARGET | grep -qE "^$W(/|\$)"; then
        echo "avlinux-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-avlinux "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
SQFS=$W/iso/antiX/linuxfs
[[ -f $SQFS && -f $W/iso/version ]] || die "$ISO has no antiX/linuxfs or version"
[[ $(head -n 1 "$W/iso/version") == "$ISO_VERSION" ]] || die "$ISO's version is \"$(head -n 1 "$W/iso/version")\", not $ISO_VERSION"
mount -t squashfs -o loop,ro "$SQFS" "$W/lower"
SQ=$W/lower L=$W/live
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
grep -qx 'DISTRIB_ID=AVL_MXe' "$L/etc/lsb-release" || die "the ISO's live root isn't AV Linux (no DISTRIB_ID=AVL_MXe in its lsb-release)"
grep -qx 'VERSION_ID="13"' "$L/usr/lib/os-release" || die "the ISO's live root isn't Debian 13 underneath"
CONF=$L/etc/gazelle-installer-data/installer.conf
for l in "Name = $NVRAM_LABEL" "ShortName = $EFI_ID" "Version = 25"; do
    grep -qx "$l" "$CONF" || die "the image's /etc/gazelle-installer-data/installer.conf has no \"$l\": the installer would use other names"
done
# ufw is off in the image, so SSH needs no rule for port 22.
grep -qx 'ENABLED=no' "$L/etc/ufw/ufw.conf" || die "the image's ufw isn't off: it would keep SSH out"
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
# The live init's places: the squashfs at /live/linux, the live root's union at
# /live/aufs (here the squashfs itself: no live session changed anything),
# the medium at /live/boot-dev.
mkdir -p "$L/live/linux" "$L/live/aufs" "$L/live/boot-dev"
mount --bind -o ro "$SQ" "$L/live/linux"
mount --bind -o ro "$SQ" "$L/live/aufs"
mount --bind -o ro "$W/iso" "$L/live/boot-dev"
# The installer's environment (mprocess.cpp): the session's LANG, LC_ALL=C.UTF-8.
live() { chroot "$L" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root "LANG=$LOCALE" LC_ALL=C.UTF-8 "$@"; }
for t in blkdiscard parted partx cryptsetup mkfs.msdos mkfs.ext4 tune2fs mkswap mount blkid cp ln chown apt-get \
    dpkg-query live-to-installed; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done
live id "$LIVE_USER" >/dev/null || die "the live root has no user $LIVE_USER"
echo "image: $(head -n 1 "$W/iso/version"), $(sed -n 's/^PRETTY_NAME=//p' "$L/usr/lib/os-release") underneath," \
    "mx-installer $(live dpkg-query -W -f '${Version}' mx-installer)"

# --- openssh-server, fetched before the disk is touched ---------------------------------
# The image has no openssh-server, and BackShot1 needs one.  It comes from
# Debian's archive, whose signature apt checks.  Its packages are fetched
# here, by the live root's apt (the same packages, so the same answer as in
# the target), so that a missing network stops the run before anything is
# erased.  They are installed at the end, after the installer's own steps.
# Only debian.sources is read, not MX's, AV Linux's or WineHQ's, and no
# Contents files (apt-file's; 200 MB).
APT=(env DEBIAN_FRONTEND=noninteractive apt-get -q -y
    -o Dir::Etc::sourcelist=/etc/apt/sources.list.d/debian.sources -o Dir::Etc::sourceparts=-
    -o Acquire::IndexTargets::deb::Contents-deb::DefaultEnabled=false
    -o APT::Update::Error-Mode=any -o APT::Install-Recommends=false -o APT::Get::Remove=false)
step "fetching openssh-server from Debian's archive, for BackShot1"
[[ -s /etc/resolv.conf ]] || die "this rescue has no name server in /etc/resolv.conf: openssh-server comes from the network"
cp -L /etc/resolv.conf "$L/etc/resolv.conf"
live "${APT[@]}" update >"$W/apt.log" 2>&1 </dev/null || { tail -n 10 "$W/apt.log"; die "apt-get update failed (no network?)"; }
live "${APT[@]}" -s install openssh-server >"$W/apt-plan" 2>"$W/apt.log" </dev/null ||
    { tail -n 10 "$W/apt.log"; die "apt can't install openssh-server"; }
refused=$(apt_refused <"$W/apt-plan" | paste -sd ',' -)
[[ -z $refused ]] || die "with openssh-server, apt would also $refused: not in this chroot"
live "${APT[@]}" --download-only install openssh-server >"$W/apt.log" 2>&1 </dev/null ||
    { tail -n 10 "$W/apt.log"; die "fetching openssh-server failed"; }
grep '^Inst' "$W/apt-plan" | sed 's/^/    /'

# --- partman: the table, LUKS, the file systems --------------------------------------
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
for n in $(lsblk -lnpo NAME "$DISK"); do swapoff "$n" 2>/dev/null || true; done
# What sits on $DISK's partitions, children first (each once: an md array on
# two partitions is listed under both).  Wiping one that also sits on
# another disk (an md array, an LV of a wider volume group) would write
# there too, so any such stops the run; the rest is taken down, and only
# then are the partitions wiped.
holders=$(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 != "disk" && $2 != "part" && !seen[$1]++' | tac) ||
    die "lsblk can't list what sits on $DISK"
while read -r n t; do
    [[ -n $n ]] || continue
    case $t in crypt|lvm|raid*) ;; *) die "$n on $DISK is a $t: this script takes down only crypt, lvm and raid holders" ;; esac
    others=$(lsblk -snlpo NAME,TYPE "$n" | awk -v d="$DISK" '$2 == "disk" && $1 != d { print $1 }' | sort -u | paste -sd ' ' -) ||
        die "lsblk can't tell which disks $n sits on"
    [[ -z $others ]] || die "$n ($t) on $DISK also sits on $others: take it down by hand first"
done <<<"$holders"
while read -r n t; do
    case $t in
    crypt) cryptsetup close "$n" ;;
    lvm) command -v dmsetup >/dev/null || die "this system has no dmsetup for $n"; dmsetup remove "$n" ;;
    raid*) command -v mdadm >/dev/null || die "this system has no mdadm for $n"; mdadm --stop "$n" ;;
    esac
done <<<"$holders"
lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 != "disk" && $2 != "part" { f = 1 } END { exit f }' ||
    die "something still sits on $DISK's partitions"
lsblk -lnpo NAME "$DISK" | sort -r | xargs wipefs -aq
udevadm settle

gran=$(lsblk -dbno DISC-GRAN "$DISK" | tr -d ' ')
physec=$(lsblk -dbno PHY-SEC "$DISK" | tr -d ' ')
rota=$(lsblk -dno ROTA "$DISK" | tr -d ' ')
[[ $gran =~ ^[0-9]+$ && $physec =~ ^[0-9]+$ && $rota =~ ^[01]$ ]] || die "lsblk can't tell $DISK's discard granularity, sector size and rotation"
mapfile -t blank < <(blank_args "$bytes" "$gran" "$physec")
echo "discard granularity $gran, physical sector $physec, rotational $rota: blkdiscard ${blank[0]} / ${blank[1]}"
# shellcheck disable=SC2086
if ! live blkdiscard ${blank[0]} "$DISK"; then
    # The installer's fallback: zeroes when the discard fails.
    blank[0]=${blank[0]/-fv /-fvz } blank[1]=${blank[1]/-fv /-fvz }
    # shellcheck disable=SC2086
    live blkdiscard ${blank[0]} "$DISK"
fi
# shellcheck disable=SC2086
live blkdiscard ${blank[1]} "$DISK"
mapfile -t parts < <(mkpart_args "$bytes")
[[ ${#parts[@]} -eq 3 ]] || die "no table for a disk of $bytes bytes"
step "partitioning: the ESP, /boot and / ($root_size MiB)"
printf '    %s\n' "${parts[@]}"
live parted -s "$DISK" mklabel gpt
for p in "${parts[@]}"; do
    # shellcheck disable=SC2086
    live parted -s --align optimal "$DISK" $p
done
live parted -s "$DISK" set 1 esp on
live partx -u "$DISK"
udevadm settle
for _ in $(seq 20); do [[ -b $ESP && -b $BOOTP && -b $ROOTP ]] && break; sleep 1; udevadm settle; done
[[ -b $ESP && -b $BOOTP && -b $ROOTP ]] || die "no $ESP, $BOOTP and $ROOTP after partitioning"

step "LUKS2 on $ROOTP, with the live system's cryptsetup"
discards=()
[[ $gran == 0 ]] || discards=(--allow-discards)
live cryptsetup --batch-mode --key-size=512 --hash=sha512 luksFormat "$ROOTP" <"$KEY"
ROOT_LUKS=$(live cryptsetup luksUUID "$ROOTP")
[[ $ROOT_LUKS =~ ^[0-9a-f-]{36}$ ]] || die "$ROOTP's LUKS UUID is \"$ROOT_LUKS\""
OPENED=luks-$ROOT_LUKS
live cryptsetup ${discards[@]+"${discards[@]}"} open "$ROOTP" "$OPENED" --type luks <"$KEY"
ROOTDEV=/dev/mapper/$OPENED
udevadm settle

step "file systems, with the live system's tools (formatPartitions)"
live mkfs.msdos -F 32 -n "$ESP_LABEL" "$ESP"
mkext4() { live mkfs.ext4 -F "$1" -L "$2"; live tune2fs -c0 -C0 -i1m "$1"; }
mkext4 "$BOOTP" "$BOOT_LABEL"
mkext4 "$ROOTDEV" "$ROOT_LABEL"
udevadm settle
uuid() { live blkid -s UUID -o value "$1"; }
ESP_UUID=$(uuid "$ESP") BOOT_UUID=$(uuid "$BOOTP") ROOT_UUID=$(uuid "$ROOTDEV")
[[ -n $ESP_UUID && -n $BOOT_UUID && -n $ROOT_UUID ]] || die "no UUID for $ESP, $BOOTP or $ROOTDEV"

# --- mount --------------------------------------------------------------------------------
T=$L$TL
step "mounting the target at $TL"
mount_target() { live mount --mkdir -o "$(mount_options "$3" "$4")" "$1" "$TL$2"; }
mount_target "$ROOTDEV" "" "$EXT4_OPTS" ext4
mount_target "$BOOTP" /boot "$EXT4_OPTS" ext4
mount_target "$ESP" /boot/efi "$ESP_OPTS" vfat

# --- base: copyLinux, live-to-installed, installTabs ----------------------------------
# minstall's umask: the files it made in a real MX 25.3 system are 0664, and
# AV Linux starts it the same way (pkexec, from the live user's session).
umask 0002
step "copyLinux: cp -av of /live/aufs to $TL"
mapfile -t srcs < <(copy_sources "$L/live/aufs" | sed "s|^$L||")
echo "sources: ${srcs[*]}"
t0=$(date +%s)
n=$(live cp -av "${srcs[@]}" "$TL" 2>"$W/cp.err" | wc -l) || { tail -n 10 "$W/cp.err"; die "cp failed"; }
echo "copied $n entries in $(( $(date +%s) - t0 )) s, $(du -sh -x "$T" | cut -f1) in /"

# Paths written below from outside the target (by this shell, or by the live
# root's tools, whose / isn't the target's) must land inside the target as
# this shell follows their links, so that no link (absolute, a relative one
# climbing out, or a linked parent directory) lands a write on the stick's
# or the live root's own files.  WRITE_FILES are written through: each must
# resolve inside the target.  PLACE_FILES are replaced (rm -f, ln -nfs), or
# made only by the target's own tools in the chroot: only their directory
# must resolve inside the target, for /etc/localtime is an absolute link.
# WRITE_DIRS are directories files are written in.  Checked here, and again
# after apt has run.
TR=$(realpath "$T")
WRITE_FILES="etc/fstab etc/crypttab etc/samba/smb.conf etc/hosts etc/hostname etc/mailname etc/defaultdomain
    etc/dhcp/dhclient.conf etc/papersize etc/timezone etc/adjtime etc/passwd etc/group etc/shadow etc/gshadow
    etc/subuid etc/subgid etc/lightdm/lightdm.conf etc/minstall.conf swap/swap etc/default/zramswap
    etc/default/zramswap.bak etc/default/grub etc/default/grub.d/zz-bko-build-no-os-prober.cfg var/log/minstall.log
    root/tester-password usr/sbin/policy-rc.d root/.ssh/authorized_keys etc/ssh/sshd_config.d/10-backshot1.conf"
PLACE_FILES="etc/localtime etc/machine-id var/lib/dbus/machine-id
    etc/ssh/ssh_host_ed25519_key etc/ssh/ssh_host_ed25519_key.pub"
WRITE_DIRS="etc etc/default etc/default/grub.d etc/dhcp etc/ssh etc/ssh/sshd_config.d root root/.ssh home opt tmp
    swap var/mail var/log var/lib/dbus var/lib/apt/lists var/cache/apt/archives boot/grub boot/uefi-mt boot/efi mnt"
check_writes() {
    local f d r
    for f in $WRITE_FILES $WRITE_DIRS; do
        r=$(realpath -m -- "$T/$f") || die "the image's /$f doesn't resolve (a link loop?)"
        [[ $r == "$TR"/* ]] || die "the image's /$f resolves to $r, outside the target"
    done
    for f in $PLACE_FILES; do
        d=.
        [[ $f != */* ]] || d=${f%/*}
        r=$(realpath -m -- "$T/$d") || die "the image's /$d doesn't resolve (a link loop?)"
        [[ $r == "$TR" || $r == "$TR"/* ]] || die "the image's /$d (for /$f) resolves to $r, outside the target"
    done
}
check_writes
[[ -f $T/boot/vmlinuz-$KVER && -d $T/usr/lib/modules/$KVER ]] || die "the image has no /boot/vmlinuz-$KVER and its modules"

for h in "$T/root" "$T"/home/*; do
    [[ -d $h && ! -L $h ]] || continue
    for x in $HOME_EXCLUDES; do rm -rf "${h:?}/$x"; done
done
[[ -d $T/opt ]] || install -d -m 755 "$T/opt"
mkdir -p "$T/tmp"; chmod 1777 "$T/tmp"
step "live-to-installed $TL"
# From /usr/bin, where minstall-launcher goes: the script's relative globs
# (etc/*.bak, etc/*-) then match nothing.
live sh -c "cd /usr/bin && PATH=/usr/bin:/usr/sbin:/usr/local/bin live-to-installed $TL" >"$W/live-to-installed.log" 2>&1 </dev/null ||
    { tail -n 20 "$W/live-to-installed.log"; die "live-to-installed failed"; }
sed 's/^/    /' "$W/live-to-installed.log"
# init_is_systemd: /usr/sbin/init is the image's link to systemd.
# live-to-installed links init again only where the image has init-systemd and
# init-sysvinit beside it, as MX's does.
init_is_systemd() {
    [[ $(readlink "$T/usr/sbin/init") == ../lib/systemd/systemd && -x $T/usr/lib/systemd/systemd ]] ||
        die "/usr/sbin/init is a link to $(readlink "$T/usr/sbin/init"), not to systemd"
}
init_is_systemd
# These two empty files stop systemd's generators in the live session.
# live-to-installed names them with a leading slash, but its rm_file takes that
# off and adds the target: they go from the target, and only there.  Left
# behind, they'd keep systemd from mounting /boot and /boot/efi.
for f in systemd-fstab-generator systemd-gpt-auto-generator; do
    [[ ! -e $T/etc/systemd/system-generators/$f ]] || die "live-to-installed left /etc/systemd/system-generators/$f: fstab wouldn't be read"
done
fstab_text "$ROOT_LUKS" "$BOOT_UUID" "$ESP_UUID" >"$T/etc/fstab"
crypttab_text "$ROOT_LUKS" "$rota" "$gran" >"$T/etc/crypttab"
sed 's/^/    /' "$T/etc/fstab" "$T/etc/crypttab"

step "the chroot, machine-id"
live mount --mkdir --rbind --make-rslave /dev "$TL/dev"
live mount --mkdir --rbind --make-rslave /sys "$TL/sys"
live mount --mkdir --rbind /proc "$TL/proc"
live mount --mkdir -t tmpfs -o size=100m,nodev,mode=755 tmpfs "$TL/run"
if [[ -d $L/run/udev ]]; then live mount --mkdir --rbind /run/udev "$TL/run/udev"; fi
in_root_stdin() { chroot "$T" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root "LANG=$LOCALE" LC_ALL=C.UTF-8 "$@"; }
in_root() { in_root_stdin "$@" </dev/null; }
for t in systemctl dbus-uuidgen update-locale passwd chpasswd grub-install update-grub efibootmgr \
    update-initramfs lsinitramfs apt-get dpkg-query; do
    in_root sh -c "command -v $t" >/dev/null || die "the image has no $t"
done
in_root rm -f /var/lib/dbus/machine-id /etc/machine-id
in_root dbus-uuidgen --ensure=/etc/machine-id
in_root dbus-uuidgen --ensure
[[ -s $T/etc/machine-id ]] || die "dbus-uuidgen made no /etc/machine-id"

# --- oobe: the services, setComputerName, setLocale, setUserInfo -----------------------
# "enable" does fail for these two: their masks are in /usr/lib.  Errors don't
# stop the installer here.
step "services"
for s in $LINKED_SERVICES; do
    in_root systemctl unmask "$s.service" || true
    in_root systemctl enable "$s.service" || true
done 2>&1 | sed 's/^/    /'

step "host name $HOST, locale $LOCALE, time zone $TZONE"
replace_in WORKGROUP Workgroup "$T/etc/samba/smb.conf"
hosts_rewrite "$T/etc/hosts" "$HOST" "$DOMAIN" >"$W/hosts"
cat "$W/hosts" >"$T/etc/hosts"
echo "$HOST" >"$T/etc/hostname"
echo "$HOST" >"$T/etc/mailname"
sed -i "s/.*send host-name.*/send host-name \"$HOST\";/g" "$T/etc/dhcp/dhclient.conf"
# The image has no defaultdomain and no papersize: the installer makes them.
echo "$DOMAIN" >"$T/etc/defaultdomain"
in_root update-locale "LANG=$LOCALE"
echo letter >"$T/etc/papersize"
[[ -e $T/usr/share/zoneinfo/$TZONE ]] || die "the image has no zoneinfo for $TZONE"
ln -nfs "/usr/share/zoneinfo/$TZONE" "$T/etc/localtime"
echo "$TZONE" >"$T/etc/timezone"
# The installer sets the live system's files, then copies them.  Its
# hwclock --hctosys on the live system isn't for the rescue.
live sh -c "printf '0.0 0 0.0\n0\nUTC\n' >/etc/adjtime"
live cp -f /etc/adjtime "$TL/etc/"
# Nothing to copy or change after that: the image has no /etc/default/rcS, and
# of the files where the installer sets a 12-hour clock (setUserClockFormat)
# skel has only xfce4-panel.xml, without the %H it looks for.

step "users: $USERNAME (the live user $LIVE_USER renamed), root locked"
in_root passwd -l root >/dev/null
umask 077
pw=$(head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20)
printf '%s\n' "$pw" >"$T/root/tester-password"
umask 0002
printf '%s:%s' "$LIVE_USER" "$pw" | in_root_stdin chpasswd
unset pw
dpath=$T/home/$USERNAME
[[ ! -e $dpath && ! -L $dpath ]] || die "the image has a /home/$USERNAME"
live cp -a "$TL/etc/skel" "$TL/home/$USERNAME"
live chown -R "$LIVE_USER:$LIVE_USER" "$TL/home/$USERNAME"
chmod "$(dir_mode "$L/etc/adduser.conf")" "$dpath"
for f in group gshadow passwd shadow subuid subgid lightdm/lightdm.conf; do
    replace_in "$LIVE_USER" "$USERNAME" "$T/etc/$f"
done
# Automatic login left off.
replace_in 'autologin-user=' '#autologin-user=' "$T/etc/lightdm/lightdm.conf"
touch "$T/var/mail/$USERNAME"

# --- saveConfig (a stand-in) ----------------------------------------------------------------
umask 077
printf '# avlinux-bootstrap.sh (BackOtter) installed this system from the rescue stick: minstall saves its choices here\n' >"$T/etc/minstall.conf"
umask 0002
sync

# --- swapman: the swap file, zram ----------------------------------------------------------
ram=$(awk '$1 == "MemTotal:" { print $2 }' /proc/meminfo)
swap=$(swap_mib $((ram * 1024)))
step "swap: /swap/swap of $swap MiB, zram's setting $ZRAM_PCT % of the RAM ($ram KiB)"
install -d -m 700 "$T/swap"
live mkswap -q --size "${swap}M" --file "$TL/swap/swap"
swap_line >>"$T/etc/fstab"
cp "$T/etc/default/zramswap" "$T/etc/default/zramswap.bak"
zram_text "$ZRAM_PCT" "$T/etc/default/zramswap.bak" >"$W/zramswap"
cat "$W/zramswap" >"$T/etc/default/zramswap"
paste -sd ' ' "$W/zramswap" | sed 's/^/    /'

# --- bootman: GRUB, its boot entry, update-grub, the initramfs ----------------------------
step "the boot loader: grub-install --target=x86_64-efi --bootloader-id=$EFI_ID"
live mount -o remount,rw -t efivarfs efivarfs /sys/firmware/efi/efivars
dumps=$(find /sys/firmware/efi/efivars -maxdepth 1 -name '*dump*' | wc -l)
[[ $dumps == 0 ]] || echo "$dumps crash dumps in the firmware's variables: the installer would delete them, this script leaves them"
in_root grub-install --no-nvram --force-extra-removable --target=x86_64-efi "--bootloader-id=$EFI_ID" --recheck --locales= \
    --efi-directory=/boot/efi
# shellcheck disable=SC2016
in_root sh -c 'for f in /usr/share/locale/*/LC_MESSAGES/grub.mo; do [ -f "$f" ] && install -Dm644 "$f" "/boot/grub/locale/$(basename $(dirname $(dirname "$f"))).mo"; done; true'
efi=/boot/efi/EFI
for f in shimx64.efi grubx64.efi fbx64.efi grub.cfg; do
    [[ -s $T$efi/$EFI_ID/$f ]] || die "grub-install put no EFI/$EFI_ID/$f on the ESP"
done
in_root cp -p "$efi/$EFI_ID/fbx64.efi" "$efi/BOOT/"
in_root mkdir -p "$efi/debian"
in_root cp -p "$efi/$EFI_ID/grub.cfg" "$efi/debian/"
for n in $(in_root efibootmgr | nvram_entries "$NVRAM_LABEL"); do in_root efibootmgr -qBb "$n"; done
in_root efibootmgr -qcL "$NVRAM_LABEL" -d "$DISK" -p 1 -l "/EFI/$EFI_ID/shimx64.efi"
# non-live-cmdline's output for the default live boot, then the live
# /etc/default/grub's.  The live menu's first entry has "quiet threadirqs
# splasht nosplash", and the script drops the last two; it and bootman drop the
# words of the kernel's own CONFIG_CMDLINE, none of which is in either.
mapfile -t defparams < <(grub_default_params "$L/etc/default/grub")
cmdline=$(grub_cmdline quiet threadirqs "${defparams[@]}")
sed -i -r "s|^(GRUB_CMDLINE_LINUX_DEFAULT=).*|\\1\"${cmdline//|/\\|}\"|" "$T/etc/default/grub"
grep -E '^GRUB_CMDLINE_LINUX_DEFAULT=' "$T/etc/default/grub" | sed 's/^/    /'
install -d -m 755 "$T/boot/uefi-mt"
live cp /live/boot-dev/boot/uefi-mt/mtest-64.efi "$TL/boot/uefi-mt"
no_prober=$T/etc/default/grub.d/zz-bko-build-no-os-prober.cfg
[[ -d $T/etc/default/grub.d ]] || die "the image has no /etc/default/grub.d"
echo 'GRUB_DISABLE_OS_PROBER=true' >"$no_prober"
in_root update-grub >"$W/update-grub.log" 2>&1 || { tail -n 10 "$W/update-grub.log"; die "update-grub failed"; }
rm -f "$no_prober"
# It writes the new one beside the old and keeps no .bak: twice 217 MiB, in
# /boot's 1 GiB.
step "update-initramfs -u -t -k all"
in_root update-initramfs -u -t -k all >"$W/update-initramfs.log" 2>&1 ||
    { tail -n 20 "$W/update-initramfs.log"; die "update-initramfs failed"; }
grep -iE '^update-initramfs|warning|error' "$W/update-initramfs.log" || true

# --- cleanup's files ------------------------------------------------------------------------
umask 077
printf 'avlinux-bootstrap.sh (BackOtter) installed this system from the rescue stick: minstall copies its log here\n' >"$T/var/log/minstall.log"
chmod 400 "$T/var/log/minstall.log"
rm -rf "${T:?}$TL"
umask 022

# --- BackShot1's SSH ---------------------------------------------------------------------
step "SSH for BackShot1: openssh-server, root by key only, the fixed host key"
versions() { in_root dpkg-query -W -f '${db:Status-Status} ${binary:Package} ${Version}\n' | awk '$1 == "installed" { print $2, $3 }' | LC_ALL=C sort; }
versions >"$W/packages.before"
printf '#!/bin/sh\nexit 101\n' >"$T/usr/sbin/policy-rc.d"
chmod 755 "$T/usr/sbin/policy-rc.d"
# The packages fetched above, from the live root's directories.
for d in var/lib/apt/lists var/cache/apt/archives; do mount --bind "$L/$d" "$T/$d"; done
in_root "${APT[@]}" --no-download install openssh-server >"$W/apt.log" 2>&1 || { tail -n 20 "$W/apt.log"; die "apt-get install openssh-server failed"; }
for d in var/lib/apt/lists var/cache/apt/archives; do umount "$T/$d"; done
rm -f "$T/usr/sbin/policy-rc.d" "$T"/var/cache/apt/*.bin
versions >"$W/packages.after"
package_changes "$W/packages.before" "$W/packages.after" | sed 's/^/    /'
[[ $(in_root dpkg-query -W -f '${db:Status-Status}' openssh-server 2>/dev/null) == installed ]] || die "openssh-server isn't installed"
# The package's script enables the unit: policy-rc.d denies only its start.
in_root systemctl enable ssh.service >/dev/null 2>&1 || true
[[ -z $(in_root dpkg --audit) ]] || { in_root dpkg --audit; die "dpkg has packages that aren't configured"; }
check_writes
grep -qE '^[[:space:]]*Include[[:space:]]+/etc/ssh/sshd_config\.d/\*\.conf' "$T/etc/ssh/sshd_config" ||
    die "/etc/ssh/sshd_config doesn't include sshd_config.d/*.conf"
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -d -m 755 "$T/etc/ssh/sshd_config.d"
printf '# BackShot1: root by key only (avlinux-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
    >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_root ssh-keygen -A >/dev/null

step "checking"
cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key"
init_is_systemd
! grep -q "$LIVE_USER" "$T/etc/passwd" || die "the live user $LIVE_USER is still in /etc/passwd"
grep -q "^$USERNAME:x:1000:1000:" "$T/etc/passwd" || die "/etc/passwd has no $USERNAME as uid 1000"
grep -q '^root:!' "$T/etc/shadow" || die "root's password isn't locked"
for s in ssh connman avahi-daemon; do
    [[ $(in_root systemctl is-enabled "$s.service" 2>/dev/null) == enabled ]] || die "$s.service isn't enabled"
done
[[ -L $T/etc/systemd/system/display-manager.service ]] || die "no display manager is enabled"
[[ $(readlink "$T/etc/systemd/system/zramswap.service") == /dev/null ]] || die "zramswap.service isn't masked, as it is in the image"
for f in usr/sbin/policy-rc.d "etc/default/grub.d/${no_prober##*/}"; do
    [[ ! -e $T/$f ]] || die "the build's /$f is still there"
done
# GRUB: the first entry boots this kernel on this root, and no other system
# is listed (10_linux names the root by its file system's UUID).
cfg=$T/boot/grub/grub.cfg
got=$(awk '$1 == "linux" { $1 = $1; print; exit }' "$cfg")
want="linux /vmlinuz-$KVER root=UUID=$ROOT_UUID ro $cmdline"
[[ $got == "$want" ]] || die "/boot/grub/grub.cfg's first entry has \"$got\", not \"$want\""
got=$(awk '$1 == "initrd" { $1 = $1; print; exit }' "$cfg")
[[ $got == "initrd /initrd.img-$KVER" ]] || die "/boot/grub/grub.cfg's first entry has \"$got\", not \"initrd /initrd.img-$KVER\""
! grep -q '^[[:space:]]*menuentry .*(on /dev/' "$cfg" || die "/boot/grub/grub.cfg lists another disk's system (os-prober ran)"
# The initramfs: the root's volume and cryptsetup.  No keyscript: cryptroot's
# hook copies one only where crypttab names it.
in_root lsinitramfs "/boot/initrd.img-$KVER" >"$W/initrd.list"
for f in 'cryptroot/crypttab' '(usr/)?s?bin/cryptsetup'; do
    grep -qE "^$f\$" "$W/initrd.list" || die "/boot/initrd.img-$KVER has no $f"
done
! grep -q decrypt_keyctl "$W/initrd.list" || die "/boot/initrd.img-$KVER has decrypt_keyctl, which this layout doesn't use"
# The firmware: one entry "AVL-MXe", on this ESP, first in the boot order.
nvram=$(in_root efibootmgr -v)
entry=$(nvram_entries "$NVRAM_LABEL" <<<"$nvram")
[[ $entry =~ ^[0-9A-F]{4}$ ]] || die "the firmware has not exactly one \"$NVRAM_LABEL\" boot entry: ${entry:-none}"
partuuid=$(live blkid -s PARTUUID -o value "$ESP")
grep "^Boot$entry" <<<"$nvram" | grep -qi "$partuuid" || die "boot entry $entry isn't on $ESP ($partuuid)"
order=$(sed -n 's/^BootOrder: //p' <<<"$nvram")
[[ ${order%%,*} == "$entry" ]] || die "boot entry $entry isn't first in the boot order ($order)"
# The passphrase in no file of the new system's /etc, /root or /boot (read
# by grep from the key file: never a command line).  Only grep's status 1,
# all searched and nothing found, is a pass.
rc=0
leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot") || rc=$?
(( rc < 2 )) || die "the search for the passphrase failed (grep: $rc)${leaks:+; it is in $(paste -sd ' ' - <<<"$leaks")}"
(( rc == 1 )) || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"

step "facts"
lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,UUID "$DISK"
live sfdisk -d "$DISK" | grep '^/dev/'
echo "$ROOTP: $(live cryptsetup luksDump "$ROOTP" | awk '$1 ~ /^(Version|UUID|PBKDF|Memory|Cipher|Key):$/ && !seen[$1]++ { printf "%s ", $0 }' | tr -s '[:space:]' ' ')"
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS -R "$T" | grep -E ' (ext4|vfat) ' | sed "s|^$T|/|; s|^//|/|" || true
grep -v '^#' "$T/etc/fstab"
cat "$T/etc/crypttab"
echo "/sbin/init: $(readlink "$T/usr/sbin/init")"
ls -l "$T/swap/swap" "$T/root/tester-password" "$T/boot/initrd.img-$KVER"
awk '$1 == "menuentry" || $1 == "submenu" || $1 == "linux"' "$cfg" | cut -c 1-140
find "$T/boot/efi" -type f | sed "s|^$T||" | LC_ALL=C sort
grep -E "^(BootOrder|Boot$entry)" <<<"$nvram"
for s in ssh connman avahi-daemon display-manager ufw zramswap; do echo "$s: $(in_root systemctl is-enabled "$s.service" 2>&1 || true)"; done
grep '^ENABLED=' "$T/etc/ufw/ufw.conf" | sed 's/^/ufw.conf: /'
in_root id "$USERNAME"
cat "$T/etc/hostname"; grep -E '^127\.0\.1\.1' "$T/etc/hosts"
in_root dpkg-query -W -f '${Package} ${Version}\n' mx-installer openssh-server openssh-client cryptsetup-initramfs \
    grub-efi-amd64-signed shim-signed connman ufw
in_root ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub
df -h "$T" "$T/boot" "$T/boot/efi"

step "unmounting"
sync
trap - EXIT
teardown
cryptsetup close "$OPENED" || die "$OPENED can't be closed: something still uses it"
rmdir "$W"
sync
echo BKO-AVL-INSTALL-OK
