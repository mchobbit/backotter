#!/bin/bash
# REHEARSED in QEMU only (soplos-bootstrap-qemu.sh), on 2027-01-01, with
# soplos-linux-tyron-2027.01.iso (sha256 653e55bd7186...), and only these:
#   grub uefi PLAIN, grub uefi LUKS, grub bios PLAIN, systemd-boot uefi LUKS,
#   limine uefi LUKS, limine bios PLAIN
# Never run on a real machine.  Written from the source of Soplos Linux
# Installer 3.0.1-6 (github.com/SoplosLinux/soplos-linux-installer, commit
# 95c06396), which is the version in that image.
#
# Install Soplos Linux on a real machine from another running Linux (the
# BackOtter rescue stick), as its own installer does "Erase disk" with its
# defaults, for BackShot1 (docs/design/soplos-support.md, section 7).  As
# root, on the rescue, with a wired network (the installer needs the internet):
#
#   SOPLOS_ISO_NAME=NAME SOPLOS_ISO_BYTES=N SOPLOS_ISO_SHA256=SUM \
#   soplos-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME LOADER PLAIN|LUKS
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL): not
#             a USB disk, not the one holding ISO, KEYS_DIR or the running
#             system, and with nothing on it mounted or open
#   ISO       the image.  Its name, size and SHA-256 have no default: take them
#             from the project's site when the user has approved the download
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and, for
#             LUKS, disk-passphrase (printf '%s', no final newline)
#   LOADER    grub, systemd-boot or limine.  The firmware is the one that
#             started this system; under BIOS there is no systemd-boot
#   LUKS      LUKS2 under /; /boot stays outside, and the swap gets a new random
#             key at each start
#
# How it installs.  The installer's window only collects the choices.  The work
# is done by the same program as root, "soplos-linux-installer --helper", which
# reads one plan (JSON) on stdin.  This script runs that helper, unchanged, in
# the image's live system (its squashfs under a tmpfs overlay, chrooted into),
# with the plan that the window would send (src/lib/partitioning.ts,
# eraseLayout).  First with --dry-run, whose list of commands is compared with
# what is expected; only then does the helper erase the disk.
#
# The helper runs in a mount namespace of its own, but not in a PID namespace:
# systemd takes that for a container, and bootctl and kernel-install then take
# the ext4 /boot for the boot loader's partition and make no boot entry, so
# the disk wouldn't start (seen 2027-01-01).  In a plain chroot "udevadm
# settle" doesn't wait; the live root's udevadm is told not to mind (below).
#
# Then, for BackShot1 only: openssh-server (if the image has none), root by key
# only, the fixed host key, and the kernel's console on the serial port too.
# Nothing else is changed.  The user "tester" and root have one random
# password, in /root/tester-password (mode 600).  Neither it nor the passphrase
# is printed, or put on a command line.  Prints BKO-SOPLOS-INSTALL-OK.
#
# What differs from a person's install: the kernel that runs it is the
# rescue's; mode "minimal", so the image's own kernel stays (one for every
# x86-64 processor) and no driver or update is installed.  limine-update adds
# what it finds on every ESP of the machine, so Limine's menu may list the
# stick (in the rehearsals it didn't).
#
# To check with each new image, before anything here is trusted:
#   - the installer's version, and that its plan and its messages are still the
#     ones read here (INSTALLER_VERSION stops the run if not)
#   - the squashfs is live/filesystem.squashfs, with VERSION_CODENAME in its
#     os-release, and has the tools listed below
#   - the helper runs without a session bus or display, and its programs find
#     the network through this system's resolv.conf
#   - no firewall in the image keeps SSH out; sshd reads sshd_config.d
#   - systemd-boot's entries and limine.conf hold root=UUID=... on the lines
#     that console_words changes, and keep the change at a kernel update;
#     Limine takes a limine.conf changed after limine-install (no checksum)
#   - the table in the design document's section 8

set -euo pipefail
umask 022
USAGE="usage: SOPLOS_ISO_NAME=NAME SOPLOS_ISO_BYTES=N SOPLOS_ISO_SHA256=SUM soplos-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME grub|systemd-boot|limine PLAIN|LUKS"
INSTALLER=/usr/bin/soplos-linux-installer
INSTALLER_VERSION=3.0.1-6
GUID_ESP=c12a7328-f81f-11d2-ba4b-00a0c93ec93b
GUID_BIOS_GRUB=21686148-6449-6e6f-744e-656564454649
GUID_LINUX=0fc63daf-8483-4772-8e79-3d69d8477de4
GUID_SWAP=0657fd6d-a4ab-43c4-84e5-0933c84b4f4f
GUID_BASIC_DATA=ebd0a0a2-b9e5-4433-87c0-68b6b72699c7
MIB=1048576 GIB=1073741824
# What a person picks in the installer's pages.
LOCALE=en_US.UTF-8 TZONE=Europe/Paris KEYMAP=us USERNAME=tester
KARGS="console=tty0 console=ttyS0,115200n8"
W=/run/bko-soplos
MOUNTINFO=/proc/self/mountinfo

