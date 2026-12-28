#!/bin/bash
# Install MiniOS 6.0.5 (Debian 13) in native mode on a real machine from
# another running Linux (the BackOtter rescue stick), with MiniOS's own
# installer, for BackShot1 (docs/design/minios-native.md, section 8).  As
# root, on the rescue:
#
#   minios-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       minios-trixie-xfce-standard-amd64-6.0.5.iso; its sha256 is
#             checked here
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login) and ssh_host_ed25519_key{,.pub} (the fixed host key).  No
#             disk passphrase: native mode has no encryption
#
# It needs UEFI and a network (Debian's and MiniOS's package servers, http).
#
# How it installs.  "minios-deploy install DISK --mode native", the command
# line of MiniOS's installer, runs unchanged from the ISO's own live system.
# A MiniOS live session is a stack of read-only modules (.sb) under a writable
# layer, and has under /run/initramfs/memory:
#   data      the medium, mounted from a disk's device
#   bundles   each module, mounted
#   changes   the writable layer
# This script makes the same tree in a tmpfs, chroots into the stack, and gives
# the installer mount and PID namespaces of its own, because systemd's udevadm
# doesn't wait for udev in a plain chroot.  The installer refuses a medium on a
# loop device, so the ISO's loop device is under a read-only device-mapper one.
# The installer copies the modules, never this running tree: what is changed in
# the tree (resolv.conf, the cache's hook) doesn't reach the disk.
#
# The packages.  The installer downloads GRUB's tools (grub-common,
# efibootmgr) after it has erased the disk.  If that fails it goes on with a
# simpler boot set-up ("V2" in the design) and exits 0.  So this script has the
# installer's own function download them BEFORE the erase, and an apt hook in
# the live tree puts them in the target's cache when the installer asks.  A
# result without GRUB's tools fails.
#
# The installer's other checks (the medium, its own overlay of the modules, the
# kernel, the package servers) also run before the erase: "minios-deploy install
# --dry-run", which writes nothing, and the function for the servers, which a dry
# run skips.  The installer asks the servers again after the erase, so a network
# that fails just then still leaves an erased disk: run this script again.
#
# The disk: GPT; p1 the ESP, 100 MiB, FAT32, /boot/efi; p2 ext4, /, to 1 MiB
# before the end; no swap.  The loader is MiniOS's signed shim and GRUB at
# EFI/boot only, with no firmware boot entry: Secure Boot may be on or off.
#
# What differs from a person's install:
#   - The disk is taken apart (LVM, LUKS, swap) and wiped first.
#   - The live system never ran: its services, live-config and its user are
#     missing.  The kernel that runs the install is the rescue's.
#   - Then, for BackShot1 only: root's authorized_keys, a drop-in for sshd
#     (the installer's own block says "PermitRootLogin no"), the fixed host
#     key, and a random password for the user tester, kept in
#     /root/tester-password (mode 600) and printed nowhere.
#
# Prints BKO-MINIOS-INSTALL-OK at the end, if every check of the result held.

set -euo pipefail
umask 022
USAGE="usage: minios-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_NAME=minios-trixie-xfce-standard-amd64-6.0.5.iso
ISO_SHA256=2758b1c735f8e101334fe557e8392078631b27e472ca0767e542db781ef4180a
KVER=6.12.121+deb13-amd64
MODULES="00-core-amd64 01-kernel-$KVER 02-firmware-amd64 03-gui-base-amd64 04-xfce-desktop-amd64 05-firefox-amd64"      # bottom to top
# What the installer stages for UEFI and ext4 (native_package_requirements).
PACKAGES="grub-common efibootmgr e2fsprogs dosfstools"
USERNAME=tester
W=/run/bko-minios
DM=bko-minios-iso
CACHE=/var/tmp/bko-apt          # in the live tree
MOUNTINFO=/proc/self/mountinfo

