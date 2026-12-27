#!/bin/bash
# Install VitruvianOS (V\OS) 0.7.0 trixie amd64 on a real machine from another
# running Linux (the BackOtter rescue stick), as its own graphical installer
# does with its defaults, for BackShot1 (docs/design/vitruvian.md).  As root,
# on the rescue:
#
#   vitruvian-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       vos-0.7.0-trixie-amd64-uefi.iso; its sha256 is checked here
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login) and ssh_host_ed25519_key{,.pub} (the fixed host key).  No
#             disk passphrase: this installer has no encryption
#
# How it installs.  The graphical Installer only collects the choices.  The
# work is done by one shell script on the ISO, /usr/libexec/vos-install-helper
# ("the helper"), which the Installer starts once.  This script runs that same
# helper, unchanged, from the ISO's live system: the live squashfs under a
# tmpfs overlay, chrooted into, as the live session is.  Nothing of the helper
# is replayed or replaced.  Not run: the Installer window, and pkexec, which
# only makes the helper root (we are root already).
#
# Everything said below about the installer was read in its source at tag
# 0.7.0; the pinned checksums show that the ISO has the same helper files.
# File names are the source's.  "Seen" is used only for what a run showed.
#
# The Installer's call (src/apps/installer/WorkerThread.cpp, _RunFullInstall):
#
#   pkexec /usr/libexec/vos-install-helper --full-install --plan PLAN
#          --bios none --swap partition:plan        <SETUP
#
#   PLAN   /tmp/vos-install-plan-XXXXXX, the disk's layout (plan_text, below;
#          TargetSetupWindow.cpp, _BuildPlan, and PartitionPlanBuilder.cpp)
#   SETUP  the account, on stdin through a pipe (setup_conf, below;
#          InstallerWindow.cpp, _ComposeSetupConf)
#
#   Left out as the Installer leaves them out by default: --nvram ("Register a
#   firmware boot entry" is off), --esp (the plan makes the ESP, and the helper
#   finds it), --removable, --allow-reformat-esp and --allow-clobber-efi.
#   --keep-ssh ("Keep SSH enabled") is left out too: it only stops the helper
#   from disabling SSH, and the image has SSH disabled already.
#
# The disk (GPT; the partitions get no names):
#   p1  1 MiB at 1 MiB, BIOS boot, left empty
#   p2  512 MiB at 2 MiB, the ESP, FAT32 labelled ESP, /boot/efi
#   p3  at 514 MiB, ext4 labelled vitruvian-root, /, holding /boot
#   p4  the RAM's size, swap labelled swap; the last 1 MiB of the disk is free
#
# The boot loader is one GRUB file made by grub-mkstandalone, written to
# EFI/Vitruvian/grubx64.efi and copied to EFI/BOOT/BOOTX64.EFI.  There is no
# firmware boot entry, so the firmware must start the second one.  There is no
# shim: Secure Boot must be off.
#
# The namespaces.  The helper runs in mount and PID namespaces of its own (the
# live system's unshare).  In a plain chroot, systemd's udevadm answers
# "Running in chroot, ignoring request" and doesn't wait, because PID 1 has
# another root.  The helper calls "udevadm settle" after each partition, so
# mkfs could then race with udev.  With its own PID 1 inside the live root, the
# live root is no chroot to systemd, as in the live session, and the target
# still is one.  Tried on Debian 13 (the same systemd 257.13) with a root made
# for the test, not yet on the stick; so the script checks it before it erases
# anything, and prints what udevadm said.  The mount namespace also keeps the
# helper's mounts off the rescue.
#
# What differs from a person's install:
#   - The disk is taken apart (LVM, LUKS, swap) and wiped first.
#   - The live system never ran, so files that a live session writes (logs,
#     the login screen's settings, the keymap and locale the person picked in
#     the live desktop) are not copied to the installed system.
#   - The kernel that runs the install is the rescue's.
#   - /etc/resolv.conf is the image's own: a plain file left from its build,
#     which names 127.0.0.53, though the image has no systemd-resolved.  The
#     helper copies it as it is.  In a live session with a network,
#     NetworkManager would probably have rewritten it before the copy; here it
#     can only do so at the installed system's first boot.
#   - pkexec's PKEXEC_UID isn't set (the helper only uses it to give the
#     plan's result file to the live user).
#
# Known quirks of this installer, left as they are and printed under "facts":
#   - The helper sets umask 077 for the account's file and doesn't set it back
#     (_do_commit_setup), so files it makes later, such as
#     /boot/grub/grub.cfg, should be readable by root only.
#   - The image ships /etc/ssh/sshd_config.d/debug.conf, which lets root in
#     with a password over SSH.  BackShot1's drop-in comes first and wins for
#     root; other users may still use a password.
#   - grub.cfg also gets an entry "Vitruvian (SSH Debug)".
#
# Then, for BackShot1 only, and marked as ours below: root's authorized_keys;
# a drop-in for sshd that lets root in by key only and reads the keys from
# /root/.ssh (V\OS points sshd at /home/USER/config/settings/ssh, which root
# doesn't have); the fixed host key; ssh.service enabled.  The user tester has
# a random password, kept in /root/tester-password (mode 600) and printed
# nowhere.  Nothing is installed or upgraded with apt: V\OS's own package
# source is a nightly one and would change the system.  No network is needed.
#
# At the end the script checks the result: the partitions, fstab, the boot
# files, the account, no trace of the live user, and that every user.*
# extended attribute of the ISO's files (the desktop depends on user.beos.*)
# arrived with the same name and value.  Prints BKO-VITRUVIAN-INSTALL-OK.

