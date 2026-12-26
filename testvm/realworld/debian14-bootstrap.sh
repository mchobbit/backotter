#!/bin/bash
# Install Debian 14 "forky" (testing) on a real machine from another running
# Linux (the BackOtter rescue stick), the way the Debian installer (d-i) of
# the weekly netinst debian-testing-amd64-netinst.iso (2026-12-14) does it
# with manual partitioning and encrypted volumes, for BackShot1
# (docs/design/debian14.md).  d-i's steps are replayed with Debian's own
# tools: base-installer's debootstrap from the ISO (the ISO's own
# debootstrap-udeb, its pool as the mirror), apt-setup's network mirror,
# pkgsel (the standard task, the SSH server task), grub-installer, user-setup,
# finish-install.  As root, on the rescue:
#
#   debian14-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       debian-testing-amd64-netinst.iso, the weekly build of
#             2026-12-14 (976224256 bytes); its sha256 is checked here.
#             DEBIAN14_ISO_SHA256=SUM accepts another build (a later weekly
#             one, checked against Debian's signed SHA256SUMS by whoever
#             sets it); the size is then not checked
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the volumes' passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at d-i's
#             "Encryption passphrase" and at the initramfs's prompt on each
#             boot)
#
# The disk (UEFI, GPT, 1 MiB alignment, as partman makes it):
#   p1  at 1 MiB, 512 MiB, ESP, FAT32 (mkfs.fat -F 32), /boot/efi
#   p2  1 GiB, ext4, /boot (plain: GRUB reads it without cryptodisk)
#   p3  LUKS2 -> XFS, /                (40% of the space between p2 and p6)
#   p4  LUKS2 -> btrfs, /home          (30%)
#   p5  LUKS2 -> ZFS pool tank, /tank  (the rest; zfs-dkms, zfsutils-linux
#       from contrib; a data pool, not the root)
#   p6  4 GiB, swap (plain), the last MiB of the disk left free
# Each LUKS2 volume is luksFormat'ed with cryptsetup's defaults and the
# passphrase, and opened as partman-crypto names it: <partition>_crypt
# (nvme0n1p3_crypt).  The initramfs (cryptsetup-initramfs) opens / and asks
# for the passphrase there, once: crypttab's key field "none", as d-i
# writes it.  /home's and tank's volumes each get a second key slot holding
# a key file on the encrypted root, /etc/cryptsetup-keys.d/<name>.key (512
# random bytes, mode 400), which crypttab names: systemd-cryptsetup opens
# them after the root is up, so the initramfs's prompt is the only one.  No
# key is in the initramfs (/boot is plain).  BackShot1's bs1-adopt then
# finds family D (the root's volume, typed in initramfs-tools' cryptroot)
# and two volumes of their own (the key files).
#
# fstab by UUID (the file systems'), d-i's options: / xfs defaults 0 0,
# /boot ext4 defaults 0 2, /boot/efi vfat umask=0077 0 1, /home btrfs
# defaults 0 0, the swap sw 0 0; tank mounts itself (zfs-mount.service).
# The resume device RESUME=UUID=<swap> in initramfs-tools' conf.d/resume.
# GRUB: grub-efi-amd64, grub-efi-amd64-signed and shim-signed; grub-install
# --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=debian (shim,
# the signed GRUB, mm and the grub.cfg stub in EFI/debian, the NVRAM entry
# "debian" for shimx64.efi; no removable-path copy, d-i's default), then
# update-grub.  No GRUB_ENABLE_CRYPTODISK: /boot is plain.
#
# The user "tester" (d-i's user-setup with the root password left empty:
# root locked, the user in sudo and user-setup's default groups), a random
# password in /root/tester-password (mode 600, printed nowhere); en_US.UTF-8,
# Europe/Paris, the US keyboard; ifupdown with DHCP on the interface the
# rescue's default route uses (netcfg's /etc/network/interfaces).  For
# BackShot1: root by key only (authorized_keys), the fixed host key,
# avahi-daemon (HOSTNAME.local).  Needs the stick's wired network
# (deb.debian.org).  The passphrase is read only by cryptsetup, from
# KEYS_DIR on its stdin: never printed, logged, copied or put on a command
# line, and checked to be in no file of the new system.  Prints
# BKO-DEBIAN14-INSTALL-OK.
#
# Where this is not d-i: the partitions and file systems are made with the
# rescue's sfdisk, cryptsetup, mkfs.* and zpool, not d-i's udebs (partman's
# layout and options replayed); the pool is created by the rescue's OpenZFS
# with the target's feature set (compatibility=openzfs-X.Y-linux when the
# rescue's OpenZFS is newer than forky's); /usr/sbin/policy-rc.d keeps
# package scripts from starting services in the chroot (removed after); no
# os-prober (d-i installs it, but here it would list the stick), no
# installation-report or popularity-contest; debootstrap runs with a wget
# stand-in on its PATH (the rescue has no wget, which debootstrap demands
# even for a file: mirror it copies with cp).

set -euo pipefail
USAGE="usage: debian14-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_NAME=debian-testing-amd64-netinst.iso
ISO_SHA256_PINNED=99c06320d9d3cf4ffb3105511d58690a4c993644877e21233e317aef3191113a
ISO_SIZE_PINNED=976224256
ISO_SHA256=${DEBIAN14_ISO_SHA256:-$ISO_SHA256_PINNED}
SUITE=forky
MIRROR=http://deb.debian.org/debian/
SECURITY=http://security.debian.org/debian-security
COMPONENTS="main contrib non-free-firmware"
# The layout, in MiB: the ESP at 1 MiB, /boot, the swap at the end; the
# space between /boot and the swap split ROOT_PCT / HOME_PCT / the rest for
# the root, /home and tank; MIN_DATA_MIB at least (the root holds the
# compiler zfs-dkms builds with).
START_MIB=1
ESP_MIB=512
BOOT_MIB=1024
SWAP_MIB=4096
ROOT_PCT=40
HOME_PCT=30
MIN_DATA_MIB=24576
GUID_ESP=C12A7328-F81F-11D2-BA4B-00A0C93EC93B
GUID_LINUX=0FC63DAF-8483-4772-8E79-3D69D8477DE4
GUID_SWAP=0657FD6D-A4AB-43C4-84E5-0933C84B4F4F
EFI_ID=debian
POOL=tank
KEYDIR=/etc/cryptsetup-keys.d
KEYFILE_BYTES=512
TZONE=Europe/Paris
LOCALE=en_US.UTF-8
USERNAME=tester
# user-setup's passwd/user-default-groups, and sudo (root's password left
# empty); those the system has.
USER_GROUPS="audio bluetooth cdrom debian-tor dip floppy lpadmin netdev plugdev scanner video users sudo"
W=/run/bko-debian14
umask 022