die() { echo "soplos-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# --- The plan, as functions (the unit tests run them) ------------------------------------

# check_passphrase FILE: its shape, never its bytes: 8 to 512 of them,
# printable ASCII (a person types it at each start), no newline.
check_passphrase() {
    local n
    n=$(wc -c <"$1" | tr -d ' ')
    (( n >= 8 && n <= 512 )) || die "$1 is $n bytes: 8 to 512, please"
    [[ $(LC_ALL=C tr -d ' -~' <"$1" | wc -c | tr -d ' ') == 0 ]] ||
        die "$1 has a newline, or another character that isn't printable ASCII: it must be printf '%s' PASSPHRASE"
}

# layout_parts FIRMWARE LOADER PLAIN|LUKS DISK_BYTES: eraseLayout's partitions,
# one a line: START SIZE FS MOUNT TYPE ENCRYPT, in bytes, "-" for nothing.
# From 1 MiB to a whole MiB before the last one; / takes what is left.
layout_parts() {
    local esp=2 luks=false pieces size fs mnt type enc rest at=$MIB
    [[ $2 != grub ]] || esp=1
    [[ $3 != LUKS ]] || luks=true
    if [[ $1 == uefi ]]; then
        pieces="$((esp * GIB)) vfat /boot/efi $GUID_ESP false"
    else
        pieces="$MIB - - $GUID_BIOS_GRUB false"
        [[ $2 != limine ]] || pieces+=$'\n'"$((2 * GIB)) vfat /boot/limine $GUID_BASIC_DATA false"
    fi
    pieces+=$'\n'"$((2 * GIB)) ext4 /boot $GUID_LINUX false"
    pieces+=$'\n'"rest btrfs / $GUID_LINUX $luks"
    pieces+=$'\n'"$((8 * GIB)) swap - $GUID_SWAP false"
    rest=$((($4 - MIB) / MIB * MIB - MIB))
    while read -r size _; do [[ $size == rest ]] || rest=$((rest - size)); done <<<"$pieces"
    while read -r size fs mnt type enc; do
        [[ $size != rest ]] || size=$rest
        echo "$at $size $fs $mnt $type $enc"
        at=$((at + size))
    done <<<"$pieces"
}

# min_root CODENAME: the smallest / that the installer takes, in bytes: the
# edition's disk size (its resources/editions/*.json) less 3 GiB (Disk.svelte).
min_root() { local gb=18; [[ $1 != tyson ]] || gb=28; echo $((gb * 1000000000 - 3 * GIB)); }

# json_file FILE: its text as the inside of a JSON string (printable ASCII).
json_file() { sed 's/[\\"]/\\&/g' "$1"; }

# plan_json FIRMWARE LOADER PLAIN|LUKS DISK HOST PASSWORD_FILE PASSPHRASE_FILE:
# the plan (src/lib/wizard.ts, InstallPlan), from layout_parts' lines on stdin.
# LUKS is said twice: disk.encrypt, and encrypt on /.
plan_json() {
    local parts="" start size fs mnt type enc encrypt=false pass="" pw
    while read -r start size fs mnt type enc; do
        parts+=${parts:+,}"{\"path\":\"\",\"start\":$start,\"size\":$size,\"action\":\"create\",\"fs\":\"${fs#-}\",\"mount\":\"${mnt#-}\",\"parttype\":\"$type\",\"encrypt\":$enc,\"label\":\"\"}"
    done
    if [[ $3 == LUKS ]]; then encrypt=true pass=$(json_file "$7"); fi
    pw=$(json_file "$6")
    printf '{"locale":"%s","formats":"%s","timezone":"%s","keyboard":{"layout":"%s","variant":""},"firmware":"%s","bootloader":"%s",' \
        "$LOCALE" "$LOCALE" "$TZONE" "$KEYMAP" "$1" "$2"
    printf '"kernel":{"flavor":"","mode":"minimal"},"disk":{"device":"%s","mode":"erase","filesystem":"btrfs","encrypt":%s,"passphrase":"%s","swap":"swap","shrink":null,' \
        "$4" "$encrypt" "$pass"
    printf '"layout":{"newTable":true,"table":"gpt","parts":[%s]}},' "$parts"
    printf '"user":{"fullName":"%s","login":"%s","hostname":"%s","password":"%s","sameRootPassword":true,"rootPassword":""}}\n' \
        "$USERNAME" "$USERNAME" "$5" "$pw"
}

# part DISK N: partition N's device.
part() { case $1 in *[0-9]) echo "$1p$2" ;; *) echo "$1$2" ;; esac; }
# part_of MOUNT: the number of MOUNT's partition in $LAYOUT; nothing if none.
part_of() { awk -v m="$1" '$4 == m { print NR }' <<<"$LAYOUT"; }

