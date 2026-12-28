#!/bin/bash
# Install Vendefoul Wolf, the Bspwm edition of 2026-05-31 (Devuan 6 excalibur
# underneath, sysvinit's init with OpenRC), on a real machine from another
# running Linux (the BackOtter rescue stick), as its installer Refracta does,
# for BackShot1 (docs/design/vendefoul-wolf.md).  As root, on the rescue
# booted by UEFI:
#
#   vendefoul-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             NVMe or SATA, not a USB disk, not the one holding ISO or
#             KEYS_DIR, not the stick's
#   ISO       VendefoulWolf-Bspwm-20260531_1352.iso; its size and sha256 are
#             checked here
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login) and ssh_host_ed25519_key{,.pub} (the fixed host key)
#   HOSTNAME  3 to 63 lower-case letters, digits and dashes (the installer
#             takes no shorter one)
#
# Which installer.  The image has two.  Lupinus can't be used: on UEFI it makes
# no boot entry and no EFI/BOOT, so its disk doesn't start by itself (seen in a
# VM), and it can't name an NVMe disk's partitions.  Refracta 9.7.0
# (/usr/bin/refractainstaller-yad, "the installer" below) does work, and
# Lupinus has a button that starts it.
#
# Replayed, not run.  Its commands are run here one by one, in its order, from
# the image's live system: the live squashfs under a tmpfs overlay, chrooted
# into, with the new disk at /target there, as in a live session.  The script
# itself with a stand-in for yad, which draws its windows, was the other way.
# Not taken, because:
#   - its first step asks for the time zone, the locale and the keyboard
#     through debconf's GNOME windows, which a stand-in for yad can't answer;
#   - it goes on after most errors, so a failed mke2fs or rsync could still end
#     in "Installation complete";
#   - it ends with "umount -l /target" and "rm -rf /target" while /dev and
#     /sys (with the firmware's variables) are bound inside.  Should that
#     umount fail, the rm would reach the rescue's own;
#   - it logs with "set -x" and has the passwords on command lines.
# What it reads is taken from the image unchanged: the list of files not to
# copy, its inittab, and its post-install scripts, which are run as they are.
# PINS, below, has the checksum of each file that this script was written
# from.  With another image, it stops there until somebody has read them again.
#
# The choices (the rest is the installer's default):
#   the disk      in the partitioning step, GPT: a 512 MiB ESP at 1 MiB, and an
#                 ext4 root that fills the disk but for its last MiB
#   no separate /home or /boot, no encryption, no existing swap partition: so
#                 /swapfile, 256 MiB
#   on            UUIDs in fstab, no automatic login (desktop and console), the
#                 pre-install and post-install scripts
#   pre-install   Europe/Paris, en_US.UTF-8, the keyboard left at us
#   the user      lobo renamed to tester (the form's real name, lobo, is left as
#                 it is), no sudo; root has a password
#   the loader    "Install bootloader": EFI/BOOT alone, by grub-install
#                 --removable, with no firmware boot entry.  The firmware must
#                 start EFI/BOOT/BOOTX64.EFI by itself.  Shim and GRUB are
#                 signed, the kernel isn't: Secure Boot must be off.
#
# The live session.  The installer copies the running live system, and that
# one has been through live-config at its boot.  So live-config is run here
# too, for the parts that reach the disk (LIVE_COMPONENTS), in namespaces of
# its own: the host name in /etc/hosts, the locale, the time zone's file,
# LightDM's automatic login (the installer turns it into a comment, which
# stays), the console login that the installer then takes out (it replaces
# /etc/inittab, and keeps the old one as inittab.DATE), pam's login file, and
# SSH's host keys.  Before it, live-boot rewrites /etc/network/interfaces: the
# same two lines are written here.
#
# What differs from a person's install:
#   - The disk is taken apart (LVM, LUKS, md) and wiped first.
#   - No live session ran.  Missing are its logs, what a desktop session writes
#     in lobo's home, the empty ~/.kde/share/config, and live-config's state
#     files for the parts not run (sudo, anacron, ssl-cert): the installer
#     undoes or doesn't copy what those do.
#   - /etc/resolv.conf is the image's (8.8.8.8 and others).  NetworkManager
#     would have rewritten it in the live session; now the first boot does.
#   - The keyboard's package isn't configured again: with every answer left as
#     it is, its settings stay, and setupcon would change the rescue's console.
#   - update-grub runs with os-prober off, by a file in /etc/default/grub.d
#     that is removed after it.  Else the menu would list the stick and other
#     disks.
#   - The kernel that runs the install is the rescue's.
#   - A command that fails stops the run (but for one in rename_user's loops).
#
# Quirks of this installer, left as they are:
#   - The installed system keeps the image's initrd, a live one of 95 MB:
#     Refracta makes a new one only when it encrypts.
#   - It copies without hard links (rsync -avX): linked files come out as
#     separate ones.
#   - /boot/vmlinuz and /boot/initrd.img are the image's dangling links.
#   - live-boot, live-config, live-tools and the installer itself stay; only
#     Lupinus is removed.
#
# Then, for BackShot1 only, and marked as ours below: root's authorized_keys,
# a drop-in for sshd that lets root in by key only, and the fixed ed25519 host
# key.  sshd and avahi-daemon are in OpenRC's default runlevel already, which
# is checked.  Root's and tester's passwords are random, kept in
# /root/root-password and /root/tester-password (mode 600) and printed nowhere.
# Nothing is downloaded or upgraded: no network is needed, and the project's
# unsigned package source (apt.fury.io) is never asked.
#
# An encrypted layout would come in at four places, as in the installer:
# make_filesystems (LUKS on $ROOTDEV, the file system on $ROOTFS), fstab_text's
# first line, a crypttab, and update-initramfs after the loader.  Not written.
#
# At the end the script checks the result.  Prints BKO-VENDEFOUL-INSTALL-OK.