die() { echo "minios-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# --- What the installer makes, as functions (the unit tests run them) --------------------

# table_text DISK_BYTES: the partitions, "NUMBER START SIZE TYPE" in 512-byte
# sectors, to compare with.
table_text() {
    printf '1 2048 204800 c12a7328-f81f-11d2-ba4b-00a0c93ec93b\n'
    printf '2 206848 %s 0fc63daf-8483-4772-8e79-3d69d8477de4\n' $((($1 / 1048576 - 1 - 101) * 2048))
}

# sfdisk_table: "sfdisk -d"'s output on stdin as table_text writes it.
sfdisk_table() {
    tr 'A-F' 'a-f' | sed -nE 's/^\/dev\/[^ ]*[^0-9]([0-9]+) : start= *([0-9]+), size= *([0-9]+), type=([0-9a-f-]+).*/\1 \2 \3 \4/p'
}

# fstab_text ROOT_UUID ESP_UUID: the installer's fstab.
fstab_text() {
    printf 'UUID=%s / ext4 defaults,noatime 0 1\n' "$1"
    printf 'UUID=%s /boot/efi vfat umask=0077 0 2\n' "$2"
    printf 'tmpfs /tmp tmpfs defaults,nosuid,nodev 0 0\n'
}

# part_prefix DISK: "p" after a digit (nvme0n1p1), else nothing (sda1).
part_prefix() { case $1 in *[0-9]) echo p ;; *) echo "" ;; esac; }

# grub_starts FILE KVER ROOT_UUID: grub.cfg's first entry has that kernel and
# root.  Whole words are compared, not patterns: KVER has a "+".
grub_starts() {
    awk -v k="/boot/vmlinuz-$2" -v r="root=UUID=$3" '
        $1 == "menuentry" { e++ }
        e == 1 && $1 == "linux" { for (i = 3; i <= NF; i++) have[$i] = 1; ok = $2 == k && have[r] }
        END { exit !ok }' "$1"
}

# fell_back LOG: the installer's log says that it went on without GRUB's tools.
fell_back() { grep -qaE 'offline bootloader|[Oo]ffline UEFI fallback|bootloader fallback' "$1"; }

# sshd_text: BackShot1's drop-in.  sshd takes the first value it reads, and the
# installer's block in sshd_config says "PermitRootLogin no" before the
# Include; only a Match block wins over it.
sshd_text() {
    printf '# BackShot1 (minios-bootstrap.sh): root by key only\n'
    printf 'Match User root\n    PermitRootLogin prohibit-password\n    PasswordAuthentication no\n'
}