set -euo pipefail
umask 022
USAGE="usage: vitruvian-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_SHA256=991264d31ddd8db34193ceb66771e1d7d5e5467f801a006872189e1b459c76ee
ISO_NAME="vos-0.7.0-trixie-amd64-uefi.iso"
KVER=6.12.121+deb13-amd64
VOS_VERSION=0.7.0
HELPER=/usr/libexec/vos-install-helper
# The helper and what it reads.  Any other version stops before the disk is
# touched.
PINS="c3b87358c0809b0cd3bd9fa5db1ceddcdda8a2477dee5a60fdc738be410a3b27  usr/libexec/vos-install-helper
7b822dcd2796e2b8a3b903ce85e57610de1f01d4203bee25aec394807b465dfc  usr/libexec/vos-partition-lib.sh
0e9c8bf45907d23a898111d9b154c2cffe4b4bb86cc92cdcde67f5aae1dccb67  usr/libexec/vos-firstboot-commit
3f8d934798f20f5a19b23d25265e58e4763d5181afbb716a68d442d0203d724c  usr/share/vos/installer/excludes.list
528a3626f8f27df479023a16fb7415287a2b9c6afa634a548df2e85e273c9333  usr/share/vos/grub/grub
eb7559cd5c6ffe334d8c3949e33f76b9376eda875441e70319bfd40700333008  etc/grub.d/15_vos
38cf6262d9e6c1df8b646e9b3d27a6d182dafb401a0e08e547c894a0e42a59d2  usr/share/vos/user-default-groups"
# What a person picks (or leaves) in the live session and the Installer.
LANGUAGE=en
KEYMAP=us
USERNAME=tester
MIN_ROOT_MIB=4096             # _BuildPlan refuses a smaller root
# The image's inode table has 328 files with extended attributes, about ten of
# them in places that attrs_flat leaves out.  Fewer than this means that
# they weren't all read.
MIN_ATTR_FILES=300
W=/run/bko-vitruvian
MOUNTINFO=/proc/self/mountinfo