set -euo pipefail
umask 022
USAGE="usage: vendefoul-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_NAME=VendefoulWolf-Bspwm-20260531_1352.iso
ISO_BYTES=2282766336
ISO_SHA256=4d60cd37fbba255eeb68d472d91ce4cf04cd851af0b792b83e8b32a01c195cbb
KVER=6.18.32-vendefoul
# The installer and what it reads or runs.
PINS="e5bb41af447125cfb785b6ec3cc0c3a4c998ecc2f15d081b297054d61b9b2f27  usr/bin/refractainstaller-yad
0fcd3099d035d5b64517b679af3e1c937fc8f7aa36ed68f2258f206d3e92aa23  etc/refractainstaller.conf
84a6a0ecce0953414c8d7e6520ebddbb8fd2982cf09479f71caac13414afcfc1  usr/lib/refractainstaller/installer_exclude.list
315a4cafacf570eab089031d81e872ae71302b4298071b85a11b8872569b6c17  usr/lib/refractainstaller/inittab.debian
0f013fe4a78f7c3af0e2ef5df23a9755d27e65eb50ec64b762926814465a8689  usr/lib/refractainstaller/pre-install/loc-timezn.sh
76d975f2c25d16b5278b4fbe81e12c0c3b954f4f3b60987b02d090d7eef321a2  usr/lib/refractainstaller/post-install/cleanup-install.sh
9a73ec4e948556649b546c7ac3d3e576bf11e4aeb9f85b9f06ca08ccaf86196d  usr/lib/refractainstaller/post-install/vendefoul-cleanup.sh"
RLIB=/usr/lib/refractainstaller
# live-config's parts that reach the disk (above).
LIVE_COMPONENTS=hostname,locales,tzdata,lightdm,sysvinit,util-linux,login,openssh-server
LIVE_HOST=vendefoulwolf
LIVE_USER=lobo
USERNAME=tester
TZONE=Europe/Paris
LOCALE=en_US.UTF-8
ESP_MIB=512
MIN_ROOT_MIB=10240            # the system is 6.3 GB, the swap file 256 MiB
# /etc/refractainstaller.conf's swapfile_blocksize and swapfile_count.
SWAP_BS=1024 SWAP_COUNT=262144
ESP_FILES="BOOTX64.CSV BOOTX64.EFI grub.cfg grubx64.efi mmx64.efi"
W=/run/bko-vendefoul
MOUNTINFO=/proc/self/mountinfo

die() { echo "vendefoul-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# --- The layout, as functions (the unit tests run them) ----------------------------------

# root_mib DISK_BYTES: the root's size: the disk in whole MiB, less the 1 MiB
# before the ESP, the ESP, and the last MiB (gparted leaves it free for GPT's
# second table).
root_mib() { echo $(($1 / 1048576 - 1 - ESP_MIB - 1)); }

# sfdisk_text ROOT_MIB: the partitions, for sfdisk.  In MiB, so that it holds
# for any sector size.
sfdisk_text() {
    printf 'label: gpt\n'
    printf 'start=1MiB, size=%sMiB, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B\n' "$ESP_MIB"
    printf 'start=%sMiB, size=%sMiB, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4\n' $((1 + ESP_MIB)) "$1"
}

# table_text ROOT_MIB SECTOR_BYTES: the partitions, "NUMBER START SIZE TYPE" in
# sectors, to compare with.
table_text() {
    local m=$((1048576 / $2))
    printf '1 %s %s c12a7328-f81f-11d2-ba4b-00a0c93ec93b\n' "$m" $((ESP_MIB * m))
    printf '2 %s %s 0fc63daf-8483-4772-8e79-3d69d8477de4\n' $(((1 + ESP_MIB) * m)) $(($1 * m))
}

# sfdisk_table: "sfdisk -d"'s output on stdin as table_text writes it.
sfdisk_table() {
    tr 'A-F' 'a-f' | sed -nE 's/^\/dev\/[^ ]*[^0-9]([0-9]+) : start= *([0-9]+), size= *([0-9]+), type=([0-9a-f-]+).*/\1 \2 \3 \4/p'
}

# part_prefix DISK: "p" after a digit (nvme0n1p1), else nothing (sda1).
part_prefix() { case $1 in *[0-9]) echo p ;; *) echo "" ;; esac; }

# fstab_text ROOT_UUID ESP_UUID: the installer's /etc/fstab.
fstab_text() {
    printf 'UUID=%s\t/\text4\tdefaults,noatime\t0\t1\n' "$1"
    printf '/swapfile\tnone\tswap\tsw\t0\t0\n'
    printf 'UUID=%s\t/boot/efi\tvfat\tumask=0077\t0\t1\n' "$2"
}

# grub_first FILE: grub.cfg's first entry's kernel line, in single spaces: what
# starts by itself.
grub_first() { awk '$1 == "linux" { $1 = $1; print; exit }' "$1"; }