# expected_lines SECTOR_BYTES: the commands that decide where the helper writes
# and which loader it installs, as its JSON log lines.
expected_lines() {
    local rootp table start size type _
    rootp=$(part "$DISK" "$(part_of /)")
    table="\$ sfdisk --wipe always --wipe-partitions always $DISK\\n    label: gpt"
    while read -r start size _ _ type _; do
        table+="\\n    start=$((start / $1)), size=$((size / $1)), type=$(tr a-f A-F <<<"$type")"
    done <<<"$LAYOUT"
    {
        echo "\$ wipefs -a -f $DISK"
        printf '%s\n' "$table"
        if [[ $MODE == LUKS ]]; then
            echo "\$ cryptsetup luksFormat --type luks2 --batch-mode --key-file=- $rootp  <<< (passphrase)"
            echo "\$ mkfs.btrfs -f -L Soplos /dev/mapper/soplos-root"
        else
            echo "\$ mkfs.btrfs -f -L Soplos $rootp"
        fi
        case $LOADER-$FIRMWARE in
            grub-uefi) echo "\$ chroot /target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=$CODENAME --force-extra-removable --recheck" ;;
            grub-bios) echo "\$ chroot /target grub-install --target=i386-pc --recheck $DISK" ;;
            systemd-boot-uefi) echo "\$ chroot /target bootctl install --esp-path=/boot/efi" ;;
            limine-*) echo "\$ chroot /target limine-install --force" ;;
        esac
    } | sed 's/.*/{"kind":"log","line":"&"}/'
}

# finished LOG true|false: LOG's last line says success, in a dry run or not.
finished() { [[ $(tail -n 1 "$1") == '{"kind":"done","success":true,"message":"","dryRun":'"$2"'}' ]]; }

# no_secret FILE...: the password and the passphrase are in none (read from
# their files, never a command line).
no_secret() {
    ! grep -qaF -f "$W/tester-password" -- "$@" || return 1
    # As it is, and as a JSON string has it.
    [[ $MODE != LUKS ]] || ! grep -qaF -f "$KEY" -f <(json_file "$KEY") -- "$@"
}

# check_dry_run LOG SECTOR_BYTES: dies unless the dry run is the install this
# script means: that version, that disk and no other, that table, that loader.
check_dry_run() {
    local want dev luks
    no_secret "$1" || die "the installer's dry run shows a secret (not printed)"
    finished "$1" true || die "the installer's dry run failed: $(tail -n 1 "$1")"
    grep -qF "\"line\":\"Soplos Linux Installer $INSTALLER_VERSION " "$1" ||
        die "the installer isn't version $INSTALLER_VERSION, which this script was written from: $(grep -m 1 -o 'Soplos Linux Installer [^ ]*' "$1" || echo 'no version seen')"
    while read -r want; do
        grep -qxF -- "$want" "$1" || die "the installer's dry run doesn't have: $want"
    done <<<"$(expected_lines "$2")"
    luks=0; [[ $MODE != LUKS ]] || luks=1
    [[ $(grep -cF ' luksFormat ' "$1") == "$luks" ]] || die "the installer's dry run doesn't encrypt exactly $luks partitions"
    while read -r dev; do
        [[ -n $dev ]] || continue
        case $dev in /dev/mapper/soplos-root) continue ;; esac
        [[ $dev == "$DISK" || $dev =~ ^"$(part "$DISK" "")"[1-5]$ ]] || die "the installer's dry run names $dev, which isn't on $DISK"
    done <<<"$(grep '^{"kind":"log","line":"\$ ' "$1" | grep -oE '/dev/[A-Za-z0-9/_.-]+' | sort -u)"
}

# console_words UUID FILE...: $KARGS once at the end of each line that names
# the root file system UUID.
console_words() {
    local u=$1; shift
    sed -i.bko -e "/root=UUID=$u/ { /$KARGS/! s/[[:space:]]*\$/ $KARGS/; }" "$@"
    local f; for f in "$@"; do rm -f "$f.bko"; done
}

# --- The disk's checks (the unit tests run them with fake tools) ---------------------------
# As vitruvian-bootstrap.sh's.  Each fails closed: a command that errors, or an
# answer that says nothing, stops the run.