die() { echo "vitruvian-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# --- The installer's rules, as functions (the unit tests run them) -----------------------

# swap_mib MEMTOTAL_KB: the swap partition's size, the RAM's in whole MiB
# (InstallerDefs.h, installer_ram_mib).
swap_mib() { echo $(($1 / 1024)); }

# root_mib DISK_BYTES SWAP_MIB: what _BuildPlan leaves for the root: the disk
# in whole MiB, less the 514 MiB before it, the swap, and 1 MiB at the end.
root_mib() { echo $(($1 / 1048576 - 514 - $2 - 1)); }

# plan_text DISK ROOT_MIB SWAP_MIB: the plan the Installer writes for "Erase
# disk" with every default (_BuildPlan's order; PartitionPlanBuilder.cpp's
# spelling, with an empty line before each [op]).
plan_text() {
    printf 'plan_version=1\ndisk=%s\ntable_type=gpt\n' "$1"
    printf '\n[op]\nkind=create_table\nid=t0\ntype=gpt\n'
    plan_create p_bios 1 1 bios_boot none
    plan_create p_esp 2 512 esp esp
    plan_format f_esp p_esp fat32 ESP esp
    printf '\n[op]\nkind=set_flags\nid=sf_esp\ntarget_ref=p_esp\nflag=esp\n'
    plan_create p_root 514 "$2" linux root
    plan_format f_root p_root ext4 vitruvian-root root
    plan_create p_swap $((514 + $2)) "$3" linux_swap swap
    plan_format f_swap p_swap swap swap swap
}
plan_create() { printf '\n[op]\nkind=create\nid=%s\nstart_mib=%s\nsize_mib=%s\ngpt_type=%s\nrole=%s\n' "$@"; }
plan_format() { printf '\n[op]\nkind=format\nid=%s\ntarget_ref=%s\nfilesystem=%s\nlabel=%s\nrole=%s\n' "$@"; }

# setup_conf HOSTNAME PASSWORD_FILE: what the Installer writes to the helper's
# stdin (_ComposeSetupConf): no full name, "sudo" ticked, automatic login not,
# no root password.
setup_conf() {
    printf 'language=%s\nkeymap=%s\nkeymap_variant=\nkeymap_options=\n' "$LANGUAGE" "$KEYMAP"
    printf 'username=%s\nhostname=%s\nsudo_enabled=1\nautologin=0\n' "$USERNAME" "$1"
    printf 'password=%s\n' "$(cat "$2")"
}

# fstab_text ROOT_UUID SWAP_UUID ESP_UUID: the helper's fstab (_do_config),
# to compare with.
fstab_text() {
    printf '# /etc/fstab - written by vos-install-helper\n'
    printf 'UUID=%s  /  ext4  errors=remount-ro  0  1\n' "$1"
    printf 'tmpfs               /tmp  tmpfs  defaults,nosuid,nodev  0  0\n'
    printf 'UUID=%s  none  swap  sw  0  0\n' "$2"
    printf 'UUID=%s  /boot/efi  vfat  umask=0077,shortname=mixed,nofail  0  2\n' "$3"
}

# table_text ROOT_MIB SWAP_MIB: the partitions, "NUMBER START SIZE TYPE" in
# 512-byte sectors, to compare with.
table_text() {
    printf '1 2048 2048 21686148-6449-6e6f-744e-656564454649\n'
    printf '2 4096 1048576 c12a7328-f81f-11d2-ba4b-00a0c93ec93b\n'
    printf '3 1052672 %s 0fc63daf-8483-4772-8e79-3d69d8477de4\n' $(($1 * 2048))
    printf '4 %s %s 0657fd6d-a4ab-43c4-84e5-0933c84b4f4f\n' $(((514 + $1) * 2048)) $(($2 * 2048))
}

# sfdisk_table: "sfdisk -d"'s output on stdin as table_text writes it.
sfdisk_table() {
    tr 'A-F' 'a-f' | sed -nE 's/^\/dev\/[^ ]*[^0-9]([0-9]+) : start= *([0-9]+), size= *([0-9]+), type=([0-9a-f-]+).*/\1 \2 \3 \4/p'
}

# part_prefix DISK: "p" after a digit (nvme0n1p1), else nothing (sda1).
part_prefix() { case $1 in *[0-9]) echo p ;; *) echo "" ;; esac; }

# menu_entries FILE: grub.cfg's entries, one per line.
menu_entries() { sed -nE 's/^[[:space:]]*menuentry "([^"]*)".*/\1/p' "$1"; }

# grub_starts FILE KVER ROOT_UUID SWAP_UUID: grub.cfg's first entry, the one
# that starts by itself, has that kernel, root and resume device.  Whole words
# are compared, not patterns: KVER has a "+".
grub_starts() {
    awk -v k="/boot/vmlinuz-$2" -v r="root=UUID=$3" -v s="resume=UUID=$4" '
        $1 == "menuentry" { e++ }
        e == 1 && $1 == "linux" {
            sub(/^\(\$root\)/, "", $2)
            for (i = 3; i <= NF; i++) have[$i] = 1
            ok = $2 == k && have[r] && have["rw"] && have[s]
        }
        END { exit !ok }' "$1"
}

