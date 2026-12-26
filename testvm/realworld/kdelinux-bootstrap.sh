#!/usr/bin/env bash
# Install KDE Linux on a real machine from the BackOtter rescue stick, for
# BackShot1's KDE Linux run on the A100 (docs/design/kde-linux.md,
# "BackShot1", K10 and K11): testvm/kdelinux/install.sh, KDE Linux's own
# Calamares steps replayed, as the kdelinux and kdelinux-luks guests are
# built (make-kdelinux.sh), installs the older of the two pinned builds (V1,
# testvm/kdelinux/pins.sh) with BackShot1's keys; the newer (V2) comes later
# by systemd-sysupdate on the installed system, as a real update does
# (testvm/kdelinux/steps.sh, below).  As root, on the stick, over SSH:
#
#   kdelinux-bootstrap.sh [--luks [--unlock-from LABEL]] [--image FILE] [--serial-console] SERIAL SET_DIR KEYS_DIR HOSTNAME
#
#   SERIAL     the one disk to ERASE, by serial number (lsblk -dno SERIAL;
#              the A100's Samsung PM9C1a: S7XMNF0Y787118).  Refused: no disk
#              or more than one with it, a USB disk, a disk anything of which
#              (a partition, a LUKS or LVM volume on it) is mounted or used
#              as swap, a disk without 512-byte sectors or under 40 GiB;
#              and any of that it can't tell (lsblk or /proc failing).
#              Nothing is written before those checks pass; then only that
#              disk (its open LUKS mappings closed, its LVM groups
#              deactivated, its signatures wiped, install.sh's partitions).
#   SET_DIR    a mirror of KDE Linux's sysupdate set, as Chopin's
#              /bkoscratch/rebuild-inputs/kdelinux/sysupdate (make-kdelinux.sh):
#              SHA256SUMS and SHA256SUMS.gpg (upstream's, signed), and V1's
#              kde-linux_V1_root-x86-64.erofs unless --image.  SHA256SUMS
#              must list V1's and V2's .efi and .erofs with the pinned SHA-256s
#              (and the .caibx, if it lists them); install.sh checks the
#              signature (with the image's own keyring) and V1's erofs's
#              bytes against it.  On the A100: /mnt/bs1-backup/iso/kdelinux/
#              sysupdate on the drive (a100.conf's BACKUP_LABEL: bs1-a100, the
#              ext4 partition 4 of the A100's own rescue stick, since
#              2026-12-13; *check* its room), or anywhere else (the backup
#              repository is a network one: nothing here needs the drive).
#   KEYS_DIR   BackShot1's keys/: authorized_keys (root's login; root's
#              password stays locked), ssh_host_ed25519_key{,.pub} (the fixed
#              host key) and, with --luks, disk-passphrase (printf '%s', no
#              final newline, printable ASCII: it is typed at Plymouth's
#              prompt until bs1-adopt's family U unlocks from the drive, or
#              never, with --unlock-from)
#   HOSTNAME   the installed system's host name (BackShot1's: a100)
#   --luks     the installer's "Encrypt system": the root partition LUKS2
#              (install.sh's parameters), its passphrase KEYS_DIR/
#              disk-passphrase's bytes, given to cryptsetup as a key file:
#              never printed, logged, copied or on a command line
#   --unlock-from LABEL  (with --luks) V1's first boot opens the root with
#              the key file /backshot1/keys/disk-passphrase on the drive with
#              that file system label (the A100's: bs1-a100), which must stay
#              plugged in: nothing is typed.  Refused before anything is
#              erased: a label with other characters than A-Za-z0-9._- , one
#              no device or more than one has, a device that isn't a disk's
#              partition (or a whole disk), or is on the disk to erase, no key
#              file there or one that isn't KEYS_DIR/disk-passphrase's bytes.
#              After install.sh, a one-off global UKI addon on the ESP,
#              loader/addons/bs1-firstboot.addon.efi, built with the image's
#              own ukify, has family U's command line (bs1-luks, lk_u_args'
#              name form; no secret in it: a path and a label); bs1-adopt
#              removes it once its own addon is there.  Without the drive,
#              Plymouth asks after 30 s.  Without the option no addon, and the
#              first boot asks
#   --image FILE  V1's erofs from FILE (a file or a read-only disk: the
#              rehearsal's), SET_DIR then for the sums only; it must be V1
#   --serial-console  a global UKI addon, loader/addons/bko-console.addon.efi,
#              with console=ttyS0,115200n8 (install.sh --console serial):
#              the rehearsal's console logs.  Plymouth still asks for the
#              passphrase on the screen.  Without it (the A100) no addon
#
# What install.sh makes (docs/design/kde-linux.md, "How they are built"):
# GPT, the ESP (4098 MiB vfat, no label: systemd-boot, V1's UKI
# kde-linux_V1+3.efi, at /boot by gpt-auto's automount) and "KDELinux"
# (root-x86-64; with --luks LUKS2, opened as root by gpt-auto from no
# crypttab): btrfs with simple quotas, @system (/), @system/etc, the image
# file kde-linux_V1.erofs at the top level (/system); bootctl's NVRAM entry
# "Linux Boot Manager" (made first in BootOrder here if it isn't).  Then
# install.sh --guest's own steps: the host name, root's authorized_keys,
# the fixed host key, sshd pulled in by a multi-user.target drop-in,
# /etc/plasma-setup-done (no wizard: steps.sh makes the user).  This script
# then opens the disk read-only (the LUKS volume with the key file, as
# bko-kdl-check) and checks what it wrote; prints BKO-KDELINUX-INSTALL-OK.
# Its log is /var/log/bko-kdelinux-bootstrap.log on the stick.
#
# Secure Boot must be off (family U's addon is unsigned): checked from the
# SecureBoot EFI variable, refused if on.  The stick boots either way.
#
# After it, on the A100 (K11; docs/design/kde-linux.md, "The A100
# runbook", has the commands).  With --unlock-from nothing is typed (not
# yet run on real hardware, 2026-12-14).  Without it the passphrase is
# typed once, at V1's first boot (Plymouth, on the A100's keyboard, US
# layout, within about 2 minutes, issue #303: it failed twice on the A100).
# BackShot1's adopt comes right after that boot, and every later one opens
# from the drive (family U).  STEPS is steps.sh
# (beside this script on the drive, or testvm/kdelinux/steps.sh), run over
# SSH as root with the BackShot1 key (ssh root@a100 bash -s -- STEP ARGS
# <STEPS), or from the drive mounted on the installed system:
#   1. reboot into the disk (its NVRAM entry): V1's first boot, counted,
#      opened from the drive (or the passphrase typed); it blesses itself
#      once the display manager is up (~10 s)
#   2. STEPS first-boot --keep-target --by kdelinux-bootstrap V1 (the
#      graphical target stays the default; with --password-hash HASH,
#      tester's password), STEPS user-files V1, STEPS transfers
#   3. BackShot1's stage and adopt (bs1-adopt: family U, the global addon;
#      its /etc changes in V1's layer, which the update copies into V2's)
#   4. reboot (V1 again, blessed; nothing typed from here on: UNLOCK=drive),
#      STEPS update SOURCE: V2 from SET_DIR (the drive mounted: a
#      directory) or an http(s) URL serving it
#   5. reboot: V2, the default: STEPS version V2, STEPS user-files V2,
#      STEPS oneshot V1
#   6. reboot: V1, once: STEPS user-files V1 (V1's /etc layer again)
#   7. reboot: V2 again, the default; then BackShot1's backup and restore
# kdelinux-bootstrap-qemu.sh rehearses all of it, and BackShot1 after.