# own_password SHADOW OLD_SHADOW USER OLD_NAME: USER has a password, and not
# the one that the image gives OLD_NAME.
own_password() {
    local new old
    new=$(awk -F: -v u="$3" '$1 == u { print $2 }' "$1") && old=$(awk -F: -v u="$4" '$1 == u { print "was " $2 }' "$2") || return 1
    [[ $new == \$* && -n $old && "was $new" != "$old" ]]
}

# --- The installer's steps, as functions (the unit tests run them) -----------------------
# TARGET is /target.  "live" runs a command in the live system's root.

# PRE_INSTALL ZONE: pre-install/loc-timezn.sh, run in the live system by
# "bash -ec".  Its sed lines are the same.  The answers to its questions are
# given by what each package reads first: /etc/localtime for tzdata,
# locale.gen and the default locale for locales.
# shellcheck disable=SC2016  # expanded by the bash it is given to
PRE_INSTALL='
sed -i "/^[a-z][a-z]_/s/^/# /" /etc/locale.gen
CURRENT_LOCALE=$(grep -v "^#" /etc/default/locale | cut -d= -f2)
sed -i "s/# $CURRENT_LOCALE/$CURRENT_LOCALE/" /etc/locale.gen
ln -nsf "/usr/share/zoneinfo/$1" /etc/localtime
echo "$1" >/etc/timezone
dpkg-reconfigure -fnoninteractive tzdata
dpkg-reconfigure -fnoninteractive locales
'

# dev_nodes TARGET: "some basic entries in /dev".
dev_nodes() {
    local n
    while read -r n; do
        # shellcheck disable=SC2086  # MODE NAME TYPE MAJOR MINOR
        set -- "$1" $n
        live mknod -m "$2" "$1/dev/$3" "$4" "$5" "$6"
    done <<<"622 console c 5 1
666 null c 1 3
666 zero c 1 5
666 ptmx c 5 2
666 tty c 5 0
444 random c 1 8
444 urandom c 1 9"
    live chown root:tty "$1/dev/console" "$1/dev/ptmx" "$1/dev/tty"
    live ln -s /proc/self/fd "$1/dev/fd"
    live ln -s /proc/self/fd/0 "$1/dev/stdin"
    live ln -s /proc/self/fd/1 "$1/dev/stdout"
    live ln -s /proc/self/fd/2 "$1/dev/stderr"
    live ln -s /proc/kcore "$1/dev/core"
    live ln -s /run/shm "$1/dev/shm"
    live mkdir "$1/dev/pts"
}

# swap_file TARGET
swap_file() {
    live dd if=/dev/zero "of=$1/swapfile" "bs=$SWAP_BS" "count=$SWAP_COUNT" status=none
    live mkswap "$1/swapfile"
    live chmod 600 "$1/swapfile"
}

# sshd_passwords TARGET: ssh_pass="yes", /etc/refractainstaller.conf's.  The
# first sed leaves sshd_config~ behind, as the installer does.
sshd_passwords() {
    live sed -i~ 's/PasswordAuthentication no/PasswordAuthentication yes/' "$1/etc/ssh/sshd_config"
    live sed -i 's/PermitRootLogin yes/PermitRootLogin prohibit-password/' "$1/etc/ssh/sshd_config"
}

# host_name TARGET OLD NEW
host_name() {
    live sed -i "s/$2/$3/" "$1/etc/hostname"
    live sed -i "s/$2/$3/g" "$1/etc/hosts"
}

# rename_user TARGET OLD NEW REAL_NAME.  The loops are the installer's: they
# split names at spaces, so files with a space in their path keep the old home.
rename_user() {
    live chroot "$1" usermod -l "$3" "$2"
    live chroot "$1" groupmod -n "$3" "$2"
    live chroot "$1" usermod -d "/home/$3" -m "$3"
    # shellcheck disable=SC2016  # expanded by the live system's bash
    live bash -c 'for d in .config .local; do
        for i in $(grep -r "/home/$2" "$1/home/$3/$d" | awk -F":" "{ print \$1 }"); do
            sed -i "s/\/home\/$2/\/home\/$3/g" "$i"
        done
    done' rename "$1" "$2" "$3" 2>/dev/null || true
    live chroot "$1" chfn -f "$4" "$3"
}

# no_autologin TARGET: the desktop's (LightDM is the only one of the
# installer's list in this image), then the console's.
no_autologin() {
    live sed -i 's/^autologin/#autologin/g' "$1/etc/lightdm/lightdm.conf"
    if live grep -q 'respawn:/bin/login -f' "$1/etc/inittab"; then
        live mv "$1/etc/inittab" "$1/etc/inittab.$(date +%Y%m%d_%H%M)"
        live cp "$RLIB/inittab.debian" "$1/etc/inittab"
    fi
}

# set_password TARGET USER FILE: FILE's line, twice, on passwd's stdin.
set_password() { cat "$3" "$3" | live chroot "$1" passwd "$2"; }