# attrs_flat: getfattr's dump on stdin (file blocks) as sorted lines "PATH
# <tab> NAME=VALUE", without what the installer doesn't copy: the live user's
# home, what excludes.list names, and the root and the five folders that the
# live session has mounts on (their own attributes are hidden under those
# mounts, so a person's install loses them too).
attrs_flat() {
    awk '
        /^# file: / { f = substr($0, 9); sub(/^\.\//, "", f); next }
        /^$/ { next }
        f == "." || f ~ /^(proc|sys|dev|run|tmp)(\/|$)/ || f ~ /^home\/vos-live(\/|$)/ { next }
        f ~ /^(mnt|media|target|var\/tmp)\/./ { next }
        { print f "\t" $0 }' | LC_ALL=C sort
}

# attr_sum: one file's getfattr dump on stdin: how many attributes, and the
# sha256 of the sorted names and values.
attr_sum() {
    local a
    a=$(grep -E '^user\.' | LC_ALL=C sort || true)
    printf '%s %s\n' "$(grep -c . <<<"$a" || true)" "$(sha256sum <<<"$a" | cut -c1-64)"
}

# attrs_arrived ISO DISK LOST: attrs_flat's lists of both sides: every line of
# ISO is in DISK (LOST gets those that aren't), and ISO has at least
# MIN_ATTR_FILES files.
attrs_arrived() {
    local n
    LC_ALL=C comm -23 "$1" "$2" >"$3" || return 1
    n=$(cut -f1 "$1" | uniq | wc -l) || return 1
    ((n >= MIN_ATTR_FILES)) || { echo "  only $n of the ISO's files have attributes; at least $MIN_ATTR_FILES expected"; return 1; }
    [[ ! -s $3 ]]
}

# sshd_text: BackShot1's drop-in.  sshd takes the first value it reads, and
# this file sorts before the image's 10-vitruvian-paths.conf (which moves every
# user's keys to /home/USER/config/settings/ssh) and debug.conf (root and
# passwords allowed).  Other users' settings stay V\OS's.
sshd_text() {
    printf '# BackShot1 (vitruvian-bootstrap.sh): root by key only, from /root/.ssh\n'
    printf 'PermitRootLogin prohibit-password\n'
    printf 'Match User root\n    AuthorizedKeysFile /root/.ssh/authorized_keys\n'
}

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