# hook_text: the apt hook's script.  The installer makes the target's empty apt
# directories, then runs "apt-get update": this fills them first.  It never
# fails; what is missing is downloaded, and the result is checked.
hook_text() {
    cat <<SH
#!/bin/sh
for a in /mnt/install/*/var/cache/apt/archives; do
    [ -d "\$a" ] || continue
    cp $CACHE/var/cache/apt/archives/*.deb "\$a/" &&
        cp -p $CACHE/var/lib/apt/lists/*_* "\${a%/cache/apt/archives}/lib/apt/lists/" &&
        echo "bko: the packages downloaded before the erase are in the target's cache"
done
exit 0
SH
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

# check_namespaces: the installer's programs see no chroot, and "udevadm settle"
# waits for udev (the header).  Each answer must come from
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
        die "systemd still sees a chroot in the live root's namespaces, or can't tell: the installer wouldn't wait for udev (${out//$'\n'/; })"
    for try in 1 2; do
        t0=$(date +%s) rc=0
        out=$(session /bin/sh -c 'echo in-session; udevadm settle --timeout=10; exit $?' 2>&1) || rc=$?
        [[ $out == in-session* ]] || die "the live root's namespaces don't start: ${out:-no output}"
        out=${out#in-session} out=${out#$'\n'}
        echo "udevadm settle in the live root: exit $rc after $(($(date +%s) - t0)) s${out:+: $out}"
        if [[ $out == *chroot* ]]; then die "udevadm still sees a chroot: the installer wouldn't wait for udev"; fi
        [[ $rc -ne 0 ]] || return 0
        [[ $try -eq 2 ]] || sleep 2
    done
    die "udevadm settle fails in the live root's namespaces: the installer couldn't wait for udev"
}

# --- Arguments --------------------------------------------------------------------------
[[ $# -eq 4 ]] || die "$USAGE"
SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
[[ $EUID -eq 0 ]] || die "run it as root"
# Under BIOS the installer would make another system (grub-pc).
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
[[ $(cat /sys/firmware/efi/fw_platform_size 2>/dev/null || echo 64) == 64 ]] || die "the firmware isn't 64-bit"
[[ -s $ISO ]] || die "no $ISO"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot losetup dmsetup sfdisk awk cmp tac paste base64; do
    command -v $t >/dev/null || die "this system has no $t"
done
for m in squashfs overlay iso9660; do grep -qw $m /proc/filesystems || modprobe $m 2>/dev/null || true; done

step "checking $(basename "$ISO")"
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256 ($ISO_NAME)"

find_disk
refuse_disk
lss=$(blockdev --getss "$DISK") || die "blockdev can't tell $DISK's sector size"
[[ $lss == 512 ]] || die "$DISK has $lss-byte sectors: this script's checks are for 512"
BYTES=$(blockdev --getsize64 "$DISK") || die "blockdev can't tell $DISK's size"
PFX=$(part_prefix "$DISK")
ESP=$DISK${PFX}1 ROOTP=$DISK${PFX}2

# --- The live session's tree, in a private tmpfs ----------------------------------------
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
    echo "minios-bootstrap: $W is busy; unmounted lazily" >&2
    umount -R -l "$W" || true
    return 1
}
# drop_iso: the ISO's device gone, once nothing is mounted from it.  Its loop
# device goes with it (below).
drop_iso() { [[ ! -e /dev/mapper/$DM ]] || dmsetup remove --retry "$DM"; }
cleanup() {
    # A reader of our output that is gone must not stop this half-way.
    trap '' PIPE
    set +e
    teardown
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "minios-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
        drop_iso || echo "minios-bootstrap: /dev/mapper/$DM still holds the ISO: dmsetup remove $DM" >&2
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
[[ ! -e /dev/mapper/$DM ]] || die "/dev/mapper/$DM is there: another run, or a failed one (dmsetup remove $DM)"
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=3G,mode=0700 bko-minios "$W"
mount --make-private "$W"
M=$W/memory L=$W/live T=$W/target
mkdir -p "$M"/{data,bundles,changes/tmp} "$W"/{upper,work} "$L" "$T"
LOOP=$(losetup --find --show --read-only "$ISO") || die "no loop device for $ISO"
dmsetup create "$DM" --readonly --table "0 $(blockdev --getsz "$LOOP") linear $LOOP 0" ||
    { losetup -d "$LOOP"; die "no device-mapper device for $ISO"; }
# In use, so it only goes when $DM does, even after a run that was killed.
losetup -d "$LOOP"
udevadm settle
mount -t iso9660 -o ro "/dev/mapper/$DM" "$M/data"
LOWER='' BUNDLES=()
for m in $MODULES; do
    [[ -s $M/data/minios/$m.sb ]] || die "$ISO has no minios/$m.sb"
    mkdir "$M/bundles/$m.sb"
    mount -t squashfs -o loop,ro "$M/data/minios/$m.sb" "$M/bundles/$m.sb"
    LOWER=$m.sb${LOWER:+:$LOWER} BUNDLES+=("/run/initramfs/memory/bundles/$m.sb")
done
# From their own directory: a mount option has at most 256 characters.
(cd "$M/bundles" && mount -t overlay overlay -o "lowerdir=$LOWER,upperdir=$W/upper,workdir=$W/work" "$L")
grep -qx 'VERSION="6.0.5"' "$L/etc/minios-release" || die "the ISO's live root isn't MiniOS 6.0.5"
[[ -d $L/usr/lib/modules/$KVER ]] || die "the image has no kernel $KVER"
# The modules have none of these; the live system's start makes them.
mkdir -p "$L"/{dev,proc,sys,run,tmp,mnt}
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
mkdir -p "$L/run/initramfs/memory"
mount --rbind "$M" "$L/run/initramfs/memory"
rm -f "$L/etc/resolv.conf"
cat /etc/resolv.conf >"$L/etc/resolv.conf"
ENV=(PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root USER=root LOGNAME=root SHELL=/bin/sh LANG=C.UTF-8)
live() { chroot "$L" /usr/bin/env -i "${ENV[@]}" "$@"; }
# session CMD...: CMD in its own PID namespace, with its own mounts.
session() { live /usr/bin/unshare --mount --pid --fork --kill-child --mount-proc "$@"; }
for t in minios-deploy minios-dpkg-state python3 unshare apt-get tar parted partprobe wipefs mkfs.ext4 mkfs.fat udevadm systemd-detect-virt; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done
# As the live system's start does: one package list for the whole stack.
live minios-dpkg-state compose /var/lib/dpkg/status "${BUNDLES[@]}" || die "the live root's package list couldn't be made"
echo "image: $(tr '\n' ' ' <"$L/etc/minios-release")kernel $KVER"

step "before the erase: the namespaces, the installer's plan and dry run, the packages"
check_namespaces
OPTIONS=(--mode native --placement erase_all --filesystem ext4)
ARGS=(install "$DISK" "${OPTIONS[@]}" --download-packages --yes --hostname "$HOST" --username "$USERNAME" --enable-services ssh)
session minios-deploy plan "$DISK" "${OPTIONS[@]}" </dev/null | sed 's/^/    plan: /' || die "the installer refuses $DISK (above)"
session minios-deploy "${ARGS[@]}" --dry-run </dev/null 2>&1 | sed 's/^/    dry run: /' || die "the installer's dry run fails (above); nothing was erased"
# shellcheck disable=SC2086  # one word each
session python3 -I -c 'import sys
sys.path.insert(0, "/usr/lib/minios-installer")
from native_deploy import _check_native_download
from package_preflight import prepare_package_cache
_check_native_download(sys.argv[2:], "/", print)
prepare_package_cache(sys.argv[2:], sys.argv[1])' "$CACHE" $PACKAGES </dev/null >"$W/apt.log" 2>&1 ||
    { tail -n 20 "$W/apt.log" | sed 's/^/    apt: /'; die "the packages couldn't be downloaded; nothing was erased"; }
for p in $PACKAGES; do
    compgen -G "$L$CACHE/var/cache/apt/archives/${p}_*.deb" >/dev/null || die "apt downloaded no $p; nothing was erased"
done
echo "downloaded: $(find "$L$CACHE/var/cache/apt/archives" -name '*.deb' | wc -l) packages"
hook_text >"$L/usr/local/sbin/bko-apt-cache"
chmod 755 "$L/usr/local/sbin/bko-apt-cache"
echo 'APT::Update::Pre-Invoke { "/usr/local/sbin/bko-apt-cache"; };' >"$L/etc/apt/apt.conf.d/99bko-cache"

# --- The disk ---------------------------------------------------------------------------
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
erase_disk

# --- The installer ----------------------------------------------------------------------
step "MiniOS's installer"
echo "running: minios-deploy ${ARGS[*]}"
same_disk
not_in_use
t0=$SECONDS rc=0
session minios-deploy "${ARGS[@]}" </dev/null >"$W/installer.log" 2>&1 || rc=$?
# Without the copy's and dpkg's progress lines.
tr '\r' '\n' <"$W/installer.log" | grep -avE '^P: .*[0-9]+%.*MiB|Reading database' | sed 's/^/    installer: /' || true
[[ $rc -eq 0 ]] || die "the installer failed with $rc (above)"
echo "the installer took $((SECONDS - t0)) s"
! fell_back "$W/installer.log" || die "the installer went on without GRUB's packages: that is another system than the one we test"
grep -qa '^bko: the packages downloaded' "$W/installer.log" || echo "note: the installer didn't use the packages downloaded before the erase"

# --- The result -------------------------------------------------------------------------
step "checking what the installer made"
udevadm settle
mount -t ext4 "$ROOTP" "$T"
mount -t vfat -o umask=0077 "$ESP" "$T/boot/efi"
mount --bind /dev "$T/dev"
mount -t proc proc "$T/proc"
mount -t tmpfs -o mode=0755 run "$T/run"
bad=()
expect() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; bad+=("$1"); fi; }
in_target() { chroot "$T" /usr/bin/env -i "${ENV[@]}" "$@"; }
installed() { [[ $(in_target dpkg-query -W -f '${db:Status-Status}' "$1" 2>/dev/null) == installed ]]; }
absent() { ! installed "$1"; }
nothing() { [[ -z $("$@" 2>&1) ]]; }
ROOT_UUID=$(blkid -p -s UUID -o value "$ROOTP") ESP_UUID=$(blkid -p -s UUID -o value "$ESP")
G=$T/boot/efi/EFI
expect "the partitions, to the sector" test "$(sfdisk -d "$DISK" | sfdisk_table)" = "$(table_text "$BYTES")"
expect "fstab, to the byte" cmp -s "$T/etc/fstab" <(fstab_text "$ROOT_UUID" "$ESP_UUID")
expect "native mode's mark" test -e "$T/var/lib/minios-native-dracut/enabled"
expect "the kernel and its initrd" test -s "$T/boot/vmlinuz-$KVER" -a -s "$T/boot/initrd.img-$KVER"
expect "grub.cfg's first entry starts $KVER from this root" grub_starts "$T/boot/grub/grub.cfg" "$KVER" "$ROOT_UUID"
expect "GRUB's tools (the design's V1)" test -x "$T/usr/sbin/grub-mkconfig"
for f in bootx64.efi grubx64.efi; do
    expect "EFI/boot/$f is the ISO's" cmp -s "$M/data/minios/boot/EFI/boot/$f" "$G/boot/$f"
done
expect "EFI/boot/grub.cfg names this root" grep -qF "$ROOT_UUID" "$G/boot/grub.cfg"
for p in grub-common efibootmgr dracut-core minios-native-dracut openssh-server avahi-daemon network-manager \
    firmware-iwlwifi firmware-realtek firmware-intel-graphics firmware-amd-graphics firmware-sof-signed; do
    expect "the package $p" installed $p
done
for p in grub-pc live-boot live-config minios-installer user-setup; do expect "no package $p" absent $p; done
expect "dpkg --audit is clean" nothing in_target dpkg --audit
expect "the host name $HOST" test "$(cat "$T/etc/hostname")" = "$HOST"
expect "the user $USERNAME, in sudo" grep -qw sudo <<<"$(in_target id -nG "$USERNAME" 2>&1)"
expect "root has no password" awk -F: '$1 == "root" && $2 ~ /^[*!]/ { a = 1 } END { exit !a }' "$T/etc/shadow"

# --- BackShot1's own ----------------------------------------------------------------------
step "for BackShot1: root by key only, the fixed host key, tester's password"
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
sshd_text >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
# Lower-case letters and digits, so that anyone can type it.
(
    umask 077
    pw=$(head -c 96 /dev/urandom | base64 -w0 | tr -dc 'a-z0-9')
    printf '%s\n' "${pw:0:20}" >"$T/root/tester-password"
)
[[ $(wc -c <"$T/root/tester-password") -eq 21 ]] || die "a short password came out of /dev/urandom; run again"
{ printf '%s:' "$USERNAME"; cat "$T/root/tester-password"; } | in_target chpasswd || die "$USERNAME's password couldn't be set"
in_target systemctl enable ssh.service 2>&1 | sed 's/^/  /' || die "ssh.service couldn't be enabled"
mkdir -p "$T/run/sshd"
in_target /usr/sbin/sshd -t || die "sshd refuses its configuration"
in_target /usr/sbin/sshd -T -C user=root,host=localhost,addr=127.0.0.1 >"$W/sshd-root.txt" || die "sshd -T failed"
expect "sshd lets root in by key only" \
    sh -c 'grep -qixE "permitrootlogin (prohibit-password|without-password)" "$1" && grep -qix "passwordauthentication no" "$1"' sh "$W/sshd-root.txt"
for u in ssh.service avahi-daemon.service NetworkManager.service; do
    expect "$u is enabled" test "$(in_target systemctl is-enabled "$u" 2>/dev/null || true)" = enabled
done

step "facts"
lsblk -o NAME,START,SIZE,FSTYPE,LABEL,PARTLABEL,UUID "$DISK"
grep -m 1 -E '^[[:space:]]*linux[[:space:]]' "$T/boot/grub/grub.cfg" | sed 's/^[[:space:]]*/  boot: /' || true
find "$T/boot/efi" -type f -printf '  esp: %P %s\n' | sort
if command -v efibootmgr >/dev/null; then efibootmgr | sed 's/^/  firmware: /' || true; fi
df -h "$T" "$T/boot/efi"

step "unmounting"
sync
teardown || bad+=("unmounting: something still held $W")
rmdir "$W" || bad+=("$W is still there")
drop_iso || bad+=("the ISO's devices are still there")
trap - EXIT
((${#bad[@]} == 0)) || die "${#bad[@]} checks failed: $(printf '%s; ' "${bad[@]}")"
echo BKO-MINIOS-INSTALL-OK