# post_install: the installer's own scripts, unchanged.  They work on /target,
# and write what they do to /var/log/refractainstaller.log of the live system.
post_install() {
    local f
    for f in "$L$RLIB"/post-install/*; do
        [[ ! -x $f ]] || live bash "${f#"$L"}"
    done
}

# sshd_text: BackShot1's drop-in.  sshd takes the first value it reads, and
# sshd_config includes the drop-ins at its start.
sshd_text() { printf '# BackShot1 (vendefoul-bootstrap.sh): root by key only\nPermitRootLogin prohibit-password\n'; }

# in_runlevel ROOT NAME: OpenRC starts NAME in its default runlevel.
in_runlevel() { [[ -x $1/etc/init.d/$2 && $(readlink "$1/etc/runlevels/default/$2") == "/etc/init.d/$2" ]]; }

# --- The disk's checks, as functions (the unit tests run them with fake tools) -----------
# Each fails closed: a command that errors, or an answer that says nothing,
# stops the run.

is_block() { [[ -b $1 ]]; }

# find_disk: DISK, the one disk with $SERIAL.  By serial and nothing else.
find_disk() {
    local disks
    disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$SERIAL" '$2 == "disk" && $3 == s { print $1 }') || die "lsblk can't list the disks"
    [[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] ||
        die "not exactly one disk has serial $SERIAL (found: $(paste -sd ' ' - <<<"${disks:-none}"))"
    DISK=$disks
}

# on_disk SOURCE WHAT: dies if findmnt's SOURCE (a btrfs "[/subvol]" cut off)
# is on $DISK.  A source that is no device (tmpfs, a network file system) is on
# no disk; a block device is on the disks under it (all of them: an md array or
# an LV may sit on several), a loop device on the one holding its backing file.
on_disk() {
    local s d t l bf
    [[ -n $1 ]] || die "can't tell what $2 is mounted from"
    while read -r s; do
        s=${s%%\[*}
        if ! is_block "$s"; then
            [[ $s != /dev/* ]] || die "$s, which holds $2, is no block device here"
            continue
        fi
        d=$(lsblk -snlpo NAME,TYPE "$s" | awk '$2 == "disk" || $2 == "loop" { print $2, $1 }') ||
            die "lsblk can't tell which disk holds $2 ($s)"
        [[ -n $d ]] || die "can't tell which disk holds $2 ($s)"
        while read -r t l; do
            if [[ $t == disk ]]; then [[ $l != "$DISK" ]] || die "$2 is on $DISK"; continue; fi
            bf=$(losetup -nO BACK-FILE "$l" | sed 's/[[:space:]]*$//') && [[ $bf == /* ]] ||
                die "can't tell what file backs $l ($2)"
            bf=$(findmnt -nro SOURCE --target "$bf") || die "findmnt can't tell what holds $l's backing file ($2)"
            on_disk "$bf" "$2"
        done <<<"$d"
    done <<<"$1"
}

# not_in_use: nothing on $DISK is mounted, or swapped to (lsblk's [SWAP]).
not_in_use() {
    local m
    m=$(lsblk -nro MOUNTPOINTS "$DISK") || die "lsblk can't list what is mounted from $DISK"
    ! grep -q . <<<"$m" || die "something on $DISK is mounted, or in use as swap"
}

# refuse_disk: dies unless $DISK may be erased: not USB, not the disk holding
# the ISO or the keys (the backup drive), nor the stick's, and not in use.
refuse_disk() {
    local tran p src
    tran=$(lsblk -dno TRAN "$DISK") || die "lsblk can't tell how $DISK (serial $SERIAL) is attached"
    [[ ${tran//[[:space:]]/} != usb ]] || die "$DISK (serial $SERIAL) is a USB disk"
    for p in "$ISO" "$KEYS"; do
        src=$(findmnt -nro SOURCE --target "$p") || die "findmnt can't tell what holds $p"
        on_disk "$src" "$p"
    done
    # findmnt also exits 1 where nothing is mounted: ask the kernel's list.
    if grep -q ' /cdrom ' "$MOUNTINFO"; then
        src=$(findmnt -nro SOURCE /cdrom) || die "findmnt can't tell what the stick is mounted from"
        on_disk "$src" "the stick"
    fi
    not_in_use
}

# same_disk: $DISK is still the disk with $SERIAL (names can move when a
# device resets).
same_disk() {
    local now
    now=$(lsblk -dnro TYPE,SERIAL "$DISK") || die "lsblk can't read $DISK's serial again"
    [[ $now == "disk $SERIAL" ]] || die "$DISK is no longer the disk with serial $SERIAL (now: ${now:-nothing})"
}

# holders: "NAME TYPE" of what sits on $DISK's partitions, children first, each
# once (an md array on two partitions is listed under both).
holders() { lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 != "disk" && $2 != "part" && !seen[$1]++' | tac; }

# whole_stack: dies if anything on $DISK also sits on another disk: an active
# holder (md, crypt, LV) by lsblk, and a volume group, active or not, by its PVs.
# Taking such a one down, or wiping its part here, would harm the other disk.
whole_stack() {
    local hs n t others mine pvl members rows pv vu vg
    hs=$(holders) || die "lsblk can't list what sits on $DISK"
    while read -r n t; do
        [[ -n $n ]] || continue
        case $t in crypt|lvm|raid*) ;; *) die "$n on $DISK is a $t: this script takes down only crypt, lvm and raid holders" ;; esac
        others=$(lsblk -snlpo NAME,TYPE "$n" | awk -v d="$DISK" '$2 == "disk" && $1 != d { print $1 }' | sort -u | paste -sd ' ' -) ||
            die "lsblk can't tell which disks $n sits on"
        [[ -z $others ]] || die "$n ($t) on $DISK also sits on $others: take it down by hand first"
    done <<<"$hs"
    mine=$(lsblk -lnpo NAME "$DISK") || die "lsblk can't list $DISK's partitions"
    members=$(lsblk -lnpo NAME,FSTYPE "$DISK" | awk '$2 == "LVM2_member" { print $1 }' | sort -u) || die "lsblk can't list $DISK's file systems"
    rows=
    if command -v pvs >/dev/null; then
        # A PV that is missing now has the name [unknown]: on no disk of ours.
        rows=$(pvs --noheadings --separator '|' -o pv_name,vg_uuid,vg_name | sed 's/^[[:space:]]*//; s/[[:space:]]*$//') ||
            die "pvs can't list the LVM volumes"
    fi
    pvl=$(cut -d'|' -f1 <<<"$rows")
    while read -r n; do
        [[ -z $n ]] || grep -qxF -- "$n" <<<"$pvl" || die "$n is an LVM volume that pvs doesn't know: can't tell whether its volume group is also on another disk"
    done <<<"$members"
    while IFS='|' read -r pv vu vg; do
        [[ -n $vu ]] && grep -qxF -- "$pv" <<<"$mine" || continue
        # By the group's UUID: a cloned disk's group has the same name.
        others=$(awk -F'|' -v u="$vu" '$2 == u { print $1 }' <<<"$rows" | grep -vxF -- "$mine" | paste -sd ' ' - || true)
        [[ -z $others ]] || die "the volume group $vg on $DISK also has $others: take it apart by hand first"
    done <<<"$rows"
}