is_block() { [[ -b $1 ]]; }

# find_disk: DISK, the one disk with $SERIAL.  By serial and nothing else.
find_disk() {
    local disks
    disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$SERIAL" '$2 == "disk" && $3 == s { print $1 }') || die "lsblk can't list the disks"
    [[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] ||
        die "not exactly one disk has serial $SERIAL (found: $(paste -sd ' ' - <<<"${disks:-none}"))"
    DISK=$disks
}

# on_disk SOURCE WHAT: dies if findmnt's SOURCE (a btrfs "[/subvol]" cut off) is
# on $DISK.  A source that is no device (tmpfs, overlay) is on no disk; a block
# device is on every disk under it, a loop device on its backing file's.
on_disk() {
    local s=${1%%\[*} d t l bf
    [[ -n $s ]] || die "can't tell what $2 is mounted from"
    if ! is_block "$s"; then
        [[ $s != /dev/* ]] || die "$s, which holds $2, is no block device here"
        return 0
    fi
    d=$(lsblk -snlpo NAME,TYPE "$s" | awk '$2 == "disk" || $2 == "loop" { print $2, $1 }') || die "lsblk can't tell which disk holds $2 ($s)"
    [[ -n $d ]] || die "can't tell which disk holds $2 ($s)"
    while read -r t l; do
        if [[ $t == disk ]]; then [[ $l != "$DISK" ]] || die "$2 is on $DISK"; continue; fi
        bf=$(losetup -nO BACK-FILE "$l" | sed 's/[[:space:]]*$//') && [[ $bf == /* ]] || die "can't tell what file backs $l ($2)"
        bf=$(findmnt -nro SOURCE --target "$bf") || die "findmnt can't tell what holds $l's backing file ($2)"
        on_disk "$bf" "$2"
    done <<<"$d"
}

# refuse_disk: dies unless $DISK is still the disk with $SERIAL (names can move
# when a device resets) and may be erased: not USB, not the disk of the ISO, the
# keys, the running system or the stick, nothing on it mounted, used as swap, or
# held open (LUKS, LVM, RAID).
refuse_disk() {
    local now p src
    now=$(lsblk -dnro TYPE,SERIAL "$DISK") || die "lsblk can't read $DISK's serial again"
    [[ $now == "disk $SERIAL" ]] || die "$DISK is no longer the disk with serial $SERIAL (now: ${now:-nothing})"
    now=$(lsblk -dno TRAN "$DISK") || die "lsblk can't tell how $DISK (serial $SERIAL) is attached"
    [[ ${now//[[:space:]]/} != usb ]] || die "$DISK (serial $SERIAL) is a USB disk"
    for p in "$ISO" "$KEYS" / /cdrom; do
        # Only a stick has /cdrom: ask the kernel's list.
        [[ $p != /cdrom ]] || grep -q ' /cdrom ' "$MOUNTINFO" || continue
        src=$(findmnt -nro SOURCE --target "$p") || die "findmnt can't tell what holds $p"
        on_disk "$src" "$p"
    done
    now=$(lsblk -nro MOUNTPOINTS "$DISK") || die "lsblk can't list what is mounted from $DISK"
    ! grep -q . <<<"$now" || die "something on $DISK is mounted, or in use as swap"
    now=$(lsblk -lnpo NAME,TYPE "$DISK") || die "lsblk can't list what sits on $DISK"
    now=$(awk '$2 != "disk" && $2 != "part" { print $1 }' <<<"$now" | sort -u | paste -sd ' ' -)
    [[ -z $now ]] || die "$now still sits on $DISK: close it by hand first"
}

# --- Arguments --------------------------------------------------------------------------
[[ $# -eq 6 ]] || die "$USAGE"
SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4 LOADER=$5 MODE=$6
ISO_NAME=${SOPLOS_ISO_NAME:-} ISO_BYTES=${SOPLOS_ISO_BYTES:-} ISO_SHA256=${SOPLOS_ISO_SHA256:-}
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
case $LOADER in grub|systemd-boot|limine) ;; *) die "LOADER is grub, systemd-boot or limine, not \"$LOADER\"" ;; esac
case $MODE in PLAIN|LUKS) ;; *) die "the last word is PLAIN or LUKS, not \"$MODE\"" ;; esac
[[ -n $ISO_NAME && $ISO_BYTES =~ ^[1-9][0-9]*$ && $ISO_SHA256 =~ ^[0-9a-f]{64}$ ]] ||
    die "SOPLOS_ISO_NAME, SOPLOS_ISO_BYTES and SOPLOS_ISO_SHA256 must say which image this is; there is no default"
[[ ${ISO##*/} == "$ISO_NAME" ]] || die "the image is ${ISO##*/}, not $ISO_NAME"
[[ $EUID -eq 0 ]] || die "run it as root"
# A mount namespace of its own, as in deepin-bootstrap.sh.  The helper binds
# this system's /run on the new root's, so PackageKit's apt hook there (apt.conf.d/
# 20packagekit) reaches this system's D-Bus, which starts its packagekit and
# polkit.  polkitd's sandbox is a copy of the mounts that systemd sees: were
# ours among them, it would hold the image and the new disk until it stops.
if [[ ${BKO_SOPLOS_NS:-} != 1 ]]; then
    command -v unshare >/dev/null || die "this system has no unshare"
    BKO_SOPLOS_NS=1 exec unshare --mount --propagation private bash "$0" "$@"
fi
FIRMWARE=bios
if [[ -d /sys/firmware/efi ]]; then
    FIRMWARE=uefi
    [[ $(cat /sys/firmware/efi/fw_platform_size 2>/dev/null || echo 64) == 64 ]] || die "the firmware isn't 64-bit"
    findmnt -rn /sys/firmware/efi/efivars >/dev/null || die "the firmware's variables aren't mounted: no boot entry could be made"
fi
[[ $LOADER-$FIRMWARE != systemd-boot-bios ]] || die "this system was started by BIOS: systemd-boot needs UEFI"
KEY=$KEYS/disk-passphrase
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do [[ -s $KEYS/$f ]] || die "no $KEYS/$f"; done
if [[ $MODE == LUKS ]]; then
    [[ -s $KEY ]] || die "no $KEY"
    check_passphrase "$KEY"
fi
for t in lsblk findmnt blkid blockdev udevadm sha256sum chroot losetup cryptsetup unshare awk paste stat ps; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true

find_disk
refuse_disk
[[ ! -e /dev/mapper/soplos-root ]] || die "/dev/mapper/soplos-root exists already: close it by hand first"
step "checking $ISO_NAME"
[[ -f $ISO && $(stat -c %s "$ISO") == "$ISO_BYTES" ]] || die "$ISO isn't a file of $ISO_BYTES bytes"
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256"

# --- The live system: the image's squashfs under a tmpfs, chrooted into -----------------
# $W is a private tmpfs: nothing mounted below it reaches other mount namespaces.
OPENED=no
# holders: what keeps $W busy: its mounts, the processes in them, and the other
# mount namespaces that have a copy.
holders() {
    local p l n own
    own=$(readlink /proc/self/ns/mnt)
    grep -o " ${W}[ /].*" "$MOUNTINFO" | sed 's/^/  mounted:/'
    for p in /proc/[0-9]*; do
        for l in "$p"/{root,cwd,exe} "$p"/fd/*; do
            n=$(readlink "$l" 2>/dev/null) || continue
            [[ $n != "$W"/* ]] || echo "  ${p#/proc/} ($(cat "$p/comm" 2>/dev/null)): ${l#"$p"/} is $n"
        done
        ! grep -q " $W/" "$p/maps" 2>/dev/null || echo "  ${p#/proc/} ($(cat "$p/comm" 2>/dev/null)): maps a file there"
        n=$(readlink "$p/ns/mnt" 2>/dev/null) || continue
        [[ $n == "$own" ]] || ! grep -q " $W/" "$p/mountinfo" 2>/dev/null || echo "  ${p#/proc/} ($(cat "$p/comm" 2>/dev/null)): its own mount namespace has a copy"
    done
    losetup -a | sed 's/^/  loop: /'
}
teardown() {
    local _
    for _ in 1 2 3 4 5; do
        findmnt -rn "$W" >/dev/null || break
        umount -R "$W" 2>/dev/null || sleep 1
    done
    ! findmnt -rn "$W" >/dev/null || { { echo "soplos-bootstrap: $W is busy:"; umount -R "$W"; holders; } >&2; return 1; }
    rmdir "$W" 2>/dev/null || true
    [[ $OPENED == no || ! -e /dev/mapper/soplos-root ]] || cryptsetup close soplos-root
}
[[ ! -e $W ]] || die "$W exists: another run, or a failed one (umount -R $W; rmdir $W)"
mkdir -m 700 "$W"
# in_ns NS: the processes in the mount namespace NS.
in_ns() {
    local p
    for p in /proc/[0-9]*; do [[ $(readlink "$p/ns/mnt" 2>/dev/null) != "$1" ]] || echo "${p#/proc/}"; done
}
# stop_left: stops what the last "contained" (below) left running: every process
# in its mount namespace, and so none of this system's.
exec 3>&2       # for its words, where stderr is a log
stop_left() {
    local ns left s
    [[ -e $W/ns ]] || return 0
    ns=$(cat "$W/ns")
    [[ $ns == mnt:* && $ns != "$(readlink /proc/self/ns/mnt)" ]] || die "that wasn't a mount namespace of its own: $ns"
    for s in TERM TERM KILL KILL none; do
        left=$(in_ns "$ns")
        [[ -n $left ]] || { rm "$W/ns"; return 0; }
        left=$(paste -sd ' ' - <<<"$left")
        [[ $s != none ]] || die "still running: $left"
        echo "left running, now stopped ($s): $(ps -o pid=,args= -p "${left// /,}" | paste -sd ';' -)" >&3
        # shellcheck disable=SC2086
        kill -s "$s" $left 2>/dev/null || true
        sleep 1
    done
}
trap 'set +e; (stop_left); teardown' EXIT
mount -t tmpfs -o size=2G,mode=0700 bko-soplos "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live,target}
mount -o loop,ro "$ISO" "$W/iso"
[[ -f $W/iso/live/filesystem.squashfs ]] || die "$ISO has no live/filesystem.squashfs"
mount -t squashfs -o loop,ro "$W/iso/live/filesystem.squashfs" "$W/lower"
L=$W/live T=$W/target
mount -t overlay overlay -o "lowerdir=$W/lower,upperdir=$W/upper,workdir=$W/work" "$L"
grep -qx 'ID=soplos' "$W/lower/usr/lib/os-release" || die "the image isn't Soplos Linux (no ID=soplos in its os-release)"
CODENAME=$(sed -n 's/^VERSION_CODENAME=//p' "$W/lower/usr/lib/os-release" | tr -d '"')
case $CODENAME in tyron|tyson|boro|sway) ;; *) die "the image's edition is \"$CODENAME\", which this script doesn't know" ;; esac
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
# This system's own /run, not a tmpfs with /run/udev bound in: the helper binds
# /run on the new root's without the mounts below it (system.rs, enter), and
# lsblk there reads UUIDs and partition types from udev's database.
mount --bind /run "$L/run"; mount --make-private "$L/run"
# The last of the three places where the helper looks for the squashfs, and the
# only one that isn't in /run.
mkdir -p "$L/usr/lib/live/mount/medium"
mount --bind "$W/iso" "$L/usr/lib/live/mount/medium"
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
# In the overlay, so not in what the helper copies: without a desktop only this
# file tells the helper its edition, and without one it writes no entry-token.
echo "$CODENAME" >"$L/etc/soplos-edition"
rm -f "$L/etc/resolv.conf"
cat /etc/resolv.conf >"$L/etc/resolv.conf"
# The live root's udevadm only, for the helper's "udevadm settle": on a Soplos
# stick it waits for udev, since nothing is a chroot there.  (In the overlay:
# the new root gets the image's own.)
mv "$L/usr/bin/udevadm" "$L/usr/bin/udevadm.bko"
printf '#!/bin/sh\nSYSTEMD_IGNORE_CHROOT=1 exec /usr/bin/udevadm.bko "$@"\n' >"$L/usr/bin/udevadm"
chmod 755 "$L/usr/bin/udevadm"
ENV=(PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C DEBIAN_FRONTEND=noninteractive)
live() { chroot "$L" /usr/bin/env -i "${ENV[@]}" "$@"; }
# contained CMD...: CMD with mounts of its own, and then stop_left.
contained() {
    local rc=0
    unshare --mount --propagation private sh -c 'readlink /proc/self/ns/mnt >"$0" && exec "$@"' "$W/ns" "$@" 3>&- || rc=$?
    stop_left
    return "$rc"
}
# session CMD...: CMD in the live root, contained.
session() { contained chroot "$L" /usr/bin/env -i "${ENV[@]}" "$@"; }
for t in "$INSTALLER" lsblk sfdisk wipefs udevadm cryptsetup unsquashfs mkfs.fat mkfs.ext4 mkfs.btrfs btrfs mkswap blkid; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done
out=$(session /bin/sh -c 'udevadm settle --timeout=30; echo "exit $?"' 2>&1) || true
[[ $out == "exit 0" ]] || die "udevadm settle doesn't work in the live root, so the installer wouldn't wait for udev (${out//$'\n'/; })"
# As the helper binds it: udev's database must come along.
session /bin/sh -c 'mkdir /tmp/run && mount --bind /run /tmp/run && ls /tmp/run/udev/data | grep -q .' ||
    die "udev's database wouldn't be in the new root's /run, so lsblk there would show no UUID or partition type"
live rmdir /tmp/run
live sh -c 'test ! -e /run/live/medium/live/filesystem.squashfs && test ! -e /run/initramfs/live/live/filesystem.squashfs && test -f /lib/live/mount/medium/live/filesystem.squashfs' ||
    die "the installer wouldn't take the squashfs from $ISO"
live getent hosts deb.debian.org >/dev/null || die "no network: the installer downloads packages"
# GRUB is installed from the image's own packages (the design's assumption 2).
echo "image: $CODENAME, $(sed -n 's/^VERSION_ID=//p' "$W/lower/usr/lib/os-release"); its GRUB: $(live dpkg-query -W -f '${Package} ${Version}  ' 'grub-*' shim-signed 2>/dev/null || true)"

# --- The plan, the dry run, the install -------------------------------------------------
bytes=$(blockdev --getsize64 "$DISK") || die "blockdev can't tell $DISK's size"
lss=$(blockdev --getss "$DISK") || die "blockdev can't tell $DISK's sector size"
LAYOUT=$(layout_parts "$FIRMWARE" "$LOADER" "$MODE" "$bytes")
root_bytes=$(awk '$4 == "/" { print $2 }' <<<"$LAYOUT")
(( root_bytes >= $(min_root "$CODENAME") )) || die "$DISK is too small: / would get $root_bytes bytes, and $CODENAME needs $(min_root "$CODENAME")"
awk '{ print "    plan:", $0 }' <<<"$LAYOUT"
(umask 077; head -c 4096 /dev/urandom | LC_ALL=C tr -dc 'a-z0-9' | cut -c1-20 >"$W/tester-password")
[[ $(wc -c <"$W/tester-password") -eq 21 ]] || die "a short password came out of /dev/urandom; run again"
# helper LOG [--dry-run]: the plan goes through a pipe, never into a file.
helper() {
    local log=$1; shift
    plan_json "$FIRMWARE" "$LOADER" "$MODE" "$DISK" "$HOST" "$W/tester-password" "$KEY" <<<"$LAYOUT" |
        session "$INSTALLER" --helper "$@" >"$log" 2>&1
}

step "the installer's dry run"
helper "$W/dry-run.log" --dry-run || true       # its last line says whether it failed
check_dry_run "$W/dry-run.log" "$lss"
echo "the dry run is as expected: $(grep -c '"line":"\$ ' "$W/dry-run.log") commands, all on $DISK"

refuse_disk
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' ')) and installing"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
[[ $MODE != LUKS ]] || OPENED=yes
t0=$SECONDS
helper "$W/install.log" || true
no_secret "$W/install.log" || die "the installer's output shows a secret (not printed)"
grep -v '^{"kind":"progress"' "$W/install.log" | sed 's/^/    /'
finished "$W/install.log" false || die "the installer failed (above)"
echo "the installer took $((SECONDS - t0)) s; warnings: $(grep -c '"line":"WARNING' "$W/install.log" || true)"

# --- BackShot1's own ----------------------------------------------------------------------
step "for BackShot1: SSH for root by key only, the fixed host key, the serial console"
udevadm settle
ROOTDEV=$(part "$DISK" "$(part_of /)")
if [[ $MODE == LUKS ]]; then
    [[ -e /dev/mapper/soplos-root ]] || cryptsetup open --key-file=- "$ROOTDEV" soplos-root <"$KEY"
    ROOTDEV=/dev/mapper/soplos-root
fi
mount -t btrfs -o subvol=@ "$ROOTDEV" "$T"
mount "$(part "$DISK" "$(part_of /boot)")" "$T/boot"
fat=$(awk '$3 == "vfat" { print $4 }' <<<"$LAYOUT")
[[ -z $fat ]] || mount -t vfat -o umask=0077 "$(part "$DISK" "$(part_of "$fat")")" "$T$fat"
mount --rbind /dev "$T/dev"; mount --make-rslave "$T/dev"
mount -t proc proc "$T/proc"
mount --rbind /sys "$T/sys"; mount --make-rslave "$T/sys"
mount -t tmpfs -o mode=0755 run "$T/run"
in_target() { contained chroot "$T" /usr/bin/env -i "${ENV[@]}" "$@" </dev/null; }

if ! in_target sh -c 'command -v sshd' >/dev/null; then
    echo "installing openssh-server: the image has none"
    # The installer's own way: the resolver (a link, a file or none) aside for
    # the download, then back.
    [[ ! -e $T/etc/resolv.conf && ! -L $T/etc/resolv.conf ]] || mv -T "$T/etc/resolv.conf" "$T/etc/resolv.conf.bko"
    cat /etc/resolv.conf >"$T/etc/resolv.conf"
    in_target apt-get -y -q --no-install-recommends install openssh-server >"$W/apt.log" 2>&1 || { tail -n 10 "$W/apt.log"; die "apt-get install openssh-server failed"; }
    rm "$T/etc/resolv.conf"
    [[ ! -e $T/etc/resolv.conf.bko && ! -L $T/etc/resolv.conf.bko ]] || mv -T "$T/etc/resolv.conf.bko" "$T/etc/resolv.conf"
fi
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -m 600 "$W/tester-password" "$T/root/tester-password"
install -m 600 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
printf '# BackShot1: root by key only (soplos-bootstrap.sh)\nPermitRootLogin prohibit-password\n' >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
in_target systemctl enable ssh.service 2>&1 | sed 's/^/    /' || die "ssh.service couldn't be enabled"
mkdir -p "$T/run/sshd"
in_target sshd -T >"$W/sshd.txt" || die "sshd refuses its configuration"
grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/sshd.txt" || die "sshd doesn't read sshd_config.d/10-backshot1.conf"

# The serial console.  The menus on the FAT are changed in place: limine-update
# would search every ESP again, and kernel-install write the images again.
ROOT_UUID=$(blkid -s UUID -o value "$ROOTDEV")
[[ $ROOT_UUID =~ ^[0-9a-f-]{36}$ ]] || die "no UUID for $ROOTDEV"
console_words "$ROOT_UUID" "$T/etc/kernel/cmdline"
if [[ $LOADER == grub ]]; then
    mkdir -p "$T/etc/default/grub.d"
    printf '# BackShot1 (soplos-bootstrap.sh)\nGRUB_CMDLINE_LINUX="$GRUB_CMDLINE_LINUX %s"\n' "$KARGS" >"$T/etc/default/grub.d/99-backshot1.cfg"
    in_target update-grub >"$W/grub.log" 2>&1 || { tail -n 10 "$W/grub.log"; die "update-grub failed"; }
    menus=$T/boot/grub/grub.cfg
else
    menus=$(grep -rlF --include='*.conf' "root=UUID=$ROOT_UUID" "$T$fat") || die "no menu on $fat names the new root"
    while read -r f; do console_words "$ROOT_UUID" "$f"; done <<<"$menus"
fi
while read -r f; do grep -qF -- "$KARGS" "$f" || die "${f#"$T"} hasn't the serial console"; done <<<"$menus"

leaks=$(grep -rlaF -f "$W/tester-password" "$T/etc" "$T/boot" "$T/var/log" 2>/dev/null || true)
[[ $MODE != LUKS ]] || leaks+=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" "$T/var/log" 2>/dev/null || true)
[[ -z $leaks ]] || die "a secret is in: ${leaks//$'\n'/ }"

# What the design's section 8 asks of a real install.
step "facts"
lsblk -o NAME,START,SIZE,FSTYPE,FSVER,LABEL,PARTTYPE,UUID "$DISK"
for f in usr/lib/os-release etc/fstab etc/crypttab etc/kernel/cmdline etc/kernel/entry-token etc/limine-soplos/install.conf; do
    [[ ! -e $T/$f ]] || sed "s|^|  /$f: |" "$T/$f"
done
ls "$T/lib/modules" | sed 's/^/  kernel: /'
find "$T/boot" -type f ! -path '*/boot/grub/*' -printf '  boot: /boot/%P %s\n' | sort
# Not head: it can leave before a long menu's end, and pipefail would then stop the script.
while read -r f; do grep -E 'root=UUID=|initrd|module_path|linux' "$f" | sed "s|^[[:space:]]*|  ${f##*/}: |" | sed -n 1,20p; done <<<"$menus"
in_target dpkg-query -W -f '  ${db:Status-Abbrev}${Package} ${Version}\n' 'grub-*' shim-signed systemd-boot limine limine-soplos dracut openssh-server 2>/dev/null || true
if [[ $FIRMWARE == uefi ]]; then in_target efibootmgr 2>&1 | sed 's/^/  firmware: /' || true; fi
df -h "$T" "$T/boot" "$T$fat"

step "unmounting"
sync
trap - EXIT
teardown || die "the new system couldn't be unmounted"
[[ ! -e /dev/mapper/soplos-root ]] || die "/dev/mapper/soplos-root is still open"
# No mount namespace at all holds the new disk: the kernel takes its table again
# only then.  (More than once: udev can still be reading it.)
for _ in 1 2 3 4 5; do udevadm settle; rc=0; blockdev --rereadpt "$DISK" 2>/dev/null || rc=$?; ((rc)) || break; sleep 1; done
((rc == 0)) || die "something still holds $DISK"
echo BKO-SOPLOS-INSTALL-OK