# check_namespaces: the helper's programs see no chroot, and "udevadm settle"
# waits for udev (the header, "The namespaces").  Each answer must come from
# the program itself: a session that doesn't start, or a systemd-detect-virt
# that fails (it exits 1 then too, but says why), stops the run.
check_namespaces() {
    local out rc t0 try
    # The control: in the plain chroot it must say yes.
    live systemd-detect-virt --chroot || die "systemd-detect-virt doesn't see the live root's chroot: its answer means nothing"
    # In a shell, so not as PID 1: systemd's programs would then log to the
    # journal, not here.
    out=$(session /bin/sh -c 'echo in-session; systemd-detect-virt --chroot; echo "detect-virt $?"' 2>&1) ||
        die "the live root's namespaces don't start: ${out:-no output}"
    [[ $out == $'in-session\ndetect-virt 1' ]] ||
        die "systemd still sees a chroot in the live root's namespaces, or can't tell: the helper wouldn't wait for udev (${out//$'\n'/; })"
    for try in 1 2; do
        t0=$(date +%s) rc=0
        out=$(session /bin/sh -c 'echo in-session; udevadm settle --timeout=10; exit $?' 2>&1) || rc=$?
        [[ $out == in-session* ]] || die "the live root's namespaces don't start: ${out:-no output}"
        out=${out#in-session} out=${out#$'\n'}
        echo "udevadm settle in the live root: exit $rc after $(($(date +%s) - t0)) s${out:+: $out}"
        if [[ $out == *chroot* ]]; then die "udevadm still sees a chroot: the helper wouldn't wait for udev"; fi
        [[ $rc -ne 0 ]] || return 0
        [[ $try -eq 2 ]] || sleep 2
    done
    die "udevadm settle fails in the live root's namespaces: the helper couldn't wait for udev"
}

# --- Arguments --------------------------------------------------------------------------
[[ $# -eq 4 ]] || die "$USAGE"
SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
[[ $EUID -eq 0 ]] || die "run it as root"
# Under BIOS the helper would write only the fallback loader, and the
# Installer would offer GRUB in the MBR: another install than this one.
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
[[ $(cat /sys/firmware/efi/fw_platform_size 2>/dev/null || echo 64) == 64 ]] || die "the firmware isn't 64-bit"
[[ -s $ISO ]] || die "no $ISO"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot losetup sfdisk awk comm cmp tac paste base64; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true

step "checking $(basename "$ISO")"
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256 ($ISO_NAME)"

find_disk
refuse_disk
lss=$(blockdev --getss "$DISK") || die "blockdev can't tell $DISK's sector size"
[[ $lss == 512 ]] || die "$DISK has $lss-byte sectors: this script's checks are for 512"
PFX=$(part_prefix "$DISK")
ESP=$DISK${PFX}2 ROOTP=$DISK${PFX}3 SWAPP=$DISK${PFX}4
SWAP_MIB=$(swap_mib "$(awk '$1 == "MemTotal:" { print $2 }' /proc/meminfo)")
bytes=$(blockdev --getsize64 "$DISK") || die "blockdev can't tell $DISK's size"
ROOT_MIB=$(root_mib "$bytes" "$SWAP_MIB")
((ROOT_MIB >= MIN_ROOT_MIB)) || die "$DISK is too small: a swap of $SWAP_MIB MiB (the RAM's size) would leave / $ROOT_MIB MiB; the installer wants $MIN_ROOT_MIB"
echo "layout: root $ROOT_MIB MiB, swap $SWAP_MIB MiB (the RAM's size)"

# --- The live system: the ISO's squashfs under a tmpfs, chrooted into -----------------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.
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
    echo "vitruvian-bootstrap: $W is busy; unmounted lazily" >&2
    umount -R -l "$W" || true
    return 1
}
cleanup() {
    # A reader of our output that is gone must not stop this half-way.
    trap '' PIPE
    set +e
    teardown
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "vitruvian-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-vitruvian "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live,target}
mount -o loop,ro "$ISO" "$W/iso"
SQFS=$W/iso/live/filesystem.squashfs
[[ -f $SQFS ]] || die "$ISO has no live/filesystem.squashfs"
mount -t squashfs -o loop,ro "$SQFS" "$W/lower"
SQ=$W/lower L=$W/live T=$W/target
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
grep -qx 'ID=debian' "$L/usr/lib/os-release" && grep -qx 'VERSION_ID="13"' "$L/usr/lib/os-release" ||
    die "the ISO's live root isn't Debian 13"
(cd "$SQ" && sha256sum -c --quiet - <<<"$PINS") || die "the ISO's installer isn't $VOS_VERSION's (above): this script doesn't know it"
[[ -e $SQ/etc/vos/live ]] || die "the live root has no /etc/vos/live: the helper would refuse to install"
[[ -s $SQ/boot/vmlinuz-$KVER && -d $SQ/usr/lib/modules/$KVER ]] || die "the image has no kernel $KVER"
# Only /dev, /proc, /sys, /run and /tmp are mounted in the live root; the
# helper copies none of them (excludes.list).  Nothing else in it is changed:
# a change would be copied to the disk.
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
mkdir -p "$L/run/bko-squash" "$L/run/bko-target"
mount --bind "$SQ" "$L/run/bko-squash"
ENV=(PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root USER=root LOGNAME=root SHELL=/bin/sh LANG=C.UTF-8)
live() { chroot "$L" /usr/bin/env -i "${ENV[@]}" "$@"; }
# session CMD...: CMD as PID 1 of its own PID namespace, with its own mounts
# (the header, "The namespaces").
session() { live /usr/bin/unshare --mount --pid --fork --kill-child --mount-proc "$@"; }
for t in unshare getfattr rsync sfdisk wipefs mkfs.ext4 mkfs.fat mkswap udevadm systemd-detect-virt grub-mkstandalone openssl flock lsinitramfs; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done
vos=$(live dpkg-query -W -f '${Version}' vos 2>/dev/null || true)
[[ $vos == "$VOS_VERSION"* ]] || die "the live root's package vos is \"$vos\", not $VOS_VERSION"
echo "image: $(. "$SQ/usr/lib/os-release" && echo "$PRETTY_NAME"), vos $vos, kernel $KVER"

step "before the erase: the namespaces, and the attributes as this kernel shows them"
check_namespaces
# attr_of DIR PATH: attr_sum of PATH under the live root's DIR.
attr_of() { { live getfattr -h -d -m '^user\.' -e hex -- "$1$2" 2>/dev/null || true; } | attr_sum; }
SAMPLES="/home /system /system/servers/app_server /system/preferences/Locale"
for p in $SAMPLES; do
    a=$(attr_of /run/bko-squash "$p") b=$(attr_of "" "$p")
    [[ $a != "0 "* ]] || die "$p has no user.* attributes in the squashfs as this kernel shows it: they would be lost"
    [[ $a == "$b" ]] || die "$p's attributes differ through the overlay ($a; $b): they would be lost"
    echo "attributes: $p $a"
done

# --- The disk ---------------------------------------------------------------------------
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
erase_disk

# --- The helper -------------------------------------------------------------------------
step "the installer's helper: partitions, copy, configuration, boot loader"
PLAN=$(live mktemp /tmp/vos-install-plan-XXXXXX)
plan_text "$DISK" "$ROOT_MIB" "$SWAP_MIB" >"$L$PLAN"
sed 's/^/    plan: /' "$L$PLAN"
# tester's password: lower-case letters and digits, so that the rehearsal can
# type it.  In $W (a tmpfs, root's only) until the new system has it.
(
    umask 077
    pw=$(head -c 96 /dev/urandom | base64 -w0 | tr -dc 'a-z0-9')
    printf '%s\n' "${pw:0:20}" >"$W/tester-password"
)
[[ $(wc -c <"$W/tester-password") -eq 21 ]] || die "a short password came out of /dev/urandom; run again"
ARGS=(--full-install --plan "$PLAN" --bios none --swap partition:plan)
echo "running: $HELPER ${ARGS[*]}"
same_disk
not_in_use
t0=$(date +%s)
set +e
# stdout and stderr to one pipe in the Installer, to one file here.
setup_conf "$HOST" "$W/tester-password" | session "$HELPER" "${ARGS[@]}" >"$W/helper.log" 2>&1
rc=${PIPESTATUS[1]}
set -e
# rsync's progress lines left out (they end in CR, and name no file).
tr '\r' '\n' <"$W/helper.log" | grep -avE '^[[:space:]]*([0-9.,]+[A-Za-z]*[[:space:]]+[0-9]+%.*)?$' | sed 's/^/    helper: /' || true
grep -E '^(status|settle_ms|failed_op)=' "$L$PLAN.result" 2>/dev/null | sed 's/^/    result: /' || true
[[ $rc -eq 0 ]] || die "the helper failed with $rc (above)"
grep -aqF "full-install complete for $ROOTP" "$W/helper.log" || die "the helper ended without \"full-install complete for $ROOTP\""
echo "the helper took $(($(date +%s) - t0)) s; warnings: $(grep -acE 'warn:|failed|missing' "$W/helper.log" || true)"
grep -aE 'warn:|failed|missing' "$W/helper.log" | sed 's/^/    WARNING: /' || true
rm -f "${L:?}${PLAN:?}" "${L:?}${PLAN:?}.result"        # as the Installer does

# --- The result -------------------------------------------------------------------------
step "checking what the helper made"
udevadm settle
mount -t ext4 "$ROOTP" "$T"
mount -t vfat -o umask=0077 "$ESP" "$T/boot/efi"
mount --bind "$T" "$L/run/bko-target"
# What the commands chrooted into the target need (its /dev is empty: without
# this a "2>/dev/null" would make a file there).
mount --bind /dev "$T/dev"
mount -t proc proc "$T/proc"
mount -t tmpfs -o mode=0755 run "$T/run"
bad=()
expect() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; bad+=("$1"); fi; }
in_target() { chroot "$T" /usr/bin/env -i "${ENV[@]}" "$@"; }
uuid() { blkid -p -s UUID -o value "$1"; }
label() { blkid -p -s "$2" -o value "$1"; }
installed() { [[ $(in_target dpkg-query -W -f '${db:Status-Status}' "$1" 2>/dev/null) == installed ]]; }
ROOT_UUID=$(uuid "$ROOTP") SWAP_UUID=$(uuid "$SWAPP") ESP_UUID=$(uuid "$ESP")
G=$T/boot/efi/EFI
expect "the partitions, to the sector" test "$(sfdisk -d "$DISK" | sfdisk_table)" = "$(table_text "$ROOT_MIB" "$SWAP_MIB")"
expect "the labels ESP, vitruvian-root and swap" \
    test "$(label "$ESP" LABEL):$(label "$ROOTP" LABEL):$(label "$SWAPP" LABEL)" = ESP:vitruvian-root:swap
expect "the file systems vfat, ext4 and swap" test "$(label "$ESP" TYPE):$(label "$ROOTP" TYPE):$(label "$SWAPP" TYPE)" = vfat:ext4:swap
expect "fstab, to the byte" cmp -s "$T/etc/fstab" <(fstab_text "$ROOT_UUID" "$SWAP_UUID" "$ESP_UUID")
expect "the resume settings" \
    test "$(cat "$T/etc/initramfs-tools/conf.d/resume" "$T/etc/vos/resume-cmdline" 2>&1)" = "RESUME=UUID=$SWAP_UUID"$'\n'"resume=UUID=$SWAP_UUID"
expect "the kernel, its initrd and the Nexus modules" \
    test -s "$T/boot/vmlinuz-$KVER" -a -s "$T/boot/initrd.img-$KVER" -a -s "$T/usr/lib/modules/$KVER/updates/dkms/nexus.ko.xz"
expect "EFI/Vitruvian/grubx64.efi, and the same file at EFI/BOOT/BOOTX64.EFI" \
    sh -c 'test -s "$1/Vitruvian/grubx64.efi" && test -e "$1/Vitruvian/installed-by-vos" && cmp -s "$1/Vitruvian/grubx64.efi" "$1/BOOT/BOOTX64.EFI"' sh "$G"
expect "grub.cfg's first entry starts $KVER from this root" grub_starts "$T/boot/grub/grub.cfg" "$KVER" "$ROOT_UUID" "$SWAP_UUID"
expect "the host name $HOST" test "$(cat "$T/etc/hostname")" = "$HOST"
expect "a machine-id of its own" grep -qxE '[0-9a-f]{32}' "$T/etc/machine-id"
expect "the user $USERNAME, in sudo" sh -c 'case " $(chroot "$1" id -nG "$2") " in *" sudo "*) ;; *) exit 1 ;; esac' sh "$T" "$USERNAME"
# shellcheck disable=SC2016  # the hash's own $6$
expect "$USERNAME has a sha512 password; root is locked" \
    awk -F: -v u="$USERNAME" '$1 == u && $2 ~ /^\$6\$/ { a = 1 } $1 == "root" && $2 ~ /^!/ { b = 1 } END { exit !(a && b) }' "$T/etc/shadow"
expect "no live user, no live marker" sh -c '! grep -q "^vos-live:" "$1/etc/passwd" && ! test -e "$1/home/vos-live" && ! test -e "$1/etc/vos/live"' sh "$T"
for p in live-boot live-boot-initramfs-tools vos-live-session; do expect "no package $p" sh -c '! test "$1" = yes' sh "$(installed "$p" && echo yes)"; done
for p in vos openssh-server avahi-daemon network-manager; do expect "the package $p" installed "$p"; done
in_target lsinitramfs "/boot/initrd.img-$KVER" >"$W/initrd.list" 2>/dev/null || true
expect "the initrd has nothing of live-boot's" sh -c 'test -s "$1" && ! grep -qE "(^|/)(scripts/live|lib/live/)" "$1"' sh "$W/initrd.list"

step "the attributes: the ISO's files against the installed ones"
# attrs DIR OUT: every user.* attribute under the live root's DIR.  Fails if
# getfattr does, or says anything on stderr.
attrs() {
    local rc=0
    live sh -c 'cd "$1" && getfattr -RP -h -d -m "^user\." -e hex .' sh "$1" >"$2.raw" 2>"$2.err" || rc=$?
    attrs_flat <"$2.raw" >"$2" || rc=1
    sed -n '1,20s/^/  /p' "$2.err"
    [[ $rc -eq 0 && ! -s $2.err ]]
}
expect "the ISO's attributes were read without an error" attrs /run/bko-squash "$W/attrs.iso"
expect "the disk's attributes were read without an error" attrs /run/bko-target "$W/attrs.disk"
echo "the ISO: $(wc -l <"$W/attrs.iso") attributes on $(cut -f1 "$W/attrs.iso" | uniq | wc -l) files; the disk: $(wc -l <"$W/attrs.disk") on $(cut -f1 "$W/attrs.disk" | uniq | wc -l)"
expect "every attribute arrived, name and value" attrs_arrived "$W/attrs.iso" "$W/attrs.disk" "$W/attrs.lost"
cut -f1 "$W/attrs.lost" | uniq -c | sed -n '1,20s/^/    lost or changed: /p'
for p in $SAMPLES; do
    a=$(attr_of /run/bko-squash "$p") b=$(attr_of /run/bko-target "$p")
    expect "$p's attributes: $b" test "$a" = "$b"
done
umount "$L/run/bko-target"

# --- BackShot1's own ----------------------------------------------------------------------
# From here on nothing is V\OS's installer.
step "for BackShot1: root by key only, the fixed host key, ssh enabled"
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
sshd_text >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
install -m 600 -o 0 -g 0 "$W/tester-password" "$T/root/tester-password"
in_target systemctl enable ssh.service 2>&1 | sed 's/^/  /' || die "ssh.service couldn't be enabled"
mkdir -p "$T/run/sshd"
in_target /usr/sbin/sshd -t || die "sshd refuses its configuration"
in_target /usr/sbin/sshd -T -C user=root,host=localhost,addr=127.0.0.1 >"$W/sshd-root.txt" || die "sshd -T failed"
expect "sshd lets root in by key only, with /root/.ssh/authorized_keys" \
    sh -c 'grep -qixE "permitrootlogin (prohibit-password|without-password)" "$1" && grep -qix "authorizedkeysfile /root/.ssh/authorized_keys" "$1"' sh "$W/sshd-root.txt"
for u in ssh.service avahi-daemon.service NetworkManager.service janus.service; do
    expect "$u is enabled" test "$(in_target systemctl is-enabled "$u" 2>/dev/null || true)" = enabled
done
umount "$T/dev" "$T/proc" "$T/run"

step "facts"
lsblk -o NAME,START,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE,UUID "$DISK"
sed 's/^/  fstab: /' "$T/etc/fstab"
menu_entries "$T/boot/grub/grub.cfg" | sed 's/^/  menu: /'
grep -m 1 -E '^[[:space:]]*linux ' "$T/boot/grub/grub.cfg" | sed 's/^ */  boot: /'
find "$T/boot/efi" -type f -printf '  esp: %P %s\n' | sort
# The umask quirk (the header).
for f in etc/hostname etc/hosts etc/default/keyboard etc/fstab etc/default/grub boot/grub boot/grub/grub.cfg etc/systemd/system/janus.service.d; do
    [[ ! -e $T/$f ]] || stat -c "  mode: %a %U:%G /$f" "$T/$f"
done
in_target id "$USERNAME" | sed 's/^/  /'
if command -v efibootmgr >/dev/null; then efibootmgr | sed 's/^/  firmware: /' || true; fi
df -h "$T" "$T/boot/efi"

step "unmounting"
sync
rm -f "${W:?}/tester-password"
teardown || bad+=("unmounting: something still held $W")
rmdir "$W" || bad+=("$W is still there")
trap - EXIT
((${#bad[@]} == 0)) || die "${#bad[@]} checks failed: $(printf '%s; ' "${bad[@]}")"
echo BKO-VITRUVIAN-INSTALL-OK