# take_down: closes what sits on $DISK.  In rounds: lsblk's order is not always
# the one in which a thin pool's parts let go.
take_down() {
    local hs n t _
    for _ in 1 2 3 4 5 6; do
        hs=$(holders) || die "lsblk can't list what sits on $DISK"
        [[ -n $hs ]] || return 0
        while read -r n t; do
            case $t in
            crypt) cryptsetup close "$n" ;;
            lvm) dmsetup remove "$n" ;;
            raid*) mdadm --stop "$n" ;;
            esac </dev/null || true
        done <<<"$hs"
        udevadm settle
    done
    hs=$(holders) || die "lsblk can't list what sits on $DISK"
    [[ -z $hs ]] || die "$DISK still has $(cut -d' ' -f1 <<<"$hs" | paste -sd ' ' -) on it: take it apart by hand"
}

# erase_disk: the last look, then the wipe.
erase_disk() {
    local names sectors
    same_disk
    not_in_use
    whole_stack
    take_down
    names=$(lsblk -lnpo NAME "$DISK" | sort -r) || die "lsblk can't list $DISK's partitions"
    # shellcheck disable=SC2086  # one word each
    wipefs -aq $names
    # Zero the first 4 MiB and the last 1 MiB (old GPT backup header, signatures).
    sectors=$(blockdev --getsz "$DISK") || die "blockdev can't tell $DISK's size"
    dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
    dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none
    blockdev --rereadpt "$DISK" 2>/dev/null || true
    udevadm settle
}