set -euo pipefail
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
MIN_GIB=40
SECUREBOOT=/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c
LOG=/var/log/bko-kdelinux-bootstrap.log
PROC=/proc     # (the tests' fake one)
CHECK_MAP=bko-kdl-check
RUN=/run       # (and its work directories for --unlock-from)
# --unlock-from: the key file's path on the drive (BackShot1's, bs1-luks's
# LK_PATH there), the one-off addon on the ESP (bs1-luks's LK_U_FIRST_REL,
# which bs1-adopt removes) and the image's addon stub.
DRIVE_KEY=/backshot1/keys/disk-passphrase
FIRST_REL=loader/addons/bs1-firstboot.addon.efi
ADDON_STUB=/usr/lib/systemd/boot/efi/addonx64.efi.stub
UNLOCK=""

die() { echo "kdelinux-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# lib NAME: NAME beside this script (backshot1/kdelinux/ on the drive), else
# in the checkout's testvm/kdelinux/.
lib() {
    local f
    for f in "$HERE/$1" "$HERE/../kdelinux/$1"; do
        [[ -s $f ]] && { echo "$f"; return 0; }
    done
    die "no $1 beside $0 or in ../kdelinux"
}

# The disk checks below fail closed: a command they rely on that fails, or
# answers nothing for a disk that is there, stops the script before anything
# is erased.  They run in command substitutions, where bash clears errexit
# and a die ends only that subshell, so every caller tests their status
# ("|| exit 1"), and none reads them through a process substitution (whose
# status is lost).  lsblk's options: -r (raw) never with -l, -P, -J or -T
# (util-linux refuses the pair; test_kdelinux_bootstrap checks each string).

# disks_with SERIAL: every whole disk whose serial is SERIAL, a line each.
# Dies if lsblk can't list the disks or tell one's serial (that one could be
# a second disk with SERIAL).
disks_with() {
    local all d s
    all=$(lsblk -dnpo NAME,TYPE) || die "lsblk can't list the disks (lsblk -dnpo NAME,TYPE failed)"
    while read -r d; do
        [[ -n $d ]] || continue
        s=$(lsblk -dno SERIAL "$d") || die "lsblk can't tell $d's serial (lsblk -dno SERIAL $d failed)"
        s=${s%"${s##*[![:space:]]}"}    # (trailing blanks: lsblk pads)
        [[ $s != "$1" ]] || echo "$d"
    done < <(awk '$2 == "disk" { print $1 }' <<<"$all")
}

# in_use DISK: what of DISK's tree (its partitions and what is stacked on
# them: LUKS, LVM) is mounted, in this or any process's mount namespace, or
# is swap, a line each; nothing if none.  By device number and by name (a
# btrfs mount's st_dev is no block device's), and as lsblk sees it.  Dies
# (exit 1, its caller must check) if lsblk can't list DISK's tree, lists
# no DISK first or a device without its number, or if this process's
# mountinfo or the swaps can't be read.
in_use() {
    local tree dev mm mp names=() mms=() hits=() p ns seen=" " mounts swaps
    tree=$(lsblk -rnpo NAME,MAJ:MIN,MOUNTPOINT "$1") || die "lsblk can't list $1's tree (lsblk -rnpo NAME,MAJ:MIN,MOUNTPOINT $1 failed)"
    while read -r dev mm mp; do
        [[ -n $dev ]] || continue
        [[ $mm =~ ^[0-9]+:[0-9]+$ ]] || die "lsblk gives $dev no device number (\"$mm\"): what of $1 is in use can't be told"
        names+=("$dev" "$(readlink -f "$dev")")
        mms+=("$mm")
        case $mp in
            "") ;;
            "[SWAP]") hits+=("$dev is swap") ;;
            *) hits+=("$dev mounted at $mp") ;;
        esac
    done <<<"$tree"
    [[ ${names[0]:-} == "$1" ]] || die "lsblk lists ${names[0]:-nothing} first, not $1: what of $1 is in use can't be told"
    [[ -r $PROC/self/mountinfo && -r $PROC/swaps ]] || die "no $PROC/self/mountinfo or $PROC/swaps: what of $1 is in use can't be told"
    # One process's mountinfo per mount namespace (this one's first, which
    # must be read; another process may be gone or not ours to read).
    mounts=$(for p in "$PROC/self" "$PROC"/[0-9]*; do
        ns=$(readlink "$p/ns/mnt" 2>/dev/null) || { [[ $p != "$PROC/self" ]] || exit 1; continue; }
        [[ $seen != *" $ns "* ]] || continue
        seen+="$ns "
        awk -v names="${names[*]}" -v mms="${mms[*]}" '
            BEGIN { n = split(names, a, " "); for (i = 1; i <= n; i++) N[a[i]] = 1
                    n = split(mms, b, " "); for (i = 1; i <= n; i++) M[b[i]] = 1 }
            { for (i = 7; i <= NF; i++) if ($i == "-") break
              if (($3 in M) || ($(i + 2) in N)) print $(i + 2) " mounted at " $5 }' "$p/mountinfo" 2>/dev/null ||
            [[ $p != "$PROC/self" ]] || exit 1
    done) || die "can't read $PROC/self's mount namespace or mountinfo: what of $1 is mounted can't be told"
    swaps=$(awk 'NR > 1 { print $1 }' "$PROC/swaps") || die "can't read $PROC/swaps"
    while read -r p; do
        [[ -n $p ]] || continue
        for dev in "${names[@]}"; do
            [[ $(readlink -f "$p") != "$dev" ]] || { hits+=("$p is swap"); break; }
        done
    done <<<"$swaps"
    { [[ -z $mounts ]] || echo "$mounts"; [[ ${#hits[@]} -eq 0 ]] || printf '%s\n' "${hits[@]}"; } | sort -u
}

# pick_disk SERIAL: the one disk to erase, printed; dies naming why not.
pick_disk() {
    local serial=$1 disks=() out d tran busy ss size
    [[ $serial =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || die "SERIAL \"$serial\" isn't a plain serial number"
    out=$(disks_with "$serial") || exit 1
    [[ -z $out ]] || mapfile -t disks <<<"$out"
    case ${#disks[@]} in
        1) d=${disks[0]} ;;
        0) die "no disk has serial $serial (lsblk -dno NAME,SERIAL: $(lsblk -dno NAME,SERIAL | paste -sd ' ' -))" ;;
        *) die "${#disks[@]} disks have serial $serial (${disks[*]}): which one is meant is ambiguous" ;;
    esac
    tran=$(lsblk -dno TRAN "$d") || die "lsblk can't tell $d's transport (lsblk -dno TRAN $d failed)"
    [[ $(tr -d '[:space:]' <<<"$tran") != usb ]] || die "$d ($serial) is a USB disk: the internal disk never is"
    busy=$(in_use "$d") || exit 1
    [[ -z $busy ]] || die "$d ($serial) is in use: $(paste -sd ';' - <<<"$busy")"
    ss=$(blockdev --getss "$d") || die "blockdev can't read $d's sector size"
    [[ $ss == 512 ]] || die "$d hasn't 512-byte logical sectors (install.sh's layout assumes them)"
    size=$(blockdev --getsize64 "$d") || die "blockdev can't read $d's size"
    [[ $size =~ ^[0-9]+$ ]] || die "blockdev gives $d no size (\"$size\")"
    (( size >= MIN_GIB << 30 )) || die "$d is under $MIN_GIB GiB: two KDE Linux versions need more"
    echo "$d"
}

# check_sums SUMS: SUMS lists every pinned .efi and .erofs with its pinned
# SHA-256, and a pinned .caibx, if it lists it, with its own.
check_sums() {
    local b got
    for b in "${!PIN[@]}"; do
        got=$(awk -v f="$b" '$2 == f || $2 == "*" f { print $1 }' "$1")
        if [[ $b == *.caibx && -z $got ]]; then continue; fi
        [[ $got == "${PIN[$b]}" ]] || die "$1 says ${got:-nothing} for $b, not the pinned ${PIN[$b]}"
    done
}

# check_key FILE: a passphrase as BackShot1 keeps it: no final newline,
# printable ASCII only (Plymouth's prompt takes it typed).
check_key() {
    [[ -s $1 ]] || die "--luks needs the passphrase in $1 (printf '%s' PASSPHRASE, no final newline)"
    [[ $(tail -c 1 "$1" | od -An -tx1 | tr -d ' \n') != 0a ]] || die "$1 ends with a newline: BackShot1's passphrase file has none (printf '%s')"
    [[ $(LC_ALL=C tr -d ' -~' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a character that isn't printable ASCII: Plymouth's prompt couldn't take it typed"
}

# check_label LABEL: a file system label the kernel's command line and
# systemd take as it is (bs1-luks's lk_drive wants the same).
check_label() {
    [[ $1 =~ ^[A-Za-z0-9._][A-Za-z0-9._-]*$ ]] || die "--unlock-from \"$1\": a file system label of A-Z a-z 0-9 . _ - only"
}

# drive_by_label LABEL: the one device whose file system has LABEL, printed;
# dies (its caller must check) if none or several have it, or blkid can't
# tell.  Every device probed now, not blkid's cache.
drive_by_label() {
    local out rc=0 devs=()
    out=$(blkid -c /dev/null -t "LABEL=$1" -o device) || rc=$?
    [[ $rc -eq 0 || $rc -eq 2 ]] || die "blkid can't tell which device has the label $1 (exit $rc)"
    [[ -n $out ]] || die "--unlock-from $1: no device has that file system label"
    mapfile -t devs <<<"$out"
    [[ ${#devs[@]} -eq 1 ]] || die "--unlock-from $1: ${#devs[@]} devices have that label (${devs[*]}): which one the first boot would take is ambiguous"
    echo "${devs[0]}"
}

# check_drive DISK: UNLOCK's drive can open the volume the install will make
# on DISK: one device, a partition or a disk (the initrd opens no LUKS or LVM
# of the drive's), not on DISK, and its DRIVE_KEY has KEY's bytes.  Read-only;
# dies before anything is erased.
check_drive() {
    local dev real type tree t mnt dir="" f why=""
    dev=$(drive_by_label "$UNLOCK") || exit 1
    real=$(readlink -f "$dev") || die "no $dev"
    tree=$(disk_tree "$1") || exit 1
    while read -r t _; do
        [[ $(readlink -f "$t") != "$real" ]] || die "--unlock-from $UNLOCK: $dev is on $1, the disk to erase"
    done <<<"$tree"
    type=$(lsblk -dno TYPE "$dev") || die "lsblk can't tell what $dev is (lsblk -dno TYPE $dev failed)"
    type=$(tr -d '[:space:]' <<<"$type")
    [[ $type == part || $type == disk ]] || die "--unlock-from $UNLOCK: $dev is a ${type:-device of no type}, not a partition or a disk: the first boot's initrd couldn't read it"
    # Where it is mounted already (KEYS_DIR's drive, usually), else here.
    mnt=$({ findmnt -nro TARGET,FSROOT -S "$dev" || true; } | awk '$2 == "/" { print $1; exit }')
    mnt=$(printf '%b' "$mnt")       # (-r writes a blank as \x20)
    if [[ -z $mnt ]]; then
        dir=$(mktemp -d "$RUN/bko-kdl-drive.XXXXXX")
        mount -o ro "$dev" "$dir" || { rmdir "$dir"; die "--unlock-from $UNLOCK: can't mount $dev"; }
        mnt=$dir
    fi
    f=${mnt%/}$DRIVE_KEY
    if [[ -L $f || ! -f $f || ! -s $f ]]; then why="no key file $DRIVE_KEY on $dev"
    elif ! cmp -s "$KEY" "$f"; then why="$DRIVE_KEY on $dev isn't $KEY, which the volume is made with: it wouldn't open it"
    fi
    [[ -z $dir ]] || { umount "$dir" && rmdir "$dir"; } || die "can't unmount $dev from $dir"
    [[ -z $why ]] || die "--unlock-from $UNLOCK: $why"
    echo "the first boot will open the root with $DRIVE_KEY on LABEL=$UNLOCK ($dev)"
}

# first_args UUID: the one-off addon's command line for the root's LUKS UUID:
# what bs1-luks's lk_u_args gives in its name form.
first_args() {
    echo "root=/dev/mapper/root rd.luks.name=$1=root rd.luks.key=$1=$DRIVE_KEY:LABEL=$UNLOCK rd.luks.options=$1=keyfile-timeout=30s"
}

# first_addon DISK IMAGE: the one-off addon on DISK's new ESP, built by the
# ukify of IMAGE (V1's erofs, whose bytes install.sh has just checked) in a
# throwaway root of its /usr: the rescue stick has no ukify.
first_addon() {
    local esp rootp u args d l out
    esp=$(part "$1" 1) rootp=$(part "$1" 2)
    u=$(cryptsetup luksUUID "$rootp") || die "cryptsetup can't read $rootp's UUID"
    [[ $u =~ ^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$ ]] || die "$rootp has no LUKS UUID (\"$u\")"
    args=$(first_args "$u")
    first_dir=$(mktemp -d "$RUN/bko-kdl-first.XXXXXX")
    d=$first_dir
    mkdir "$d/usr" "$d/proc" "$d/tmp" "$d/dev" "$d/esp"
    for l in bin sbin lib lib64; do ln -s "usr/$l" "$d/$l"; done
    mount -t erofs -o ro "$2" "$d/usr"
    mount -t tmpfs tmpfs "$d/tmp"
    mount -t proc proc "$d/proc"
    mount --bind /dev "$d/dev"
    chroot "$d" /usr/bin/ukify build --stub "$ADDON_STUB" --cmdline "$args" --output /tmp/addon.efi 2>&1 | sed 's/^/  ukify: /' ||
        die "ukify couldn't build the first boot's addon"
    grep -qaF -- "$args" "$d/tmp/addon.efi" || die "the addon ukify built hasn't the command line"
    mount -t vfat "$esp" "$d/esp"
    out=$d/esp/$FIRST_REL
    mkdir -p "${out%/*}"
    cp "$d/tmp/addon.efi" "$out"
    sync
    first_cleanup
    [[ ! -e $d ]] || die "couldn't unmount and remove $d"
    echo "wrote $FIRST_REL on $esp: $args"
}

# first_cleanup: first_addon's root unmounted and removed, by name: nothing
# here is ever removed recursively (/dev is bound in it).
first_dir=""
first_cleanup() {
    local d=$first_dir m
    [[ -n $d ]] || return 0
    for m in esp dev proc tmp usr; do umount "$d/$m" 2>/dev/null || true; done
    rm -f "$d/bin" "$d/sbin" "$d/lib" "$d/lib64"
    rmdir "$d/esp" "$d/dev" "$d/proc" "$d/tmp" "$d/usr" "$d" 2>/dev/null || true
    first_dir=""
}

# secure_boot: whether efivarfs's SecureBoot variable, $SECUREBOOT, says
# on: its value, the byte after the four of attributes, is 1.  No
# variable: off; 0: off.  Fails closed: a variable that is there but can't
# be read, isn't four bytes of attributes and one of value, or holds
# anything else dies rather than passing for off.  od
# reads the whole variable, no -j or -N: the rescue's od (Ubuntu 26.10's
# uutils 0.12) fails "cannot skip past end of combined input" on an
# efivarfs file it is asked to skip in, where GNU od reads it.
secure_boot() {
    local out b=() x v=$SECUREBOOT
    [[ -e $v || -L $v ]] || return 1
    out=$(od -An -t u1 -v "$v" 2>&1) || die "can't read $v (${out//$'\n'/ }): whether Secure Boot is on can't be told"
    read -r -d '' -a b <<<"$out" || true
    for x in ${b[@]+"${b[@]}"}; do
        [[ $x =~ ^[0-9]+$ ]] || die "can't read $v (od said: ${out//$'\n'/ }): whether Secure Boot is on can't be told"
    done
    (( ${#b[@]} == 5 )) || die "can't read $v: ${#b[@]} bytes, not four of attributes and one of value, so whether Secure Boot is on can't be told"
    case ${b[4]} in
        1) return 0 ;;
        0) return 1 ;;
        *) die "$v's value is ${b[4]}, not 0 or 1: whether Secure Boot is on can't be told" ;;
    esac
}

# part DISK N: DISK's Nth partition's name.
part() { case $1 in *[0-9]) echo "${1}p$2" ;; *) echo "$1$2" ;; esac; }

# release DISK: what is open on DISK (but not mounted: pick_disk refused
# that) let go: LUKS mappings closed, LVM groups deactivated; then its
# partitions' signatures wiped (install.sh wipes the disk's own).  Dies,
# before wiping, if lsblk can't list DISK's tree (it would look empty).
release() {
    local m vg tree left
    tree=$(disk_tree "$1") || exit 1
    # Deepest first: lsblk lists a device before what is stacked on it.
    for m in $(tac <<<"$tree" | awk '$2 == "crypt" { print $1 }'); do
        cryptsetup close "$m"
    done
    for vg in $(awk '$2 == "part" { print $1 }' <<<"$tree" | { xargs -r pvs --noheadings -o vg_name 2>/dev/null || true; } | sort -u); do
        vgchange -an "$vg"
    done
    tree=$(disk_tree "$1") || exit 1
    left=$(awk '$2 != "disk" && $2 != "part" { print $1 " (" $2 ")" }' <<<"$tree")
    [[ -z $left ]] || die "still stacked on $1, not touched: $(paste -sd ' ' - <<<"$left")"
    awk '$2 == "part" { print $1 }' <<<"$tree" | xargs -r wipefs -a -q
    udevadm settle
}

# disk_tree DISK: lsblk's NAME TYPE lines for DISK and what is on it, DISK
# first; dies (its caller must check: errexit, or "|| exit 1") if lsblk
# fails or doesn't list DISK as a disk first.
disk_tree() {
    local tree
    tree=$(lsblk -rnpo NAME,TYPE "$1") || die "lsblk can't list $1's tree (lsblk -rnpo NAME,TYPE $1 failed)"
    [[ ${tree%%$'\n'*} == "$1 disk" ]] || die "lsblk lists \"${tree%%$'\n'*}\" first, not the disk $1: its tree can't be told"
    echo "$tree"
}

chk_dir=""
chk_mapped=""
check_cleanup() {
    if [[ -n $chk_dir ]]; then
        umount "$chk_dir/esp" 2>/dev/null || true
        umount "$chk_dir/top" 2>/dev/null || true
        rmdir "$chk_dir/esp" "$chk_dir/top" "$chk_dir" 2>/dev/null || true
    fi
    [[ -z $chk_mapped ]] || cryptsetup close "$CHECK_MAP" 2>/dev/null || true
    chk_dir="" chk_mapped=""
    first_cleanup
}

# image_version FILE: the IMAGE_VERSION of the erofs FILE (mounted
# read-only a moment).
image_version() {
    local d v=""
    d=$(mktemp -d /run/bko-kdl-image.XXXXXX)
    if mount -t erofs -o ro "$1" "$d" 2>/dev/null; then
        v=$(sed -n 's/^IMAGE_VERSION=//p' "$d/usr/lib/os-release" | tr -d '"')
        umount "$d"
    fi
    rmdir "$d"
    echo "$v"
}

# check_installed DISK: what install.sh wrote, read-only.
check_installed() {
    local esp rootp dev f u
    esp=$(part "$1" 1) rootp=$(part "$1" 2)
    dev=$rootp
    if [[ $LUKS == yes ]]; then
        [[ $(blkid -p -o value -s TYPE "$rootp") == crypto_LUKS ]] || die "$rootp isn't LUKS"
        cryptsetup luksDump "$rootp" | grep -E '^(Version|UUID):'
        [[ ! -e /dev/mapper/$CHECK_MAP ]] || die "/dev/mapper/$CHECK_MAP is open already: an earlier run's? cryptsetup close $CHECK_MAP"
        cryptsetup open --readonly --key-file "$KEY" "$rootp" "$CHECK_MAP" || die "$KEY doesn't open $rootp"
        chk_mapped=yes dev=/dev/mapper/$CHECK_MAP
    fi
    chk_dir=$(mktemp -d /run/bko-kdl-check.XXXXXX)
    mkdir "$chk_dir/top" "$chk_dir/esp"
    mount -o ro "$dev" "$chk_dir/top"
    mount -o ro "$esp" "$chk_dir/esp"
    local t=$chk_dir/top e=$chk_dir/esp
    [[ -s $t/kde-linux_$V1.erofs ]] || die "no kde-linux_$V1.erofs at the btrfs top level"
    [[ $(cat "$t/@system/etc/hostname") == "$HOST" ]] || die "/etc/hostname isn't $HOST"
    for f in ssh_host_ed25519_key ssh_host_ed25519_key.pub; do
        cmp -s "$KEYS/$f" "$t/@system/etc/ssh/$f" || die "/etc/ssh/$f isn't KEYS_DIR's"
    done
    cmp -s "$KEYS/authorized_keys" "$t/@system/root/.ssh/authorized_keys" || die "root's authorized_keys isn't KEYS_DIR's"
    [[ -f $t/@system/etc/plasma-setup-done ]] || die "no /etc/plasma-setup-done"
    u=$(cd "$e/EFI/Linux" && ls kde-linux_"$V1"*.efi 2>/dev/null) || true
    [[ -n $u ]] || die "no UKI of $V1 on the ESP"
    if [[ $CONSOLE == serial ]]; then
        [[ -s $e/loader/addons/bko-console.addon.efi ]] || die "no console addon"
    else
        [[ ! -e $e/loader/addons/bko-console.addon.efi ]] || die "a console addon, without --serial-console"
    fi
    if [[ -n $UNLOCK ]]; then
        f=$(first_args "$(cryptsetup luksUUID "$rootp")")
        grep -qaF -- "$f" "$e/$FIRST_REL" || die "$FIRST_REL isn't there, or hasn't the command line that opens $rootp from LABEL=$UNLOCK"
    fi
    echo "checked: the top level has kde-linux_$V1.erofs ($(stat -c %s "$t/kde-linux_$V1.erofs") bytes), the ESP $u;" \
        "host name $HOST, the fixed host key, root's authorized_keys, plasma-setup-done${CONSOLE:+, the console addon}${UNLOCK:+, the first-boot addon}"
    ls -la "$e/EFI/Linux" "$e/loader"
    check_cleanup
}

# boot_entry DISK: bootctl's NVRAM entry for DISK's new ESP, first in
# BootOrder (made so if it isn't); dies if there is none.  By the ESP's
# partition GUID and systemd-boot's path, not the label alone: an earlier
# OS's "Linux Boot Manager" (bootctl install keeps it, install.sh made the
# GPT new) may come first in efibootmgr's list and point at a dead ESP.
boot_entry() {
    local uuid v n order stale
    uuid=$(blkid -p -o value -s PART_ENTRY_UUID "$(part "$1" 1)" | tr '[:upper:]' '[:lower:]')
    [[ $uuid =~ ^[0-9a-f-]{36}$ ]] || die "no partition GUID for $(part "$1" 1) (\"$uuid\")"
    v=$(efibootmgr -v)
    n=$(awk -v u="hd(1,gpt,$uuid," '
        /^Boot[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f]\*? Linux Boot Manager/ {
            l = tolower($0)
            if (index(l, u) && index(l, "\\efi\\systemd\\systemd-bootx64.efi")) { print substr($1, 5, 4); exit }
        }' <<<"$v")
    [[ -n $n ]] || die "bootctl made no NVRAM entry \"Linux Boot Manager\" for the new ESP (PARTUUID $uuid, \\EFI\\systemd\\systemd-bootx64.efi)"
    stale=$(awk -v n="$n" '/^Boot[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f]\*? Linux Boot Manager/ && substr($1, 5, 4) != n { print substr($1, 1, 8) }' <<<"$v" | paste -sd ' ' -)
    [[ -z $stale ]] || echo "note: other \"Linux Boot Manager\" entries, not the new ESP's (left, behind Boot$n): $stale"
    order=$(sed -n 's/^BootOrder: //p' <<<"$v")
    if [[ ${order%%,*} != "$n" ]]; then
        echo "Boot$n (Linux Boot Manager) isn't first in BootOrder ($order): made first"
        efibootmgr -q -o "$(printf '%s\n' "$n" "${order//,/$'\n'}" | awk -v n="$n" 'NF && !seen[$0]++' | paste -sd, -)"
    fi
    efibootmgr | grep -E '^Boot(Current|Next|Order)|Linux Boot Manager'
}

main() {
    LUKS=no IMAGE="" CONSOLE="" UNLOCK=""
    while [[ $# -gt 0 ]]; do
        case $1 in
            --luks) LUKS=yes; shift ;;
            --unlock-from) [[ $# -ge 2 ]] || die "--unlock-from needs the drive's file system label"
                check_label "$2"; UNLOCK=$2; shift 2 ;;
            --image) IMAGE=$2; shift 2 ;;
            --serial-console) CONSOLE=serial; shift ;;
            -*) die "unknown option $1" ;;
            *) break ;;
        esac
    done
    [[ $# -eq 4 ]] || die "usage: kdelinux-bootstrap.sh [--luks [--unlock-from LABEL]] [--image FILE] [--serial-console] SERIAL SET_DIR KEYS_DIR HOSTNAME"
    [[ -z $UNLOCK || $LUKS == yes ]] || die "--unlock-from goes with --luks: there is no passphrase without it"
    SERIAL=$1 SET=$2 KEYS=$3 HOST=$4
    [[ $EUID -eq 0 ]] || die "run it as root"
    [[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI (KDE Linux is UEFI only)"
    ! secure_boot || die "Secure Boot is on: turn it off in the firmware (family U's addon is unsigned; the A100's install wants it off)"
    [[ $HOST =~ ^[a-z0-9][a-z0-9-]{0,62}$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
    for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do [[ -s $KEYS/$f ]] || die "no $KEYS/$f"; done
    KEY=$KEYS/disk-passphrase
    [[ $LUKS == no ]] || check_key "$KEY"
    [[ -s $SET/SHA256SUMS && -s $SET/SHA256SUMS.gpg ]] || die "no $SET/SHA256SUMS(.gpg)"
    for t in lsblk blockdev blkid wipefs udevadm efibootmgr awk cmp; do command -v $t >/dev/null || die "this system has no $t"; done
    INSTALL=$(lib install.sh)
    # shellcheck disable=SC1090,SC1091  # (pins.sh: beside this script, or ../kdelinux/)
    . "$(lib pins.sh)"
    check_sums "$SET/SHA256SUMS"
    local img=$SET/kde-linux_${V1}_root-x86-64.erofs v
    [[ -z $IMAGE ]] || img=$IMAGE
    [[ -f $img || -b $img ]] || die "no $img"
    v=$(image_version "$img")
    [[ $v == "$V1" ]] || die "$img holds ${v:-no KDE Linux erofs}, not $V1"
    if [[ -n $UNLOCK ]]; then
        for t in findmnt readlink chroot; do command -v $t >/dev/null || die "this system has no $t"; done
    fi
    DISK=$(pick_disk "$SERIAL") || exit 1
    [[ -z $UNLOCK ]] || check_drive "$DISK"
    exec > >(tee -a "$LOG") 2>&1
    step "kdelinux-bootstrap.sh: KDE Linux $V1$([[ $LUKS == no ]] || echo ' on LUKS2') onto $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
    lsblk -o NAME,SIZE,TYPE,FSTYPE,LABEL,PARTLABEL "$DISK"
    trap check_cleanup EXIT
    release "$DISK"

    step "install.sh"
    local args=(--guest "$KEYS") t0=$SECONDS rc=0
    if [[ -n $CONSOLE ]]; then args+=(--console "$CONSOLE"); else args+=(--console none); fi
    [[ $LUKS == no ]] || args+=(--luks "$KEY")
    if [[ -n $IMAGE ]]; then args+=(--image "$IMAGE"); else args+=(--version "$V1"); fi
    bash "$INSTALL" "${args[@]}" "$DISK" "$SET" "$HOST" || rc=$?
    echo "install.sh: exit $rc after $((SECONDS - t0)) s"
    [[ $rc -eq 0 ]] || die "install.sh failed (exit $rc)"

    if [[ -n $UNLOCK ]]; then
        step "the first boot's addon: the key from LABEL=$UNLOCK"
        first_addon "$DISK" "$img"
    fi

    step "what install.sh wrote, read-only"
    check_installed "$DISK"
    step "the NVRAM entry"
    boot_entry "$DISK"
    sync
    echo BKO-KDELINUX-INSTALL-OK
}

# Sourced (the tests), it only defines the functions.
if [[ ${BASH_SOURCE[0]} == "$0" ]]; then main "$@"; fi