die() { echo "debian14-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# --- d-i's rules, as functions (unit tests can run them) ---------------------------------

# check_passphrase FILE: its shape, never its bytes: 8 to 512 of them,
# printable ASCII (typed at the initramfs's prompt), no newline.
check_passphrase() {
    local n
    n=$(wc -c <"$1" | tr -d ' ')
    (( n >= 8 && n <= 512 )) || die "$1 is $n bytes: 8 to 512, please"
    [[ $(tail -c 1 "$1" | od -An -tx1 | tr -d ' ') != 0a ]] || die "$1 ends with a newline: it must be printf '%s' PASSPHRASE"
    [[ $(tr -dc '\r\n' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a newline or CR in it"
    [[ $(LC_ALL=C tr -d ' -~' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a character that isn't printable ASCII: it must be typeable at the boot prompt"
}

# layout_sfdisk SECTOR_BYTES SECTORS: the partition table, as sfdisk input:
# p1-p6 as above, whole MiB, the swap ending a MiB (or more) before the
# disk's end (the backup GPT).  Dies on a disk too small for MIN_DATA_MIB.
layout_sfdisk() {
    local lss=$1 n=$2 mib end s data root home tank
    mib=$((1048576 / lss))
    end=$(( n / mib - 1 ))
    data=$(( end - SWAP_MIB - START_MIB - ESP_MIB - BOOT_MIB ))
    (( data >= MIN_DATA_MIB )) || die "the disk leaves $data MiB for /, /home and tank, not $MIN_DATA_MIB"
    root=$(( data * ROOT_PCT / 100 ))
    home=$(( data * HOME_PCT / 100 ))
    tank=$(( data - root - home ))
    echo "label: gpt"
    s=$START_MIB
    echo "start=$((s * mib)), size=$((ESP_MIB * mib)), type=$GUID_ESP"; s=$((s + ESP_MIB))
    echo "start=$((s * mib)), size=$((BOOT_MIB * mib)), type=$GUID_LINUX"; s=$((s + BOOT_MIB))
    echo "start=$((s * mib)), size=$((root * mib)), type=$GUID_LINUX"; s=$((s + root))
    echo "start=$((s * mib)), size=$((home * mib)), type=$GUID_LINUX"; s=$((s + home))
    echo "start=$((s * mib)), size=$((tank * mib)), type=$GUID_LINUX"; s=$((s + tank))
    echo "start=$((s * mib)), size=$((SWAP_MIB * mib)), type=$GUID_SWAP"
}

# crypt_name PARTITION: partman-crypto's mapping name, <basename>_crypt.
crypt_name() { printf '%s_crypt\n' "${1##*/}"; }

# fstab_text ROOT_UUID BOOT_UUID ESP_UUID HOME_UUID SWAP_UUID ROOT_MAP
# HOME_MAP BOOTP ESP SWAPP: /etc/fstab as d-i's finish-install leaves it
# (by UUID; "was on ... during installation" comments).
fstab_text() {
    cat <<'EOF'
# /etc/fstab: static file system information.
#
# Use 'blkid' to print the universally unique identifier for a
# device; this may be used with UUID= as a more robust way to name devices
# that works even if disks are added and removed. See fstab(5).
#
# systemd generates mount units based on this file, see systemd.mount(5).
# Please run 'systemctl daemon-reload' after you make changes here.
#
# <file system> <mount point>   <type>  <options>       <dump>  <pass>
EOF
    printf '# / was on /dev/mapper/%s during installation\n' "$6"
    printf 'UUID=%s /               xfs     defaults        0       0\n' "$1"
    printf '# /boot was on %s during installation\n' "$8"
    printf 'UUID=%s /boot           ext4    defaults        0       2\n' "$2"
    printf '# /boot/efi was on %s during installation\n' "$9"
    printf 'UUID=%s  /boot/efi       vfat    umask=0077      0       1\n' "$3"
    printf '# /home was on /dev/mapper/%s during installation\n' "$7"
    printf 'UUID=%s /home           btrfs   defaults        0       0\n' "$4"
    printf '# swap was on %s during installation\n' "${10}"
    printf 'UUID=%s none            swap    sw              0       0\n' "$5"
}

# crypttab_text ROOT_MAP ROOT_LUKS HOME_MAP HOME_LUKS TANK_MAP TANK_LUKS:
# /etc/crypttab: the root typed (none), /home and tank with their key files.
crypttab_text() {
    printf '%s UUID=%s none luks,discard\n' "$1" "$2"
    printf '%s UUID=%s %s/%s.key luks,discard\n' "$3" "$4" "$KEYDIR" "$3"
    printf '%s UUID=%s %s/%s.key luks,discard\n' "$5" "$6" "$KEYDIR" "$5"
}

# hosts_text HOSTNAME: netcfg's /etc/hosts (no domain).
hosts_text() {
    printf '127.0.0.1\tlocalhost\n127.0.1.1\t%s\n\n' "$1"
    printf '# The following lines are desirable for IPv6 capable hosts\n'
    printf '::1     localhost ip6-localhost ip6-loopback\nff02::1 ip6-allnodes\nff02::2 ip6-allrouters\n'
}

# interfaces_text IFACE: netcfg's /etc/network/interfaces for DHCP on IFACE.
interfaces_text() {
    cat <<EOF
# This file describes the network interfaces available on your system
# and how to activate them. For more information, see interfaces(5).

source /etc/network/interfaces.d/*

# The loopback network interface
auto lo
iface lo inet loopback

# The primary network interface
allow-hotplug $1
iface $1 inet dhcp
EOF
}

# sources_text LEVEL: apt-setup's sources.list for a netinst with a network
# mirror (the CD line commented out, its quotes as _), contrib added for
# ZFS: LEVEL 2 the suite, its security and updates suites; 1 without
# updates; 0 the suite alone (apt-setup leaves out a suite the mirror lacks).
sources_text() {
    printf '#deb cdrom:[%s]/ %s main non-free-firmware\n\n' "${DISK_INFO//\"/_}" "$SUITE"
    printf 'deb %s %s %s\n' "$MIRROR" "$SUITE" "$COMPONENTS"
    printf 'deb-src %s %s %s\n' "$MIRROR" "$SUITE" "$COMPONENTS"
    if (( $1 >= 1 )); then
        printf '\ndeb %s %s-security %s\n' "$SECURITY" "$SUITE" "$COMPONENTS"
        printf 'deb-src %s %s-security %s\n' "$SECURITY" "$SUITE" "$COMPONENTS"
    fi
    if (( $1 >= 2 )); then
        printf '\n# %s-updates, to get updates before a point release is made;\n' "$SUITE"
        printf '# see https://www.debian.org/doc/manuals/debian-reference/ch02.en.html#_updates_and_backports\n'
        printf 'deb %s %s-updates %s\n' "$MIRROR" "$SUITE" "$COMPONENTS"
        printf 'deb-src %s %s-updates %s\n' "$MIRROR" "$SUITE" "$COMPONENTS"
    fi
}

# zfs_xy VERSION: OpenZFS's X.Y from a package or `zfs version` string
# (2.3.4-1, zfs-2.4.0-1ubuntu1, 1:2.3.4-2).
zfs_xy() { sed -nE 's/^(zfs-)?([0-9]+:)?([0-9]+\.[0-9]+).*/\3/p' <<<"$1" | head -n 1; }

# zfs_compat RESCUE_XY TARGET_XY: the compatibility property the pool is
# created with: the target's feature set when the rescue's OpenZFS is newer,
# else none (the rescue's features are all the target's).
zfs_compat() {
    if [[ $1 != "$2" && $(printf '%s\n%s\n' "$1" "$2" | sort -V | tail -n 1) == "$1" ]]; then
        echo "openzfs-$2-linux"
    fi
}

# --- Arguments --------------------------------------------------------------------------
[[ $# -eq 4 ]] || die "$USAGE"
SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
[[ $ISO_SHA256 =~ ^[0-9a-f]{64}$ ]] || die "DEBIAN14_ISO_SHA256 isn't a sha256"
[[ $EUID -eq 0 ]] || die "run it as root"
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
[[ $(cat /sys/firmware/efi/fw_platform_size 2>/dev/null || echo 64) == 64 ]] || die "the firmware isn't 64-bit"
[[ -s $ISO ]] || die "no $ISO"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
KEY=$KEYS/disk-passphrase
check_passphrase "$KEY"
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot losetup cryptsetup sfdisk mkfs.fat mkfs.ext4 \
    mkfs.xfs mkfs.btrfs mkswap zpool zfs dpkg-deb perl find realpath cmp od tac swapoff ip; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw zfs /proc/filesystems || modprobe zfs || die "this system's zfs module doesn't load"
RESCUE_ZFS=$(zfs_xy "$(zfs version 2>/dev/null | head -n 1)")
[[ -n $RESCUE_ZFS ]] || die "can't tell this system's OpenZFS version (zfs version)"
! zpool list -H -o name 2>/dev/null | grep -qx "$POOL" || die "this system has a pool named $POOL imported already"
# netcfg's interface: the one the default route leaves by.
IFACE=$(ip -4 route show default | awk '{ for (i = 1; i < NF; i++) if ($i == "dev") { print $(i + 1); exit } }')
[[ -n $IFACE && $IFACE =~ ^[A-Za-z0-9._-]+$ ]] || die "no default route: the install needs the network (deb.debian.org)"
[[ -e /sys/class/net/$IFACE/device ]] || die "the default route leaves by $IFACE, which isn't a hardware interface (a bridge, a VPN?): d-i would configure the card itself"

step "checking $(basename "$ISO")"
if [[ $ISO_SHA256 == "$ISO_SHA256_PINNED" ]]; then
    [[ $(stat -c %s "$ISO") == "$ISO_SIZE_PINNED" ]] || die "$ISO isn't $ISO_SIZE_PINNED bytes ($ISO_NAME of 2026-12-14)"
else
    echo "note: DEBIAN14_ISO_SHA256 set: expecting $ISO_SHA256, not the pinned $ISO_NAME of 2026-12-14"
fi
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256"

# The disk, by serial and nothing else: not USB, nor the one holding the ISO
# or the keys (the backup drive), nor the stick's.  Each check fails closed.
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
[[ $(lsblk -dno TRAN "$DISK" | tr -d ' ') != usb ]] || die "$DISK (serial $SERIAL) is a USB disk"
for p in "$ISO" "$KEYS"; do
    src=$(findmnt -nro SOURCE --target "$p") || die "findmnt can't tell what holds $p"
    on_disk "$src" "$p"
done
if src=$(findmnt -nro SOURCE /cdrom 2>/dev/null) && [[ -n $src ]]; then on_disk "$src" "the stick"; fi
mps=$(lsblk -nro MOUNTPOINTS "$DISK") || die "lsblk can't list what is mounted from $DISK"
if grep -q . <<<"$mps"; then die "something on $DISK is mounted"; fi
part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }
ESP=$(part 1) BOOTP=$(part 2) ROOTP=$(part 3) HOMEP=$(part 4) TANKP=$(part 5) SWAPP=$(part 6)
RMAP=$(crypt_name "$ROOTP") HMAP=$(crypt_name "$HOMEP") TMAP=$(crypt_name "$TANKP")
for m in "$RMAP" "$HMAP" "$TMAP"; do [[ ! -e /dev/mapper/$m ]] || die "/dev/mapper/$m is open already"; done

# --- The work area, the ISO, d-i's debootstrap ------------------------------------------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.  The target is mounted at $W/target.
T=$W/target
OPENED="" POOL_IN=no
in_chroot_procs() {
    local p r
    for p in /proc/[0-9]*; do
        r=$(readlink "$p/root" 2>/dev/null) || continue
        [[ $r == "$T" || $r == "$T"/* ]] && echo "${p#/proc/}"
    done
    return 0
}
teardown() {
    local pids
    findmnt -rn "$W" >/dev/null || return 0
    pids=$(in_chroot_procs)
    if [[ -n $pids ]]; then
        echo "stopping $(wc -w <<<"$pids") processes left in the chroot"
        # shellcheck disable=SC2086
        kill $pids 2>/dev/null || true
        sleep 2
        pids=$(in_chroot_procs)
        # shellcheck disable=SC2086
        [[ -z $pids ]] || kill -9 $pids 2>/dev/null || true
    fi
    if [[ $POOL_IN == yes ]]; then zpool export "$POOL" || zpool export -f "$POOL" || true; POOL_IN=no; fi
    umount -R "$W" 2>/dev/null || umount -R -l "$W" || true
}
cleanup() {
    set +e
    teardown
    local m
    for m in $OPENED; do [[ ! -e /dev/mapper/$m ]] || cryptsetup close "$m"; done
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "debian14-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=1G,mode=0700 bko-debian14 "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,di,target}
mount -o loop,ro "$ISO" "$W/iso"
[[ -f $W/iso/.disk/info ]] || die "$ISO has no .disk/info"
DISK_INFO=$(cat "$W/iso/.disk/info")
[[ $DISK_INFO =~ [Ff]orky.*amd64.*NETINST ]] || die "$ISO's .disk/info (\"$DISK_INFO\") isn't a forky amd64 netinst"
REL=$W/iso/dists/$SUITE/Release
[[ -f $REL ]] || die "$ISO has no dists/$SUITE/Release"
grep -qx "Codename: $SUITE" "$REL" || die "$ISO's dists/$SUITE/Release isn't Codename: $SUITE"
echo "image: $DISK_INFO ($(sed -n 's/^Suite: //p' "$REL"), $(sed -n 's/^Date: //p' "$REL"))"
# base-installer's debootstrap: the ISO's debootstrap-udeb (d-i loads it
# from the pool), else the one in the d-i initrd, else this system's.  Run
# with this system's perl and dpkg-deb (its pkgdetails and extractor).
DBS="" DBS_DIR=""
udeb=$(find "$W/iso/pool" -name 'debootstrap-udeb_*_all.udeb' 2>/dev/null | sort -V | tail -n 1)
if [[ -n $udeb ]]; then
    dpkg-deb -x "$udeb" "$W/di"
    echo "debootstrap: the ISO's ${udeb##*/}"
elif [[ -f $W/iso/install.amd/initrd.gz ]] && command -v cpio >/dev/null; then
    (cd "$W/di" && zcat "$W/iso/install.amd/initrd.gz" | cpio -idm --quiet 'usr/sbin/debootstrap' 'usr/share/debootstrap/*') || true
    [[ -f $W/di/usr/sbin/debootstrap ]] && echo "debootstrap: the ISO's d-i initrd's"
fi
if [[ -f $W/di/usr/sbin/debootstrap && -d $W/di/usr/share/debootstrap/scripts ]]; then
    DBS=$W/di/usr/sbin/debootstrap DBS_DIR=$W/di/usr/share/debootstrap
elif command -v debootstrap >/dev/null; then
    DBS=$(command -v debootstrap) DBS_DIR=/usr/share/debootstrap
    echo "debootstrap: this system's ($DBS), the ISO has none"
else
    die "neither the ISO nor this system has debootstrap"
fi
DBS_SCRIPT=$DBS_DIR/scripts/$SUITE
[[ -f $DBS_SCRIPT ]] || DBS_SCRIPT=$DBS_DIR/scripts/sid
[[ -f $DBS_SCRIPT ]] || die "debootstrap has no script for $SUITE or sid"
# debootstrap stops at once without a wget on PATH ("You must install wget
# to download packages"), though with a file: mirror it copies the files
# with cp and never runs wget (functions' just_get).  The rescue has no
# wget: debootstrap alone gets $W/bin first on its PATH, where a stand-in
# copies a file: URL to its -O and refuses any other (the base system
# comes from the ISO, never the network).
mkdir -p "$W/bin"
cat >"$W/bin/wget" <<'EOF'
#!/bin/sh
# debian14-bootstrap.sh's wget for debootstrap with a file: mirror.
out="" url=""
while [ $# -gt 0 ]; do
    case $1 in
    -O|-U|--user-agent) [ $# -ge 2 ] || break; [ "$1" != -O ] || out=$2; shift 2 ;;
    -O?*) out=${1#-O}; shift ;;
    -*) shift ;;
    *) url=$1; shift ;;
    esac
done
case $url in
    file://*/*) path=/${url#file://*/} ;;
    file:/*) path=${url#file:} ;;
    *) echo "wget (debian14-bootstrap's stand-in): refusing $url: the mirror is the ISO (file:)" >&2; exit 1 ;;
esac
[ -n "$out" ] || { echo "wget (debian14-bootstrap's stand-in): no -O for $url" >&2; exit 1; }
[ -f "$path" ] || { echo "wget (debian14-bootstrap's stand-in): no $path" >&2; exit 8; }
exec cp "$path" "$out"
EOF
chmod 755 "$W/bin/wget"

# --- partman: erase, the table, LUKS2, the file systems ----------------------------------
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
for n in $(lsblk -lnpo NAME "$DISK"); do swapoff "$n" 2>/dev/null || true; done
# What sits on $DISK's partitions, children first (each once).  Wiping one
# that also sits on another disk would write there too, so any such stops
# the run; the rest is taken down, and only then is anything wiped.  A ZFS
# pool on the disk (an earlier run's tank) is exported first.
for pl in $(zpool list -H -P -v -o name 2>/dev/null | awk '$1 ~ /^\// { print $1 }'); do
    case $(lsblk -snlpo NAME,TYPE "$pl" 2>/dev/null | awk '$2 == "disk" { print $1 }') in
        *"$DISK"*) die "a pool imported on this system has $pl, on $DISK: export it first" ;;
    esac
done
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
    crypt) swapoff "$n" 2>/dev/null || true; cryptsetup close "$n" ;;
    lvm) command -v dmsetup >/dev/null || die "this system has no dmsetup for $n"; dmsetup remove "$n" ;;
    raid*) command -v mdadm >/dev/null || die "this system has no mdadm for $n"; mdadm --stop "$n" ;;
    esac
done <<<"$holders"
lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 != "disk" && $2 != "part" { f = 1 } END { exit f }' ||
    die "something still sits on $DISK's partitions"
lsblk -lnpo NAME "$DISK" | sort -r | xargs wipefs -aq
# Zero the first 4 MiB and the last 1 MiB (old GPT backup header, signatures).
sectors=$(blockdev --getsz "$DISK")
dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none
blockdev --rereadpt "$DISK" 2>/dev/null || true
udevadm settle

lss=$(blockdev --getss "$DISK")
total=$(( $(blockdev --getsize64 "$DISK") / lss ))
step "partitioning: ESP, /boot, /, /home, tank, swap ($total sectors of $lss bytes)"
layout_sfdisk "$lss" "$total" >"$W/layout.sfdisk"
sed 's/^/    /' "$W/layout.sfdisk"
sfdisk --quiet --wipe always "$DISK" <"$W/layout.sfdisk"
udevadm settle
allp=("$ESP" "$BOOTP" "$ROOTP" "$HOMEP" "$TANKP" "$SWAPP")
have_all() { local p; for p in "${allp[@]}"; do [[ -b $p ]] || return 1; done; }
for _ in $(seq 20); do have_all && break; sleep 1; udevadm settle; done
have_all || die "not all of ${allp[*]} are there after partitioning"
for p in "${allp[@]}"; do dd if=/dev/zero of="$p" bs=1M count=4 conv=fsync status=none; done

step "LUKS2 (cryptsetup's defaults) on p3-p5, opened as partman-crypto names them"
# luks_volume PART NAME: luksFormat (the passphrase on stdin) and open as
# NAME; prints the LUKS UUID.
luks_volume() {
    local u
    cryptsetup luksFormat --type luks2 --batch-mode --key-file=- "$1" <"$KEY"
    u=$(cryptsetup luksUUID "$1")
    [[ $u =~ ^[0-9a-f-]{36}$ ]] || die "$1's LUKS UUID is \"$u\""
    cryptsetup open --key-file=- "$1" "$2" <"$KEY"
    echo "$u"
}
R_LUKS=$(luks_volume "$ROOTP" "$RMAP"); OPENED+=" $RMAP"
H_LUKS=$(luks_volume "$HOMEP" "$HMAP"); OPENED+=" $HMAP"
T_LUKS=$(luks_volume "$TANKP" "$TMAP"); OPENED+=" $TMAP"
cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID):|cipher:|PBKDF:' | sort -u || true
udevadm settle
step "file systems (partman's commands)"
mkfs.fat -F 32 "$ESP" >/dev/null
mkfs.ext4 -q -F "$BOOTP"
mkfs.xfs -q -f "/dev/mapper/$RMAP"
mkfs.btrfs -q -f "/dev/mapper/$HMAP" >/dev/null
mkswap "$SWAPP" >/dev/null
udevadm settle
uuid_of() { local u; u=$(blkid -s UUID -o value "$1"); [[ -n $u ]] || die "no UUID for $1"; echo "$u"; }
ESP_UUID=$(uuid_of "$ESP") BOOT_UUID=$(uuid_of "$BOOTP") ROOT_UUID=$(uuid_of "/dev/mapper/$RMAP")
HOME_UUID=$(uuid_of "/dev/mapper/$HMAP") SWAP_UUID=$(uuid_of "$SWAPP")

step "mounting the target at $T"
mount -t xfs "/dev/mapper/$RMAP" "$T"
mkdir -p "$T/boot"; mount -t ext4 "$BOOTP" "$T/boot"
mkdir -p "$T/boot/efi"; mount -t vfat -o umask=0077 "$ESP" "$T/boot/efi"
mkdir -p "$T/home"; mount -t btrfs "/dev/mapper/$HMAP" "$T/home"

# --- base-installer: debootstrap from the ISO ----------------------------------------------
# The ISO's Release is the CD's own (a subset of the archive, not signed by
# the archive's key), as d-i reads it from /cdrom; its trust is the ISO's
# sha256 above.  The network mirror below is checked by apt against the
# debian-archive-keyring this installs.
step "debootstrap $SUITE from the ISO ($(basename "$DBS_SCRIPT") script)"
t0=$(date +%s)
PATH=$W/bin:$PATH DEBOOTSTRAP_DIR=$DBS_DIR sh "$DBS" --no-check-gpg --components=main --arch=amd64 \
    "$SUITE" "$T" "file://$W/iso" "$DBS_SCRIPT" >"$W/debootstrap.log" 2>&1 || {
    tail -n 30 "$W/debootstrap.log" >&2
    [[ ! -f $T/debootstrap/debootstrap.log ]] || tail -n 30 "$T/debootstrap/debootstrap.log" >&2
    die "debootstrap failed"
}
echo "debootstrap took $(( $(date +%s) - t0 )) s"
[[ -x $T/usr/bin/apt-get && -s $T/usr/share/keyrings/debian-archive-keyring.gpg ]] ||
    die "the target has no apt or debian-archive-keyring after debootstrap"

# --- The chroot -----------------------------------------------------------------------
mount --bind /dev "$T/dev"
mount --bind /dev/pts "$T/dev/pts"
mount -t proc proc "$T/proc"
mount -t sysfs sys "$T/sys"
mount -t efivarfs efivarfs "$T/sys/firmware/efi/efivars"
mount -t tmpfs -o mode=0755 tmpfs "$T/run"
if [[ -d /run/udev ]]; then mkdir -p "$T/run/udev"; mount --bind /run/udev "$T/run/udev"; fi
in_root() { chroot "$T" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root LANG=C.UTF-8 DEBIAN_FRONTEND=noninteractive "$@"; }
printf '#!/bin/sh\nexit 101\n' >"$T/usr/sbin/policy-rc.d"
chmod 755 "$T/usr/sbin/policy-rc.d"
for f in etc/resolv.conf etc/fstab etc/crypttab etc/hostname etc/hosts etc/network/interfaces etc/apt/sources.list; do
    [[ ! -L $T/$f ]] || die "the target's /$f is a link"
done
rm -f "$T/etc/resolv.conf"
if [[ -s /run/systemd/resolve/resolv.conf ]]; then cp /run/systemd/resolve/resolv.conf "$T/etc/resolv.conf"
else cp -L /etc/resolv.conf "$T/etc/resolv.conf"
fi
chmod 644 "$T/etc/resolv.conf"

step "fstab, crypttab, the key files, hostname, network, locale, keyboard"
fstab_text "$ROOT_UUID" "$BOOT_UUID" "$ESP_UUID" "$HOME_UUID" "$SWAP_UUID" "$RMAP" "$HMAP" "$BOOTP" "$ESP" "$SWAPP" >"$T/etc/fstab"
crypttab_text "$RMAP" "$R_LUKS" "$HMAP" "$H_LUKS" "$TMAP" "$T_LUKS" >"$T/etc/crypttab"
sed 's/^/    /' "$T/etc/fstab" | grep -v '^    #'
sed 's/^/    /' "$T/etc/crypttab"
install -d -m 700 "$T$KEYDIR"
for pm in "$HOMEP:$HMAP" "$TANKP:$TMAP"; do
    p=${pm%%:*} m=${pm#*:}
    (umask 077; head -c "$KEYFILE_BYTES" /dev/urandom >"$T$KEYDIR/$m.key")
    chmod 400 "$T$KEYDIR/$m.key"
    cryptsetup luksAddKey --batch-mode --key-file=- "$p" "$T$KEYDIR/$m.key" <"$KEY"
    cryptsetup open --test-passphrase --key-file="$T$KEYDIR/$m.key" "$p" || die "$KEYDIR/$m.key doesn't open $p"
done
mkdir -p "$T/etc/initramfs-tools/conf.d"
printf 'RESUME=UUID=%s\n' "$SWAP_UUID" >"$T/etc/initramfs-tools/conf.d/resume"
echo "$HOST" >"$T/etc/hostname"
hosts_text "$HOST" >"$T/etc/hosts"
mkdir -p "$T/etc/network"
interfaces_text "$IFACE" >"$T/etc/network/interfaces"
echo "network: DHCP on $IFACE (the rescue's default route)"
ln -sfn "/usr/share/zoneinfo/$TZONE" "$T/etc/localtime"
printf '# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\nXKBMODEL="pc105"\nXKBLAYOUT="us"\nXKBVARIANT=""\nXKBOPTIONS=""\n\nBACKSPACE="guess"\n' \
    >"$T/etc/default/keyboard"
printf '%s\n' "locales locales/locales_to_be_generated multiselect $LOCALE UTF-8" \
    "locales locales/default_environment_locale select $LOCALE" \
    "keyboard-configuration keyboard-configuration/xkb-keymap select us" \
    "tzdata tzdata/Areas select ${TZONE%%/*}" "tzdata tzdata/Zones/${TZONE%%/*} select ${TZONE#*/}" |
    in_root debconf-set-selections

# --- apt-setup, then the kernel, the boot loader, OpenZFS, pkgsel --------------------------
step "apt-setup: $MIRROR $SUITE ($COMPONENTS), security, updates"
rm -f "$T/etc/apt/sources.list.d/debian.sources"
for lvl in 2 1 0; do
    sources_text $lvl >"$T/etc/apt/sources.list"
    in_root apt-get -q update >"$W/apt-update.log" 2>&1 && break
    # A suite testing lacks on the day (updates, security): apt-setup
    # would leave it out too (it checks the mirror).
    (( lvl > 0 )) || { tail -n 20 "$W/apt-update.log" >&2; die "apt-get update failed"; }
    echo "note: apt-get update failed with sources level $lvl; trying with fewer suites"
    tail -n 5 "$W/apt-update.log" | sed 's/^/    /'
done
grep -v '^#' "$T/etc/apt/sources.list" | grep '^deb ' | sed 's/^/    /'
# apt_install LOG PACKAGE...: apt-get install, its output in $W/LOG.
apt_install() {
    local log=$1; shift
    in_root apt-get -y -q -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold install "$@" \
        </dev/null >"$W/$log" 2>&1 || { tail -n 40 "$W/$log" >&2; die "apt-get install failed ($log): $*"; }
}
# avail PACKAGE...: the first one apt knows.
avail() { local p; for p in "$@"; do in_root apt-cache show "$p" >/dev/null 2>&1 && { echo "$p"; return; }; done; }
dhcp=$(avail dhcpcd-base isc-dhcp-client)
[[ -n $dhcp ]] || die "neither dhcpcd-base nor isc-dhcp-client is in $SUITE"
ucode=()
case $(awk -F': ' '/^vendor_id/ { print $2; exit }' /proc/cpuinfo) in
    GenuineIntel) ucode=(intel-microcode) ;;
    AuthenticAMD) ucode=(amd64-microcode) ;;
esac
step "the kernel, cryptsetup-initramfs, GRUB with shim (${ucode[*]:-no microcode})"
# systemd-cryptsetup: since trixie its own package (systemd neither depends
# on nor recommends it, nor does cryptsetup).  Without its generator nothing
# reads /etc/crypttab after the initramfs: /home's and tank's volumes stay
# shut, /home's mount times out and the boot ends in emergency mode.
apt_install apt-kernel.log linux-image-amd64 linux-headers-amd64 initramfs-tools zstd cryptsetup cryptsetup-initramfs \
    systemd-cryptsetup \
    xfsprogs btrfs-progs dosfstools efibootmgr grub-efi-amd64 grub-efi-amd64-signed shim-signed os-prober- \
    locales tzdata keyboard-configuration console-setup ifupdown "$dhcp" sudo ${ucode[@]+"${ucode[@]}"}
[[ -x $T/usr/lib/systemd/system-generators/systemd-cryptsetup-generator ]] ||
    die "the target has no systemd-cryptsetup-generator: /etc/crypttab's key-file volumes wouldn't open at boot"
[[ -e $T/usr/share/zoneinfo/$TZONE ]] || die "the target has no zoneinfo for $TZONE"
kvers=("$T"/usr/lib/modules/*/)
[[ ${#kvers[@]} -eq 1 && -d ${kvers[0]} ]] || die "the target has ${#kvers[@]} kernels in /usr/lib/modules, not one"
kver=$(basename "${kvers[0]}")
[[ -s $T/boot/vmlinuz-$kver ]] || die "no /boot/vmlinuz-$kver"
step "OpenZFS: zfs-dkms (its module for $kver), zfsutils-linux"
apt_install apt-zfs.log zfs-dkms zfsutils-linux
compgen -G "$T/usr/lib/modules/$kver/updates/dkms/zfs.ko*" >/dev/null ||
    { cat "$T"/var/lib/dkms/zfs/*/build/make.log 2>/dev/null | tail -n 30 >&2; die "zfs-dkms built no module for $kver"; }
# shellcheck disable=SC2016  # dpkg-query's format, not the shell's
TARGET_ZFS_V=$(in_root dpkg-query -W -f '${Version}' zfsutils-linux)
TARGET_ZFS=$(zfs_xy "$TARGET_ZFS_V")
[[ -n $TARGET_ZFS ]] || die "can't tell the target's OpenZFS version ($TARGET_ZFS_V)"
echo "OpenZFS: the target's $TARGET_ZFS_V, this system's $RESCUE_ZFS"
[[ -e $T/etc/hostid ]] || in_root zgenhostid
step "pkgsel: the SSH server task, the standard task, avahi"
# tasksel's "standard": every Priority: standard package of the suite.
std=$(cat "$T"/var/lib/apt/lists/*_dists_"${SUITE}"_main_binary-amd64_Packages 2>/dev/null |
      awk '/^Package: / { p = $2 } /^Priority: standard$/ { print p }' | sort -u)
[[ -n $std ]] || die "no Priority: standard packages in $SUITE's lists"
apt_install apt-ssh.log task-ssh-server openssh-server avahi-daemon libnss-mdns os-prober-
# A standard package testing can't install on the day fails tasksel's step,
# which d-i lets the person skip: noted, and the install goes on.
# shellcheck disable=SC2086  # one package name per word
if in_root apt-get -y -q -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold install os-prober- $std \
    </dev/null >"$W/apt-standard.log" 2>&1; then
    echo "standard task: $(wc -w <<<"$std") packages"
else
    echo "note: the standard task failed to install (tasksel's error, which d-i lets one skip):"
    tail -n 8 "$W/apt-standard.log" | sed 's/^/    /'
    in_root dpkg --configure -a >/dev/null 2>&1 || true
fi

# --- The pool ------------------------------------------------------------------------------
compat=$(zfs_compat "$RESCUE_ZFS" "$TARGET_ZFS")
copts=()
if [[ -n $compat ]]; then
    [[ -f /usr/share/zfs/compatibility.d/$compat || -f /etc/zfs/compatibility.d/$compat ]] ||
        die "this system's OpenZFS $RESCUE_ZFS has no compatibility file $compat for the target's $TARGET_ZFS"
    copts=(-o "compatibility=$compat")
fi
features=${compat:-"every feature of OpenZFS $RESCUE_ZFS"}
step "zpool create $POOL on /dev/mapper/$TMAP ($features), mounted at /$POOL"
zpool create ${copts[@]+"${copts[@]}"} -R "$T" "$POOL" "/dev/mapper/$TMAP"
POOL_IN=yes
zpool set cachefile="$W/zpool.cache" "$POOL"
for _ in $(seq 30); do [[ -s $W/zpool.cache ]] && break; sleep 1; done
[[ -s $W/zpool.cache ]] || die "zpool wrote no cache file"
# The target's cache file, which zfs-import-cache.service imports from
# (after cryptsetup.target); taken before the export, which drops the pool
# from the file it names.
mkdir -p "$T/etc/zfs"
cp "$W/zpool.cache" "$T/etc/zfs/zpool.cache"
chmod 644 "$T/etc/zfs/zpool.cache"
[[ $(findmnt -no FSTYPE "$T/$POOL") == zfs ]] || die "$POOL isn't mounted at $T/$POOL"

# --- user-setup, ssh ------------------------------------------------------------------------
step "users: $USERNAME (sudo), root locked; host name $HOST"
grp=()
for g in $USER_GROUPS; do in_root getent group "$g" >/dev/null && grp+=("$g"); done
in_root useradd -m -s /bin/bash -c "$USERNAME" "$USERNAME"
in_root usermod -aG "$(IFS=,; echo "${grp[*]}")" "$USERNAME"
umask 077
pw=$(head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20)
printf '%s\n' "$pw" >"$T/root/tester-password"
umask 022
chmod 600 "$T/root/tester-password"
printf '%s:%s\n' "$USERNAME" "$pw" | in_root chpasswd
unset pw
in_root passwd -l root >/dev/null

step "SSH for BackShot1: root by key only, the fixed host key"
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -d -m 755 "$T/etc/ssh/sshd_config.d"
printf '# BackShot1: root by key only (debian14-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
    >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_root ssh-keygen -A >/dev/null
in_root systemctl enable ssh.service avahi-daemon.service >/dev/null 2>&1 || true

# --- finish: the initramfs, grub-installer -----------------------------------------------
step "update-initramfs -u -k all (cryptroot opens $RMAP, typed)"
in_root update-initramfs -u -k all >"$W/initramfs.log" 2>&1 || { tail -n 30 "$W/initramfs.log" >&2; die "update-initramfs failed"; }
grep -i 'cryptsetup.*warning' "$W/initramfs.log" | sed 's/^/    /' || true
[[ -s $T/boot/initrd.img-$kver ]] || die "no /boot/initrd.img-$kver"
initrd_list=$(in_root lsinitramfs "/boot/initrd.img-$kver")
grep -qE '^(\./)?cryptroot/crypttab$' <<<"$initrd_list" || die "the initramfs has no cryptroot/crypttab"
! grep -qE '(^|/)cryptsetup-keys\.d(/|$)|_crypt\.key$' <<<"$initrd_list" || die "the initramfs holds a volume's key file (/boot is plain)"
mkdir -p "$T/tmp/bko-initrd"
in_root unmkinitramfs "/boot/initrd.img-$kver" /tmp/bko-initrd
ict=$(find "$T/tmp/bko-initrd" -path '*/cryptroot/crypttab' -exec cat {} +)
rm -rf "$T/tmp/bko-initrd"
grep -qE "^${RMAP}[[:space:]]+UUID=${R_LUKS}[[:space:]]+none[[:space:]]" <<<"$ict" ||
    die "the initramfs's cryptroot/crypttab doesn't open $RMAP with a typed passphrase"
! grep -qE "^($HMAP|$TMAP)[[:space:]]" <<<"$ict" || die "the initramfs's cryptroot/crypttab opens /home's or tank's volume"
echo "initramfs: cryptroot opens $RMAP (typed), and nothing else"

step "grub-install --bootloader-id=$EFI_ID (shim), update-grub"
in_root grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=$EFI_ID
in_root update-grub 2>/dev/null
e=$T/boot/efi/EFI/$EFI_ID
for f in shimx64.efi grubx64.efi mmx64.efi grub.cfg; do [[ -s $e/$f ]] || die "grub-install put no EFI/$EFI_ID/$f on the ESP"; done
grep -q "$BOOT_UUID" "$e/grub.cfg" || die "EFI/$EFI_ID/grub.cfg (the stub) doesn't name /boot's UUID"
partuuid=$(blkid -s PARTUUID -o value "$ESP")
in_root efibootmgr -v | grep -iF "\\EFI\\$EFI_ID\\shimx64.efi" | grep -qi "$partuuid" ||
    die "grub-install made no NVRAM entry for EFI/$EFI_ID/shimx64.efi on $ESP ($partuuid)"
grep -E '^[[:space:]]*linux[[:space:]]' "$T/boot/grub/grub.cfg" | grep -qF "vmlinuz-$kver root=UUID=$ROOT_UUID " ||
    die "/boot/grub/grub.cfg doesn't boot vmlinuz-$kver with root=UUID=$ROOT_UUID"
! grep -q 'cryptomount' "$T/boot/grub/grub.cfg" || die "/boot/grub/grub.cfg runs cryptomount (/boot is plain)"

step "tidying the build's own files"
rm -f "$T/usr/sbin/policy-rc.d"
in_root apt-get clean
# shellcheck disable=SC2015  # die exits: no fall-through
cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" &&
    cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
for m in "$HMAP" "$TMAP"; do
    [[ $(stat -c %a.%s "$T$KEYDIR/$m.key") == 400.$KEYFILE_BYTES ]] || die "$KEYDIR/$m.key isn't mode 400, $KEYFILE_BYTES bytes"
done
[[ -s $T/etc/machine-id ]] || die "the target has no /etc/machine-id"
# The passphrase in no file of the new system (read by grep from the key
# file: never a command line).
leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" "$T/var/log" "$T/home" 2>/dev/null || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"

step "facts"
lsblk -o NAME,SIZE,FSTYPE,UUID,PARTTYPE "$DISK"
for p in "$ROOTP" "$HOMEP" "$TANKP"; do
    echo "$p: $(cryptsetup luksDump "$p" | grep -E '^Version:|^[[:space:]]+[0-9]+: luks2$' | tr -s ' \t' ' ' | paste -sd ' ' -)"
done
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS -R "$T" | grep -vE " (proc|sysfs|tmpfs|efivarfs|devtmpfs|devpts) " | sed "s|^$T|/|; s|^//|/|"
zpool status -P "$POOL" | grep -E "^ +(pool|state):|/dev/" || true
zpool get -H -o property,value compatibility,cachefile "$POOL"
grep -E '^GRUB_(DISTRIBUTOR|CMDLINE_LINUX_DEFAULT|CMDLINE_LINUX)=' "$T/etc/default/grub"
find "$T/boot/efi" -type f | sed "s|^$T||" | sort
in_root efibootmgr -v | grep -Ev '^ +(dp|data):' || true
echo "os-release: $(grep -E '^(ID|VERSION_ID|VERSION_CODENAME|PRETTY_NAME)=' "$T/usr/lib/os-release" | paste -sd ' ' -)"
grep -q '^VERSION_ID=' "$T/usr/lib/os-release" || echo "os-release: no VERSION_ID (testing)"
# shellcheck disable=SC2016  # dpkg-query's format, not the shell's
echo "kernel: $kver; $(in_root dpkg-query -W -f '${Package} ${Version}\n' zfs-dkms cryptsetup systemd-cryptsetup grub-efi-amd64 shim-signed | paste -sd ',' -)"
for u in ssh avahi-daemon zfs-import-cache zfs-import-scan zfs-mount zfs.target networking; do
    echo "$u: $(in_root systemctl is-enabled "$u" 2>&1 || true)"
done
in_root id "$USERNAME"
ssh-keygen -lf "$T/etc/ssh/ssh_host_ed25519_key.pub" 2>/dev/null || cat "$T/etc/ssh/ssh_host_ed25519_key.pub"
df -h "$T" "$T/boot" "$T/boot/efi" "$T/home" "$T/$POOL"

step "unmounting"
sync
trap - EXIT
teardown
for m in $TMAP $HMAP $RMAP; do cryptsetup close "$m"; done
OPENED=""
rmdir "$W"
sync
echo BKO-DEBIAN14-INSTALL-OK