# --- Arguments --------------------------------------------------------------------------
[[ $# -eq 4 ]] || die "$USAGE"
SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9][a-z0-9-]{1,61}[a-z0-9]$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name of 3 to 63 characters"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
[[ $EUID -eq 0 ]] || die "run it as root"
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI: the installer would install GRUB for BIOS"
[[ $(cat /sys/firmware/efi/fw_platform_size 2>/dev/null || echo 64) == 64 ]] || die "the firmware isn't 64-bit"
[[ -s $ISO ]] || die "no $ISO"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot losetup sfdisk awk cmp tac paste base64 realpath; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true

step "checking $(basename "$ISO")"
bytes=$(stat -Lc %s "$ISO")
[[ $bytes == "$ISO_BYTES" ]] || die "$ISO is $bytes bytes, not $ISO_BYTES ($ISO_NAME)"
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256 ($ISO_NAME)"

find_disk
refuse_disk
SECTOR=$(blockdev --getss "$DISK") || die "blockdev can't tell $DISK's sector size"
[[ $SECTOR == 512 || $SECTOR == 4096 ]] || die "$DISK has $SECTOR-byte sectors"
PFX=$(part_prefix "$DISK")
# The installer's esp_dev and install_dev; ROOTFS is its install_part, which an
# encrypted layout would set to /dev/mapper/root_fs.
ESP=$DISK${PFX}1 ROOTDEV=$DISK${PFX}2 ROOTFS=$DISK${PFX}2
bytes=$(blockdev --getsize64 "$DISK") || die "blockdev can't tell $DISK's size"
ROOT_MIB=$(root_mib "$bytes")
((ROOT_MIB >= MIN_ROOT_MIB)) || die "$DISK is too small: / would have $ROOT_MIB MiB, and it needs $MIN_ROOT_MIB"
echo "layout: ESP $ESP_MIB MiB, root $ROOT_MIB MiB, sectors of $SECTOR bytes"

# --- The live system: the ISO's squashfs under a tmpfs, chrooted into -----------------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.  The new disk is mounted inside the live root, at the installer's
# /target.
in_chroot_procs() {
    local p r
    for p in /proc/[0-9]*; do
        r=$(readlink "$p/root" 2>/dev/null) || continue
        [[ $r == "$W"/* ]] && echo "${p#/proc/}"
    done
    return 0
}
# teardown: everything below $W unmounted.  Fails if that took a lazy umount:
# something then still holds the mounts, perhaps the new disk's.
teardown() {
    local pids _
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
        sleep 1
    fi
    for _ in 1 2 3 4 5; do
        umount -R "$W" 2>/dev/null && return 0
        sleep 1
    done
    echo "vendefoul-bootstrap: $W is busy; unmounted lazily" >&2
    umount -R -l "$W" || true
    return 1
}
cleanup() {
    # A reader of our output that is gone must not stop this half-way.
    trap '' PIPE
    set +e
    teardown
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "vendefoul-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-vendefoul "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
SQFS=$W/iso/live/filesystem.squashfs
[[ -f $SQFS ]] || die "$ISO has no live/filesystem.squashfs"
mount -t squashfs -o loop,ro "$SQFS" "$W/lower"
SQ=$W/lower L=$W/live T=$W/live/target
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
grep -qx 'ID=vendefoul' "$L/usr/lib/os-release" && grep -qx 'VERSION_ID="6"' "$L/usr/lib/os-release" ||
    die "the ISO's live root isn't Vendefoul Wolf 6"
(cd "$SQ" && sha256sum -c --quiet - <<<"$PINS") || die "the ISO's installer isn't the one this script was written from (above)"
[[ -s $SQ/boot/vmlinuz-$KVER && -s $SQ/boot/initrd.img-$KVER && -d $SQ/usr/lib/modules/$KVER ]] || die "the image has no kernel $KVER"
grep -q "^$LIVE_USER:x:1000:1000:" "$SQ/etc/passwd" || die "the image has no user $LIVE_USER with uid 1000"
[[ $(cat "$SQ/etc/hostname") == "$LIVE_HOST" ]] || die "the image's host name isn't $LIVE_HOST"
[[ -d $SQ/etc/default/grub.d ]] || die "the image has no /etc/default/grub.d"
for s in ssh avahi-daemon; do in_runlevel "$SQ" "$s" || die "the image doesn't start $s in OpenRC's default runlevel"; done
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
# The installer's PATH.
ENV=(PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin HOME=/root USER=root LOGNAME=root SHELL=/bin/bash LANG=C.UTF-8)
live() { chroot "$L" /usr/bin/env -i "${ENV[@]}" "$@"; }
# session CMD...: CMD in the live root with a host name, process IDs and mounts
# of its own.  live-config sets the host name and signals init: neither may
# reach the rescue's.
session() { live /usr/bin/unshare --uts --mount --pid --fork --kill-child --mount-proc "$@" </dev/null; }
in_target() { live chroot /target "$@"; }
for t in unshare live-config dpkg-reconfigure ssh-keygen mkfs.vfat mke2fs rsync mknod mkswap; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done
echo "image: $(. "$SQ/usr/lib/os-release" && echo "$PRETTY_NAME"), Devuan $(cat "$SQ/etc/devuan_version"), kernel $KVER"

# live-boot's file (9990-netbase.sh), which the installer copies.
printf 'auto lo\niface lo inet loopback\n\n' >"$L/etc/network/interfaces"

# The sleep: live-config leaves a tee writing its log, which ends with the
# namespace.
step "the live session's set-up: live-config, for $LIVE_COMPONENTS"
session /usr/bin/env "LIVE_CONFIG_CMDLINE=boot=live username=$LIVE_USER components=$LIVE_COMPONENTS" \
    /bin/sh -c '/usr/bin/live-config start; rc=$?; sleep 1; exit $rc' >"$W/live-config.log" 2>&1 || { tail -n 20 "$W/live-config.log"; die "live-config failed"; }
sed -n '1,20s/^/    /p' "$W/live-config.log"
! grep -q ':ERROR' "$W/live-config.log" || die "a part of live-config failed (above)"
grep -qx "LANG=$LOCALE" "$L/etc/default/locale" || die "live-config didn't set the locale"
grep -q "respawn:/bin/login -f $LIVE_USER " "$L/etc/inittab" || die "live-config didn't set the console's login"
[[ $(grep -cx "autologin-user=$LIVE_USER" "$L/etc/lightdm/lightdm.conf") == 2 ]] || die "live-config didn't set LightDM's automatic login"
grep -qE "^127\.0\.0\.1 .* $LIVE_HOST\$" "$L/etc/hosts" || die "live-config didn't put $LIVE_HOST in /etc/hosts"
for k in rsa ecdsa ed25519; do [[ -s $L/etc/ssh/ssh_host_${k}_key ]] || die "live-config made no $k host key for SSH"; done

# Steps 1 to 12: what refractainstaller-yad does from "Actual installation
# begins here" on.  The partitions are made before that, in the window
# "Partitioning", and the ESP is formatted in the one after it.
step "1. pre-install/loc-timezn.sh: $TZONE, $LOCALE"
session /bin/bash -ec "$PRE_INSTALL" pre-install "$TZONE" >"$W/pre-install.log" 2>&1 || { tail -n 20 "$W/pre-install.log"; die "the pre-install step failed"; }
sed -n '1,20s/^/    /p' "$W/pre-install.log"

# --- The disk ---------------------------------------------------------------------------
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
erase_disk

# make_partitions: the person's step in gparted.
make_partitions() {
    same_disk
    sfdisk_text "$ROOT_MIB" | sfdisk -q --wipe always "$DISK"
    udevadm settle
    is_block "$ESP" && is_block "$ROOTDEV" || die "$DISK's partitions didn't come up"
}
# make_filesystems: the installer's two commands, and its mount.  Joined by &&:
# called before "||", it runs without "set -e".
make_filesystems() {
    live mkfs.vfat -F 32 "$ESP" && live mke2fs -t ext4 "$ROOTFS" && udevadm settle &&
        live mkdir /target && live mount "$ROOTFS" /target
}
step "2. partitions and file systems"
make_partitions
make_filesystems >"$W/mkfs.log" 2>&1 || { tail -n 20 "$W/mkfs.log"; die "the file systems weren't made"; }
sed 's/^/    /' "$W/mkfs.log"
uuid() { blkid -p -s UUID -o value "$1"; }
ROOT_UUID=$(uuid "$ROOTFS") ESP_UUID=$(uuid "$ESP")
[[ $ROOT_UUID =~ ^[0-9a-f-]{36}$ && $ESP_UUID =~ ^[0-9A-F]{4}-[0-9A-F]{4}$ ]] || die "the new file systems have no UUIDs ($ROOT_UUID, $ESP_UUID)"

# --- The system -------------------------------------------------------------------------
step "3. the copy: rsync -avX / /target/"
t0=$(date +%s)
n=$(live rsync -avX / /target/ --filter='P lost+found' --filter='H lost+found' --exclude-from="$RLIB/installer_exclude.list" 2>"$W/rsync.err" | wc -l) ||
    { tail -n 20 "$W/rsync.err"; die "rsync failed"; }
echo "copied $n entries in $(($(date +%s) - t0)) s"

step "4. /dev, the swap file"
dev_nodes /target
swap_file /target

step "5. fstab, sshd's passwords"
fstab_text "$ROOT_UUID" "$ESP_UUID" >"$T/etc/fstab"
sed 's/^/    /' "$T/etc/fstab"
sshd_passwords /target

step "6. the chroot's mounts, the ESP at /boot/efi"
live mount --bind /dev/ /target/dev/
live mount --bind /proc/ /target/proc/
live mount --rbind /sys/ /target/sys/
live mount --make-rslave /target/sys/
live mkdir /target/boot/efi
live mount "$ESP" /target/boot/efi/

step "7. GRUB: grub-install --bootloader-id=vendefoul --removable --recheck, update-grub"
in_target grub-install --bootloader-id=vendefoul --removable --recheck 2>&1 | sed 's/^/    /' || die "grub-install failed"
# os-prober off for this one run (the header).
no_prober=etc/default/grub.d/zz-bko-build-no-os-prober.cfg
echo 'GRUB_DISABLE_OS_PROBER=true' >"$T/$no_prober"
in_target update-grub 2>&1 | sed 's/^/    /' || die "update-grub failed"
rm -f "${T:?}/$no_prober"
rm -f "$T/boot/grub/setup_left_core_image_in_filesystem"

step "8. the host name $HOST"
in_target /bin/bash -c "shadowconfig on"
host_name /target "$LIVE_HOST" "$HOST"

step "9. the user $USERNAME ($LIVE_USER renamed)"
rename_user /target "$LIVE_USER" "$USERNAME" "$LIVE_USER"

step "10. no automatic login"
no_autologin /target

step "11. not in the group sudo; the passwords"
in_target deluser "$USERNAME" sudo
(
    umask 077
    for u in root "$USERNAME"; do
        pw=$(head -c 96 /dev/urandom | base64 -w0 | tr -dc 'a-z0-9')
        printf '%s\n' "${pw:0:20}" >"$W/$u-password"
    done
)
for u in root "$USERNAME"; do
    [[ $(wc -c <"$W/$u-password") -eq 21 ]] || die "a short password came out of /dev/urandom; run again"
    set_password /target "$u" "$W/$u-password"
done

step "12. the post-install scripts"
packages() { in_target dpkg-query -W -f '${db:Status-Abbrev} ${Package} ${Version}\n'; }
packages >"$W/packages.before"
post_install
packages >"$W/packages.after"
sed -n '1,40s/^/    /p' "$L/var/log/refractainstaller.log"

# --- BackShot1's own ----------------------------------------------------------------------
# From here on nothing is the installer's.
step "for BackShot1: root by key only, the fixed host key"
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -d -m 755 "$T/etc/ssh/sshd_config.d"
sshd_text >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
for u in root "$USERNAME"; do install -m 600 -o 0 -g 0 "$W/$u-password" "$T/root/$u-password"; done
mount -t tmpfs -o mode=0755 run "$T/run"
mkdir -p "$T/run/sshd"
in_target /usr/sbin/sshd -t || die "sshd refuses its configuration"
in_target /usr/sbin/sshd -T -C user=root,host=localhost,addr=127.0.0.1 >"$W/sshd-root.txt" || die "sshd -T failed"
umount "$T/run"

# --- The result -------------------------------------------------------------------------
step "checking"
bad=()
expect() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; bad+=("$1"); fi; }
G=$T/boot/efi/EFI
expect "the partitions, to the sector" test "$(sfdisk -d "$DISK" | sfdisk_table)" = "$(table_text "$ROOT_MIB" "$SECTOR")"
expect "fstab, to the byte" cmp -s "$T/etc/fstab" <(fstab_text "$ROOT_UUID" "$ESP_UUID")
expect "the swap file: 256 MiB, mode 600" test "$(stat -c '%s %a' "$T/swapfile"):$(blkid -p -s TYPE -o value "$T/swapfile")" = "$((SWAP_BS * SWAP_COUNT)) 600:swap"
expect "the ESP holds EFI/BOOT alone: $ESP_FILES" \
    test "$(ls "$T/boot/efi"):$(ls "$G"):$(LC_ALL=C ls "$G/BOOT" | paste -sd ' ' -)" = "EFI:BOOT:$ESP_FILES"
expect "GRUB's stub beside it finds this root" grep -qE "^search\.fs_uuid $ROOT_UUID root " "$G/BOOT/grub.cfg"
expect "grub.cfg's first entry starts $KVER from this root" \
    test "$(grub_first "$T/boot/grub/grub.cfg")" = "linux /boot/vmlinuz-$KVER root=UUID=$ROOT_UUID ro quiet tpm_tis.interrupts=0"
expect "grub.cfg lists no other disk's system" sh -c '! grep -q "^[[:space:]]*menuentry .*(on /dev/" "$1"' sh "$T/boot/grub/grub.cfg"
expect "os-prober's switch is as the image has it" test ! -e "$T/$no_prober"
expect "the kernel and the initrd are the image's" \
    sh -c 'cmp -s "$1/vmlinuz-$3" "$2/vmlinuz-$3" && cmp -s "$1/initrd.img-$3" "$2/initrd.img-$3"' sh "$SQ/boot" "$T/boot" "$KVER"
expect "the host name $HOST, also in /etc/hosts" \
    sh -c 'test "$(cat "$1/hostname")" = "$2" && test "$(grep -cE "^127\.0\.[01]\.1[[:space:]].*$2\$" "$1/hosts")" = 2' sh "$T/etc" "$HOST"
expect "/etc/network/interfaces is live-boot's: the loopback alone" cmp -s "$T/etc/network/interfaces" <(printf 'auto lo\niface lo inet loopback\n\n')
expect "the time zone $TZONE" test "$(readlink "$T/etc/localtime"):$(cat "$T/etc/timezone")" = "/usr/share/zoneinfo/$TZONE:$TZONE"
expect "the locale $LOCALE, and no other made" \
    test "$(grep -v '^#' "$T/etc/default/locale"):$(grep -E '^[a-z]' "$T/etc/locale.gen")" = "LANG=$LOCALE:$LOCALE UTF-8"
expect "the user $USERNAME, uid 1000, at /home/$USERNAME; no $LIVE_USER" \
    sh -c 'grep -q "^$2:x:1000:1000:[^:]*:/home/$2:" "$1/etc/passwd" && test -d "$1/home/$2" && ! test -e "$1/home/$3" && ! grep -q "^$3:" "$1/etc/passwd" "$1/etc/group" && ! grep -qE "[:,]$3(,|\$)" "$1/etc/group"' sh "$T" "$USERNAME" "$LIVE_USER"
expect "$USERNAME isn't in sudo" sh -c '! grep -qE "^sudo:.*[:,]$2(,|\$)" "$1/etc/group"' sh "$T" "$USERNAME"
expect "root has a password of its own, not the image's" own_password "$T/etc/shadow" "$SQ/etc/shadow" root root
expect "$USERNAME has a password of its own, not $LIVE_USER's" own_password "$T/etc/shadow" "$SQ/etc/shadow" "$USERNAME" "$LIVE_USER"
expect "no automatic login at the desktop" sh -c 'test "$(grep -cx "#autologin-user=$2" "$1")" = 2 && ! grep -q "^autologin" "$1"' sh "$T/etc/lightdm/lightdm.conf" "$LIVE_USER"
expect "no automatic login on the console: the installer's inittab" cmp -s "$T/etc/inittab" "$SQ$RLIB/inittab.debian"
expect "the post-install scripts removed lupinus-installer, and changed no other package" \
    cmp -s <(grep -v '^ii  lupinus-installer ' "$W/packages.before") "$W/packages.after"
expect "Lupinus was there to remove" grep -q '^ii  lupinus-installer ' "$W/packages.before"
expect "dpkg --audit is clean" test -z "$(in_target dpkg --audit)"
for s in ssh avahi-daemon; do expect "OpenRC starts $s in its default runlevel" in_runlevel "$T" "$s"; done
expect "sshd lets root in by key only" grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/sshd-root.txt"
expect "the fixed host key" cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"

step "facts"
lsblk -o NAME,START,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE,UUID "$DISK"
grep -E '^[[:space:]]*(menuentry|submenu|linux)[[:space:]]' "$T/boot/grub/grub.cfg" | cut -c 1-150 | sed 's/^/  menu: /'
find "$T/boot/efi" -type f -printf '  esp: %P %s\n' | sort
for d in "$T"/etc/runlevels/*/; do echo "  runlevel $(basename "$d"): $(ls "$d" | paste -sd ' ' -)"; done
in_target id "$USERNAME" | sed 's/^/  /'
in_target ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub | sed 's/^/  /'
ls -l "$T/root/root-password" "$T/root/$USERNAME-password" "$T/swapfile" "$T"/etc/inittab* "$T"/etc/ssh/sshd_config* | sed "s|$T||; s/^/  /"
if command -v efibootmgr >/dev/null; then efibootmgr | sed 's/^/  firmware: /' || true; fi
df -h "$T" "$T/boot/efi"

step "unmounting"
sync
rm -f "${W:?}"/*-password
teardown || bad+=("unmounting: something still held $W")
rmdir "$W" || bad+=("$W is still there")
trap - EXIT
((${#bad[@]} == 0)) || die "${#bad[@]} checks failed: $(printf '%s; ' "${bad[@]}")"
echo BKO-VENDEFOUL-INSTALL-OK
