#!/bin/bash
# Install ZimaOS 1.8.1 on a real machine (a BackShot1 testbed) from
# another running Linux (the BackOtter rescue stick), the way ZimaOS's own
# installer does it, for BackShot1 (docs/design/zimaos.md).  Rehearsed in
# QEMU only (2026-12-11; the hidden drive's seed not yet).  As root, on the
# rescue:
#
#   zimaos-bootstrap.sh [--detach] SERIAL IMAGE KEYS_DIR HOSTNAME
#
#   --detach  in the background, past a dropped SSH connection (as
#             steamos-bootstrap.sh's): the cheap checks first, in the
#             foreground; then the run from a copy in /run/bko-zimaos-run/,
#             setsid nohup, its log, pid and exit status there (install.log,
#             pid, exit), the log copied beside IMAGE at the end
#             (install-DATE-exitRC.log): /run is gone at the next boot
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB or removable disk, not the one holding IMAGE or
#             KEYS_DIR, not the stick's
#   IMAGE     zimaos-x86_64-1.8.1_installer.img, the release asset; its
#             sha256 is checked here (GitHub's asset digest: not signed by
#             the vendor)
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login) and ssh_host_ed25519_key{,.pub} (the fixed host key).
#             disk-passphrase is not used: ZimaOS has no encryption here
#
# The installer.  IMAGE is a GPT disk: p1 an ESP holding GRUB, bzImage and
# rootfs.cpio.xz (the installer's own root), p2 "installer-data" (ext4,
# PARTUUID 3e73355f-...) holding data/{boot.vfat.gz, kernel.img,
# rootfs.squashfs, genimage-efi.cfg, *.size}.  Its GUI mode drives
# /usr/lib/zimaos-installer/legacy-installer (pinned below by sha256) with
# ZIMAOS_INSTALLER_BACKEND=1 (zimaos-installer-backend --install).  This
# script replays that script's backend path, step by step, with the
# installer root's own tools (wipefs, sgdisk, partprobe, dd, gzip, mke2fs
# and its mke2fs.conf, e2fsck, efibootmgr): rootfs.cpio.xz unpacked into a
# private tmpfs and chrooted into, as the installer runs them.  Its payload
# is read from IMAGE's installer-data partition, mounted read-only from a
# read-only loop device.  legacy-installer's lines:
#   229-297    validate_installer_payload: the payload files, gzip -t, each
#              image fits its partition, genimage-efi.cfg names every one
#   479-500, 1460-1473  the layout from genimage-efi.cfg (get_size,
#              get_part_uuid): pinned here too, and compared
#   739-795    validate_install_target, validate_install_capacity (no
#              additional content: the data image's 80 MiB)
#   1093-1095  wipefs --all --force DEV; sgdisk --zap-all DEV; sgdisk -o DEV
#   1103-1112  one sgdisk -a 2048 call: the eight partitions, their names,
#              type codes (EF00, 8300) and fixed partition GUIDs
#   1117-1135, 904-931  partprobe, udevadm settle, wait for p7 and p8;
#              the offsets from one `sgdisk -p`
#   529-645, 1162-1196  boot.vfat.gz (gunzipped), kernel.img and
#              rootfs.squashfs by dd bs=4M iflag=fullblock oflag=seek_bytes
#              seek=START*SECTOR conv=notrunc,fsync onto the whole disk (pv's
#              progress left out); this script writes through the disk's
#              /dev/disk/by-id name
#   797-814, 1198-1237  mkfs.ext4 -L casaos-overlay -I 256 -E
#              lazy_itable_init=0,lazy_journal_init=0 on p7; the same with
#              -L casaos-data and -m 0 on p8
#   831-902    verify_base_installation (the backend's): p1-p3 read back and
#              hashed (against the pinned payload hashes), sgdisk --verify,
#              e2fsck -pf on p7 and p8
#   91-162, 1258-1262  register_uefi_boot_entry: efibootmgr -c -d DEV -p 1
#              -L ZimaOS -l '\EFI\BOOT\BOOTX64.EFI', first in BootOrder
# The additional-content path (1278-1364) is never taken: the 1.8.1 image has
# no archive-overlay.tar.
#
# The disk then: p1 casaos-boot 128M (FAT label casaos-boot, serial
# 5A49-4D41: the same on every install), p2/p4 casaos-kernel0/1 24M, p3/p5
# casaos-system0/1 6144M, p6 casaos-bootstate 8M, p7 casaos-overlay 96M
# ext4, p8 casaos-data the rest, ext4; every partition GUID fixed.  GRUB
# (unsigned 2.12: Secure Boot must be off) boots slot A from EFI/BOOT/grubenv
# (ORDER=A B, A_OK=1); the first boot finds MACHINE_ID empty and passes
# systemd.condition-first-boot=true.
#
# Where this is not the installer:
#  - The old disk's signatures go first (each partition's, then the disk's
#    first 4 MiB and last 1 MiB), as the other bootstraps do.
#  - p4, p5 and p6 are zeroed whole.  The installer never writes them, so
#    they keep the old disk's bytes; zimaos-etc-overlay probes the other
#    slot (p5 from slot A) with blkid -p and mounts an old squashfs it finds
#    there (its lower_license).
#  - It refuses while another disk carries one of ZimaOS's fixed partition
#    GUIDs: early init's get_device needs exactly one match for
#    root=PARTUUID (zimaos-init-functions), and fails the "Overlay
#    partition" stage into sulogin otherwise.
#  - NVRAM entries labelled ZimaOS or naming the old disk's partitions are
#    deleted before the installer's own -c (it would reuse a matching one),
#    and a missing entry stops the script (the installer goes on).
#
# Then, for BackShot1 only, the seed, offline (nothing of ZimaOS runs here):
#  - /mnt/overlay/upper_etc on p7 (the /etc overlay's upper; init mounts
#    /etc with it, zimaos-init-functions mount_etc).  On the first boot
#    zimaos-etc-overlay prepare finds an upper and no .etc-state, adopts it
#    as a legacy generation ("offline rescue tools know only the fixed
#    upper_etc path") and rebuilds it into its own generation: copied,
#    validated (passwd, group, shadow, hostname readable), published.  So
#    the seed is complete regular files, directories and no empty file:
#      ssh/sshd_config  the image's own (it has no Include, so no drop-in
#                       is read) with three lines changed in place:
#                       PermitRootLogin prohibit-password (was no),
#                       PerSourceMaxStartups none (was 3), PerSourcePenalties
#                       no (was authfail:20s ...): BackShot1 opens many
#                       connections from one address
#      ssh/ssh_host_ed25519_key{,.pub}  the fixed host key (identity_paths
#                       carries ssh_host_* across generations; sshd.service's
#                       ssh-keygen -A makes the other types)
#      hostname         HOSTNAME
#      udev/rules.d/61-bs1-hide-drive.rules, backshot1/zimaos-hide-drive,
#      systemd/system/zimaos-local-storage{,-first}.service.d/50-bs1-hide-
#      drive.conf  a testbed's backup drive is a partition (ext4, labelled
#                       bs1-NAME) of its rescue stick, and holds keys.
#                       ZimaOS's zimaos-local-storage mounts every USB
#                       partition it can read, read-write, and its setting
#                       USBAutoMount=False doesn't stop it (tried 2026-12-13).
#                       So the kernel is told to forget that partition (partx
#                       -d; the disk's own table is never written): by the
#                       udev rule whenever it appears, and once more before
#                       either of the service's units starts, which fails if
#                       the partition can't be taken away.  bs1-zimaos's
#                       drive-guard checks it at every boot
#      systemd/system/casaos-first-boot.service.d/50-bko-hostname.conf and
#      backshot1/zimaos-first-boot-hostname: first-boot.d/02-set-default-
#                       hostname forces the image's default name (ZimaOS on
#                       a board that isn't IceWhale's; update_hostname
#                       --force ignores upper_etc/hostname), so the seeded
#                       name is set again after it, by the image's own
#                       update_hostname, on the first boot only
#                       (ConditionFirstBoot)
#    sshd is enabled by the image itself (multi-user.target.wants in the
#    lower /etc): checked, nothing added.
#  - /DATA/.ssh/authorized_keys on p8 (root's home is /DATA, the casaos-data
#    filesystem; the image's /root is in the read-only squashfs).
# Updates are not held: no setting turns casaos-installer's checks off, and
# masking it would stop zimaos-mark-good (which waits for it) from marking
# slot A good, so GRUB would give up on A after three boots and boot its
# "Slot A (rescue shell)" entry (recovery.target, console only, no sshd):
# slot B is never picked while B_OK=0.
#
# Prints BKO-ZIMAOS-INSTALL-OK.

set -euo pipefail
USAGE="usage: zimaos-bootstrap.sh [--detach] SERIAL IMAGE KEYS_DIR HOSTNAME"
IMAGE_NAME=zimaos-x86_64-1.8.1_installer.img
IMAGE_SHA256=cac2fe96ef5207ee3af2cc3c947119cf4ce35356a980615e32e730c27b1b8ec8
IMAGE_BYTES=1833979904
INSTALLER_DATA_PARTUUID=3e73355f-35bd-c95c-ace5-d638f31072c2
LEGACY_SHA256=5a47c7b33a02ee796ac0c04c9c47552006a0669f630d1a407daee9f89f32af43
# The payload (the signed 1.8.1 RAUC bundle's manifest has the same hashes).
BOOT_VFAT_SHA256=3748db541482057576eea3376ebd3261cb698cd5cbecf2cf64654d6830feff8f
BOOT_VFAT_BYTES=134217728
KERNEL_SHA256=6c00cb6efdf3efa3196d5af44991b80df6286a2d36f0db574ff0c8907c3ffed7
KERNEL_BYTES=14594048
ROOTFS_SHA256=8d4c4004e3f47e8daf3a2493812db082a32be939c5664420f93202eb905e8799
ROOTFS_BYTES=1625579520
# genimage-efi.cfg's layout, as legacy-installer reads it (p8 has no size).
NAMES=(casaos-boot casaos-kernel0 casaos-system0 casaos-kernel1 casaos-system1 casaos-bootstate casaos-overlay casaos-data)
GUIDS=(b3dd0952-733c-4c88-8cba-cab9b8b4377f 26700fc6-b0bc-4ccf-9837-ea1a4cba3e65 8d3d53e3-6d49-4c38-8349-aff6859e82fd
       fc02a4f0-5350-406f-93a2-56cbed636b5f a3ec664e-32ce-4665-95ea-7ae90ce9aa20 33236519-7F32-4DFF-8002-3390B62C309D
       f1326040-5236-40eb-b683-aaa100a9afcf a52a4597-fa3a-4851-aefd-2fbe9f849079)
SIZES=(128M 24M 6144M 24M 6144M 8M 96M "")
TYPES=(EF00 8300 8300 8300 8300 8300 8300 8300)
ESP_LABEL=casaos-boot
ESP_SERIAL=5A49-4D41
EFI_LOADER='\EFI\BOOT\BOOTX64.EFI'
DATA_IMAGE_BYTES=83886080    # validate_install_capacity's data_size without additional content
SB_VAR=/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c
W=/run/bko-zimaos
STATE=/run/bko-zimaos-run       # the run's pid, exit status and (--detach) log
umask 022

die() { echo "zimaos-bootstrap: $*" >&2; exit 1; }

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
step() { echo "== $(date +%T) $*"; }
# settle: udevadm settle, its timeout not fatal (legacy-installer's `|| true`):
# the checks after each call decide.
settle() { udevadm settle || echo "  udevadm settle timed out; going on (the checks below decide)"; }

# --- The installer's rules, as functions (the unit tests run them) -----------------------

# cfg_size NAME CFG, cfg_part_uuid NAME CFG: legacy-installer's get_size and
# get_part_uuid (479-482, 497-500): from the line holding "NAME " to the
# next "}", the third field of the size / partition-uuid line.
cfg_size() { awk -v n="$1 " '$0 ~ n, /}/ { if ($1 == "size") print $3 }' "$2"; }
cfg_part_uuid() { awk -v n="$1 " '$0 ~ n, /}/ { if ($1 == "partition-uuid") print $3 }' "$2"; }

# size_to_bytes VALUE: legacy-installer's (484-495).
size_to_bytes() {
    case $1 in
        *K) echo $((${1%K} * 1024)) ;;
        *M) echo $((${1%M} * 1024 * 1024)) ;;
        *G) echo $((${1%G} * 1024 * 1024 * 1024)) ;;
        *[!0-9]*|'') return 1 ;;
        *) echo "$1" ;;
    esac
}

# capacity_ok DEVICE_BYTES SECTOR_BYTES: validate_install_capacity (756-795)
# without additional content: the seven fixed partitions, each rounded up
# to sgdisk's 2048-sector alignment, the backup GPT (34 sectors), then the
# 80 MiB data image in what is left.
capacity_ok() {
    local dev=$1 ss=$2 align required i s
    align=$((2048 * ss))
    required=$align
    for i in 0 1 2 3 4 5 6; do
        s=$(size_to_bytes "${SIZES[$i]}") || return 1
        required=$(((required + s + align - 1) / align * align))
    done
    required=$((required + 34 * ss))
    (( dev > 0 && dev >= required && DATA_IMAGE_BYTES <= dev - required ))
}

# sgdisk_layout: the arguments of legacy-installer's one sgdisk call
# (1103-1111), one per line, the device last left to the caller.
sgdisk_layout() {
    local i n new
    printf '%s\n' -a 2048
    for i in 0 1 2 3 4 5 6 7; do
        n=$((i + 1)) new="$((i + 1)):0:+${SIZES[$i]}"
        [[ $n != 8 ]] || new=8:0:-0
        printf '%s\n' -n "$new" -c "$n:${NAMES[$i]}" -t "$n:${TYPES[$i]}" -u "$n:${GUIDS[$i]}"
    done
}

# table_start N: partition N's first sector from `sgdisk -p` on stdin
# (1127-1130).
table_start() { awk -v n="$1" '$1 == n { print $2; exit }'; }

# fixed_guid_disks DISK: from `lsblk -rnpo NAME,PARTUUID,PKNAME` on stdin,
# each disk other than DISK with a partition carrying one of ZimaOS's fixed
# partition GUIDs.
fixed_guid_disks() {
    awk -v disk="$1" -v want="${GUIDS[*]}" '
        BEGIN { n = split(tolower(want), w, " "); for (i = 1; i <= n; i++) g[w[i]] = 1 }
        NF >= 3 && (tolower($2) in g) && $3 != disk { print $3 }' | sort -u
}

# zimaos_entry PARTUUID: legacy-installer's find_uefi_boot_entry (46-66) on
# `efibootmgr -v` from stdin: the first BootNNNN labelled ZimaOS on the ESP's
# partition 1 with PARTUUID, booting \EFI\BOOT\BOOTX64.EFI.
zimaos_entry() {
    awk -v partuuid="$1" '
        BEGIN { partuuid = tolower(partuuid) }
        {
            line = tolower($0)
            if (line ~ /^boot[0-9a-f][0-9a-f][0-9a-f][0-9a-f][* ]/ &&
                line ~ /zimaos[[:space:]]/ &&
                index(line, "hd(1,gpt," partuuid ",") &&
                index(line, "\\efi\\boot\\bootx64.efi")) {
                entry = $1; sub(/^Boot/, "", entry); sub(/\*$/, "", entry)
                print toupper(entry); exit
            }
        }'
}

# boot_entries: "NUM<tab>LABEL<tab>REST" for each Boot#### of `efibootmgr
# -v` on stdin (steamos-bootstrap.sh's entries()).
boot_entries() {
    awk '/^Boot[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f]/ {
        n = substr($1, 5, 4); line = $0
        sub(/^Boot[0-9A-Fa-f]+\*? ?/, "", line)
        t = index(line, "\t"); if (t) { lbl = substr(line, 1, t - 1); rest = substr(line, t + 1) } else { lbl = line; rest = "" }
        printf "%s\t%s\t%s\n", n, lbl, rest }'
}

# order_first ENTRY ORDER: ORDER (BootOrder's comma list) with ENTRY first,
# as prioritize_uefi_boot_entry (68-89) makes it.
order_first() {
    local e x out
    e=$(tr 'a-f' 'A-F' <<<"$1")
    out=$e
    for x in $(tr 'a-f,' 'A-F ' <<<"$2"); do
        [[ $x == "$e" ]] || out+=",$x"
    done
    echo "$out"
}

# sshd_config_seed FILE: the image's sshd_config with BackShot1's three
# lines in place of its own, each once and active, a comment above each.
sshd_config_seed() {
    awk '
        BEGIN {
            want["permitrootlogin"] = "PermitRootLogin prohibit-password"
            want["persourcemaxstartups"] = "PerSourceMaxStartups none"
            want["persourcepenalties"] = "PerSourcePenalties no"
        }
        /^[ \t]*[Ii]nclude[ \t]/ { inc = 1 }
        /^[ \t]*[Mm]atch[ \t]/ { match_seen = 1 }
        {
            k = $1; lk = tolower(k)
            if (k !~ /^#/ && (lk in want) && !match_seen) {
                seen[lk]++
                print "# BackShot1 (zimaos-bootstrap.sh), was: " $0
                print want[lk]
                next
            }
            print
        }
        END {
            if (inc) { print "sshd_config has an Include" > "/dev/stderr"; exit 3 }
            for (k in want) if (seen[k] != 1) { printf "sshd_config has %d active %s lines, not one\n", seen[k], k > "/dev/stderr"; exit 3 }
        }' "$1"
}

# hide_drive_rule: udev/rules.d/61-bs1-hide-drive.rules.  After 60-persistent-
# storage.rules, whose blkid sets ID_FS_LABEL, and before udisks2's and
# systemd's own rules.  RUN's program runs once the event's rules are done and
# udev has closed the partition; nowatch, or udev would keep a watch on it.
hide_drive_rule() {
    cat <<'EOF'
# BackShot1 (zimaos-bootstrap.sh): the backup drive on the testbed's rescue
# stick holds keys, and zimaos-local-storage mounts every USB partition.  The
# kernel forgets this one as soon as udev has read its label.
ACTION!="remove", SUBSYSTEM=="block", ENV{DEVTYPE}=="partition", SUBSYSTEMS=="usb", ENV{ID_FS_LABEL}=="bs1-*", OPTIONS+="nowatch", ENV{UDISKS_IGNORE}="1", ENV{SYSTEMD_READY}="0", RUN+="/etc/backshot1/zimaos-hide-drive event %k"
EOF
}

# hide_drive_dropin UNIT: the drop-in of one of the automounter's two units.
# A failed ExecStartPre fails the start.  The first is a oneshot, with no time
# limit; the other's is 60 s (the image's DefaultTimeoutStartSec), and the
# helper can take 80 s.  The other has Restart=always, and zimaos.target, which
# mark-good needs, Requires it: RestartMode=direct, or the first failed start
# fails the target for the whole boot, though the next start is good.
hide_drive_dropin() {
    cat <<'EOF'
# BackShot1 (zimaos-bootstrap.sh): not before the backup drive's partition is
# out of the kernel, and not at all when it can't be taken out.
[Service]
ExecStartPre=/etc/backshot1/zimaos-hide-drive start
EOF
    [[ $1 != zimaos-local-storage.service ]] || printf '%s\n' TimeoutStartSec=120 RestartMode=direct
}

# hide_drive_helper: backshot1/zimaos-hide-drive, which the rule and the
# drop-ins run.  udev's programs run in its sandbox (its own mount namespace,
# no mount or umount), so this only ever removes the partition.
hide_drive_helper() {
    cat <<'EOF'
#!/bin/bash
# BackShot1 (zimaos-bootstrap.sh): makes the kernel forget the backup drive's
# partition (a USB disk's, its file system labelled bs1-*), so that nothing on
# ZimaOS can mount it.  The disk's own partition table is never written.
#   zimaos-hide-drive event NAME  from 61-bs1-hide-drive.rules: NAME (sdb4)
#   zimaos-hide-drive start       before zimaos-local-storage starts: every
#                                 such partition; exit 1 if one is still
#                                 there, or can't be read
PATH=/usr/sbin:/usr/bin
SYS=/sys UPTIME=/proc/uptime
SEEN=/run/bs1-drive-hidden      # a line for each partition taken away
UP=30                           # start waits for the stick until then (s)
TRIES=5                         # start's, a second apart: one bad read of a
                                # USB stick isn't the end

say() { echo "zimaos-hide-drive: $*"; logger -t bs1-hide-drive -- "$*" 2>/dev/null; }

# hide NAME: 0 once the kernel hasn't it.  A partition that is open can't be
# removed: udev's or the service's own look at it is over in a moment, a
# mount isn't.
hide() {
    local at=$SYS/class/block/$1 n disk err i
    n=$(cat "$at/partition" 2>/dev/null)
    [[ -e $at ]] || return 0
    disk=$(readlink -f "$at")
    disk=${disk%/*} disk=${disk##*/}
    [[ $n =~ ^[1-9][0-9]*$ && -n $disk ]] || { say "$1 is no partition"; return 1; }
    for ((i = 0; i < 25; i++)); do
        err=$(partx -d --nr "$n" "/dev/$disk" 2>&1)
        if [[ ! -e $at ]]; then
            echo "$1 partition $n of $disk" >>"$SEEN"
            say "the kernel has forgotten $1, the backup drive (partition $n of $disk)"
            return 0
        fi
        sleep 0.2
    done
    say "can't take $1, the backup drive, out of the kernel: it is open or mounted (${err:-no error from partx})"
    return 1
}

# hide_all: hide each one there is.  blkid for the two types a drive has
# alone: the stick's other partitions don't matter here.  Its exit 2 is
# "nothing found", but also a read error, which it words.
hide_all() {
    local at name l rc bad=0
    for at in "$SYS"/class/block/*/partition; do
        [[ -e $at ]] || continue
        at=${at%/partition} name=${at##*/}
        [[ $(readlink -f "$at") == */usb[0-9]*/* ]] || continue
        l=$(blkid -p -n ext4,xfs -o value -s LABEL "/dev/$name" 2>&1) && rc=0 || rc=$?
        if [[ $rc != 0 && ! ( $rc == 2 && -z $l ) ]]; then
            [[ -e $at ]] || continue        # gone meanwhile: the rule's work
            say "can't read $name (blkid's exit $rc: $l)"
            bad=1
        elif [[ $l == bs1-* ]]; then
            hide "$name" || bad=1
        fi
    done
    return "$bad"
}

case ${1:-} in
event)
    hide "${2:?usage: zimaos-hide-drive event NAME}"
    ;;
start)
    udevadm settle --timeout=20 || say "udevadm settle timed out; going on"
    # A stick that the kernel finds only after the service has started would
    # be a race between the rule and the service.
    failed=0
    while :; do
        if ! hide_all; then
            failed=$((failed + 1))
            [[ $failed -lt $TRIES ]] || { say "zimaos-local-storage doesn't start: it could mount the backup drive"; exit 1; }
            sleep 1
            continue
        fi
        read -r up _ <"$UPTIME"
        [[ ! -s $SEEN && ${up%%.*} -lt $UP ]] || exit 0
        sleep 1
    done
    ;;
*) echo "usage: zimaos-hide-drive event NAME | start" >&2; exit 2 ;;
esac
EOF
}

# hide_drive_lacks ROOT: what hide_drive's three files need and ROOT (the
# image's squashfs, mounted) hasn't, a line each; nothing when it has all.
hide_drive_lacks() {
    local f u
    for f in usr/bin/bash usr/bin/cat usr/bin/readlink usr/bin/sleep usr/bin/logger usr/bin/udevadm usr/sbin/partx usr/sbin/blkid; do
        [[ -x $1/$f ]] || echo "no /$f"
    done
    grep -qF 'IMPORT{builtin}="blkid"' "$1/usr/lib/udev/rules.d/60-persistent-storage.rules" 2>/dev/null ||
        echo "no 60-persistent-storage.rules that runs blkid"
    for f in etc/udev/rules.d usr/lib/udev/rules.d; do
        [[ ! -e $1/$f/61-bs1-hide-drive.rules ]] || echo "a /$f/61-bs1-hide-drive.rules of its own"
    done
    for u in "zimaos-local-storage.service -c /etc/casaos/local-storage.conf" "zimaos-local-storage-first.service -init"; do
        grep -qx "ExecStart=/usr/bin/zimaos-local-storage ${u#* }" "$1/usr/lib/systemd/system/${u%% *}" 2>/dev/null ||
            echo "another ${u%% *} than 1.8.1's"
        for f in etc/systemd/system usr/lib/systemd/system; do
            [[ ! -e $1/$f/${u%% *}.d ]] || echo "a drop-in of its own for ${u%% *} in /$f"
        done
        [[ ! -e $1/etc/systemd/system/${u%% *} ]] || echo "a ${u%% *} in /etc/systemd/system"
    done
}

# hostname_helper HOSTNAME: backshot1/zimaos-first-boot-hostname, run by
# casaos-first-boot.service's ExecStartPost: the image's own update_hostname
# (every-boot.d/06-generate-device-info, sourced: it returns before doing
# anything when sourced) with HOSTNAME, forced, as 02-set-default-hostname
# calls it.
hostname_helper() {
    cat <<EOF
#!/bin/bash
# BackShot1 (zimaos-bootstrap.sh): casaos-first-boot.service runs this after
# its first-boot.d scripts, on the first boot only (50-bko-hostname.conf):
# 02-set-default-hostname has just forced the image's default host name, so
# the seeded one is set again, by the image's own update_hostname.
. /usr/libexec/every-boot.d/06-generate-device-info || exit 1
HOSTNAME=$1
PATH_LOG=/var/log/icewhale/first-boot-hostname.log
_tmp=\$(mktemp /tmp/zimaos-release.XXXXXX) || exit 1
trap 'rm -f "\$_tmp"' EXIT
update_hostname --force || exit 1
echo_log "BackShot1: hostname set to \$HOSTNAME"
systemctl --no-block try-restart avahi-daemon.service || true
EOF
}

# hostname_dropin: casaos-first-boot.service.d/50-bko-hostname.conf.
hostname_dropin() {
    cat <<'EOF'
# BackShot1 (zimaos-bootstrap.sh): first-boot.d/02-set-default-hostname
# forces the image's default host name; set the seeded one again after it.
# This unit runs on the first boot only (ConditionFirstBoot).
[Service]
ExecStartPost=/bin/bash /etc/backshot1/zimaos-first-boot-hostname
EOF
}

# cpio_extract ARCHIVE.xz DIR: the installer's root (a newc cpio, xz) into
# DIR: directories, regular files and symlinks with their modes (owners too
# when root); device nodes and fifos are left out (/dev is bound in).  An
# entry outside DIR, or below a symlink, stops it.
cpio_extract() {
    python3 -I - "$1" "$2" <<'PY'
import lzma, os, stat, sys
src, dst = sys.argv[1], os.path.realpath(sys.argv[2])
f = lzma.open(src, "rb")
pos = 0
def rd(n):
    global pos
    b = f.read(n)
    if len(b) != n:
        sys.exit("cpio_extract: the archive ends early")
    pos += n
    return b
def pad():
    rd((-pos) % 4)
root = os.geteuid() == 0
links = {}
count = 0
while True:
    h = rd(110)
    if h[:6] not in (b"070701", b"070702"):
        sys.exit("cpio_extract: not a newc archive")
    ino, mode, uid, gid, nlink, mtime, size, dmaj, dmin, rmaj, rmin, nsize, check = (
        int(h[6 + 8 * i:14 + 8 * i], 16) for i in range(13))
    name = rd(nsize)[:-1].decode("utf-8", "surrogateescape")
    pad()
    body = rd(size)
    pad()
    if name == "TRAILER!!!":
        break
    rel = os.path.normpath(name)
    if rel == ".":
        continue
    if os.path.isabs(rel) or rel == ".." or rel.startswith("../"):
        sys.exit(f"cpio_extract: entry outside the root: {name!r}")
    path = os.path.join(dst, rel)
    parent = os.path.dirname(path)
    if os.path.realpath(parent) != parent or not (parent == dst or parent.startswith(dst + "/")):
        sys.exit(f"cpio_extract: entry below a symlink or outside the root: {name!r}")
    kind = stat.S_IFMT(mode)
    if kind == stat.S_IFDIR:
        if not os.path.isdir(path) or os.path.islink(path):
            os.mkdir(path, 0o700)
        os.chmod(path, stat.S_IMODE(mode))
    elif kind == stat.S_IFREG:
        key = (dmaj, dmin, ino)
        if nlink > 1 and size == 0:
            links.setdefault(key, []).append(path)
            continue
        fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
        with os.fdopen(fd, "wb") as out:
            out.write(body)
        os.chmod(path, stat.S_IMODE(mode))
        for other in links.pop(key, []):
            os.link(path, other)
            count += 1
    elif kind == stat.S_IFLNK:
        os.symlink(body.decode("utf-8", "surrogateescape"), path)
    else:
        continue
    if root:
        os.lchown(path, uid, gid)
    count += 1
if links:
    sys.exit("cpio_extract: hard links without their data")
print(count)
PY
}

# --- Arguments --------------------------------------------------------------------------
detach=no
if [[ ${1:-} == --detach ]]; then detach=yes; shift; fi
[[ $# -eq 4 ]] || die "$USAGE"
SERIAL=$1 IMAGE=$2 KEYS=$3 HOST=$4
[[ $SERIAL =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $IMAGE == /* && $KEYS == /* ]] || die "IMAGE and KEYS_DIR take absolute paths"
[[ $EUID -eq 0 ]] || die "run it as root"

# --- The run's state, its cleanup -------------------------------------------------------
LOOP="" W_OWNED=no
running() { local p; p=$(cat "$STATE/pid" 2>/dev/null) && [[ -n $p && $p != "$$" ]] && kill -0 "$p" 2>/dev/null; }
mkdir -p "$STATE"
running && die "another zimaos-bootstrap.sh runs as pid $(cat "$STATE/pid") ($STATE/install.log)"
teardown() {
    findmnt -rn "$W" >/dev/null || return 0
    umount -R "$W" 2>/dev/null || umount -R -l "$W" || true
}
cleanup() {
    [[ $W_OWNED == yes ]] || return 0
    teardown
    if [[ -n $LOOP ]]; then losetup -d "$LOOP"; fi
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "zimaos-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
# finish: the cleanup, then (detached) the log beside IMAGE, then the exit
# status last, so whoever waits on it finds the log in place.
finish() {
    local rc=$?
    set +e
    cleanup
    if [[ $rc -ne 0 ]]; then echo "zimaos-bootstrap: FAILED (exit $rc)" >&2; fi
    if [[ -n ${BKO_ZIMAOS_DETACHED:-} && -f $STATE/install.log ]]; then
        cp "$STATE/install.log" "$(dirname "$IMAGE")/install-$(date -u +%Y%m%d-%H%M%S)-exit$rc.log" 2>/dev/null
        sync
    fi
    [[ $(cat "$STATE/pid" 2>/dev/null) != "$$" ]] || rm -f "$STATE/pid"
    echo "$rc" >"$STATE/exit"
}
if [[ $detach == no ]]; then
    echo $$ >"$STATE/pid"
    rm -f "$STATE/exit"
    trap finish EXIT
fi

[[ -f /cdrom/.disk/backotter.json ]] || die "this isn't the BackOtter rescue stick (no /cdrom/.disk/backotter.json)"
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
findmnt -rn /sys/firmware/efi/efivars >/dev/null || mount -t efivarfs efivarfs /sys/firmware/efi/efivars
if secure_boot_on "$SB_VAR"; then
    die "Secure Boot is on: ZimaOS's GRUB isn't signed; turn it off in the firmware's setup first"
fi
[[ -s $IMAGE ]] || die "no $IMAGE"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot losetup python3 find cmp diff od awk ssh-keygen install; do
    command -v $t >/dev/null || die "this system has no $t"
done
ssh-keygen -y -f "$KEYS/ssh_host_ed25519_key" >/dev/null || die "$KEYS/ssh_host_ed25519_key isn't a private key"
python3 -c 'import lzma' || die "the stick's python3 has no lzma"
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true

# --- Detaching (the checks above in the foreground, the rest in the background) ---------
if [[ $detach == yes ]]; then
    for t in setsid nohup readlink; do command -v $t >/dev/null || die "this system has no $t"; done
    rm -f "$STATE/exit" "$STATE/pid"
    # A copy in RAM, so the run doesn't read a script that is replaced under it.
    cp "$(readlink -f "$0")" "$STATE/zimaos-bootstrap.sh"
    BKO_ZIMAOS_DETACHED=1 setsid nohup bash "$STATE/zimaos-bootstrap.sh" "$SERIAL" "$IMAGE" "$KEYS" "$HOST" \
        >"$STATE/install.log" 2>&1 </dev/null &
    sleep 2      # the run writes its own pid
    echo "detached: pid $(cat "$STATE/pid" 2>/dev/null || echo '?'), log $STATE/install.log, exit status in $STATE/exit"
    exit 0
fi

step "checking $(basename "$IMAGE")"
[[ $(stat -c %s "$IMAGE") == "$IMAGE_BYTES" ]] || die "$IMAGE is $(stat -c %s "$IMAGE") bytes, not $IMAGE_BYTES ($IMAGE_NAME)"
sum=$(sha256sum "$IMAGE" | awk '{ print $1 }')
[[ $sum == "$IMAGE_SHA256" ]] || die "$IMAGE's sha256 is $sum, not $IMAGE_SHA256 ($IMAGE_NAME)"

# The disk, by serial and nothing else: not USB, not removable, nor the one
# holding the image or the keys (the backup drive), nor the stick's.
holder() { lsblk -snlpo NAME,TYPE "$1" 2>/dev/null | awk '$2 == "disk" { print $1 }'; }
disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$SERIAL" '$2 == "disk" && $3 == s { print $1 }')
[[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] || die "not exactly one disk has serial $SERIAL (found: $(paste -sd ' ' - <<<"${disks:-none}"))"
DISK=$disks
[[ $(lsblk -dno TRAN "$DISK" | tr -d ' ') != usb ]] || die "$DISK (serial $SERIAL) is a USB disk"
[[ $(lsblk -dno RM "$DISK" | tr -d ' ') == 0 ]] || die "$DISK (serial $SERIAL) is removable"
for p in "$IMAGE" "$KEYS"; do
    [[ $(holder "$(findmnt -nro SOURCE --target "$p")") != "$DISK" ]] || die "$p is on $DISK"
done
if src=$(findmnt -nro SOURCE /cdrom 2>/dev/null) && [[ -n $src ]]; then
    [[ $(holder "$src") != "$DISK" ]] || die "the stick is on $DISK"
fi
if lsblk -nro MOUNTPOINTS "$DISK" | grep -q .; then die "something on $DISK is mounted"; fi
byid=$(find /dev/disk/by-id -maxdepth 1 -name "*_$SERIAL" ! -name '*-part*' | sort | while read -r l; do
    [[ $(readlink -f "$l") == "$DISK" ]] && { echo "$l"; break; }; done)
[[ -n $byid ]] || die "no /dev/disk/by-id/*_$SERIAL for $DISK"
part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }
others=$(lsblk -rnpo NAME,PARTUUID,PKNAME | fixed_guid_disks "$DISK")
[[ -z $others ]] || die "$(paste -sd ' ' - <<<"$others") already carries ZimaOS's fixed partition GUIDs: early init needs root=PARTUUID to be on one disk only; take it out first"
old_partuuids=$(lsblk -nro PARTUUID "$DISK" | awk 'NF' | tr 'A-F' 'a-f' | paste -sd ' ' -)
lss=$(blockdev --getss "$DISK")
bytes=$(blockdev --getsize64 "$DISK")
capacity_ok "$bytes" "$lss" || die "$DISK is too small for ZimaOS ($bytes bytes; validate_install_capacity)"

# --- The installer: its payload, read-only, and its root, chrooted into --------------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.  Ours (cleanup's) only once made here.
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
mkdir -m 700 "$W"
W_OWNED=yes
mount -t tmpfs -o size=1G,mode=0700 bko-zimaos "$W"
mount --make-private "$W"
mkdir -p "$W"/{esp,payload,inst,lower,overlay,data,newesp}
LOOP=$(losetup --find --show --read-only --partscan "$IMAGE")
settle
for _ in $(seq 10); do [[ -b ${LOOP}p1 && -b ${LOOP}p2 ]] && break; sleep 1; done
[[ -b ${LOOP}p1 && -b ${LOOP}p2 ]] || die "no ${LOOP}p1 and ${LOOP}p2 from $IMAGE"
[[ $(blkid -p -o value -s PART_ENTRY_UUID "${LOOP}p2" | tr 'A-F' 'a-f') == "$INSTALLER_DATA_PARTUUID" ]] ||
    die "$IMAGE's p2 isn't the installer-data partition ($INSTALLER_DATA_PARTUUID)"
mount -t vfat -o ro "${LOOP}p1" "$W/esp"
mount -t ext4 -o ro,noload "${LOOP}p2" "$W/payload"
D=$W/payload/data
CFG=$D/genimage-efi.cfg

# validate_installer_payload (229-297), and the pins.
step "the installer's payload"
for f in kernel.img rootfs.squashfs genimage-efi.cfg boot.vfat.gz boot.vfat.size; do
    [[ -s $D/$f ]] || die "installer payload missing or empty: data/$f"
done
[[ ! -e $D/archive-overlay.tar ]] || die "the payload has additional content (archive-overlay.tar): not the 1.8.1 image this replays"
gzip -t "$D/boot.vfat.gz" || die "installer payload boot image is damaged: data/boot.vfat.gz"
[[ $(cat "$D/boot.vfat.size") == "$BOOT_VFAT_BYTES" ]] || die "data/boot.vfat.size isn't $BOOT_VFAT_BYTES"
# gzip_uncompressed_size (663-692): the sidecar against ISIZE.
read -r b0 b1 b2 b3 < <(tail -c 4 "$D/boot.vfat.gz" | od -An -tu1)
(( b0 + b1 * 256 + b2 * 65536 + b3 * 16777216 == BOOT_VFAT_BYTES % 4294967296 )) || die "data/boot.vfat.size doesn't match boot.vfat.gz"
[[ $(stat -c %s "$D/kernel.img") == "$KERNEL_BYTES" ]] || die "data/kernel.img isn't $KERNEL_BYTES bytes"
[[ $(stat -c %s "$D/rootfs.squashfs") == "$ROOTFS_BYTES" ]] || die "data/rootfs.squashfs isn't $ROOTFS_BYTES bytes"
for i in 0 1 2 3 4 5 6 7; do
    g=$(cfg_part_uuid "${NAMES[$i]}" "$CFG") s=$(cfg_size "${NAMES[$i]}" "$CFG")
    [[ $g == "${GUIDS[$i]}" ]] || die "genimage-efi.cfg gives ${NAMES[$i]} the GUID \"$g\", not ${GUIDS[$i]}"
    [[ $s == "${SIZES[$i]}" ]] || die "genimage-efi.cfg gives ${NAMES[$i]} the size \"$s\", not \"${SIZES[$i]}\""
done
for pair in "$BOOT_VFAT_BYTES 0" "$KERNEL_BYTES 1" "$ROOTFS_BYTES 2"; do
    read -r b i <<<"$pair"
    (( b <= $(size_to_bytes "${SIZES[$i]}") )) || die "installer payload does not fit in ${NAMES[$i]}"
done
[[ -s $W/esp/rootfs.cpio.xz ]] || die "$IMAGE's ESP has no rootfs.cpio.xz"

step "the installer's root, from rootfs.cpio.xz"
I=$W/inst
n=$(cpio_extract "$W/esp/rootfs.cpio.xz" "$I") || die "can't unpack the installer's root"
echo "  $n entries"
legacy=$I/usr/lib/zimaos-installer/legacy-installer
[[ -f $legacy && $(sha256sum "$legacy" | awk '{ print $1 }') == "$LEGACY_SHA256" ]] ||
    die "the installer's legacy-installer isn't the one this script replays ($LEGACY_SHA256)"
for d in dev proc sys run tmp DATA; do
    [[ -d $I/$d && ! -L $I/$d ]] || die "the installer's root has no directory /$d"
done
mount --rbind /dev "$I/dev"; mount --make-rslave "$I/dev"
mount -t proc proc "$I/proc"
mount --rbind /sys "$I/sys"; mount --make-rslave "$I/sys"
mount -t tmpfs -o mode=0755 run "$I/run"
if [[ -d /run/udev ]]; then mkdir -p "$I/run/udev"; mount --bind /run/udev "$I/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$I/tmp"
# The payload where the installer has it: /DATA (prepare_installer_data_source).
mount --bind "$W/payload" "$I/DATA"; mount -o remount,bind,ro "$I/DATA"
inst() { chroot "$I" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C "$@"; }
for t in wipefs sgdisk partprobe dd gzip mkfs.ext4 e2fsck efibootmgr blockdev sha256sum; do
    inst sh -c "command -v $t" >/dev/null || die "the installer's root has no $t"
done
[[ -s $I/etc/mke2fs.conf ]] || die "the installer's root has no /etc/mke2fs.conf"

# --- Partition (1086-1160) ------------------------------------------------------------
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL "$DISK"
for m in $(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 == "crypt" { print $1 }'); do cryptsetup close "$m"; done
for x in $(lsblk -lnpo NAME "$DISK"); do swapoff "$x" 2>/dev/null || true; done
lsblk -lnpo NAME "$DISK" | sort -r | xargs wipefs -aq
sectors=$(blockdev --getsz "$DISK")
dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none
blockdev --rereadpt "$DISK" 2>/dev/null || true
settle

step "the installer's partitions: wipefs, sgdisk --zap-all, sgdisk -o, one sgdisk -a 2048"
inst wipefs --all --force "$DISK" >/dev/null
inst sgdisk --zap-all "$DISK" >/dev/null
inst sgdisk -o "$DISK" >/dev/null
mapfile -t layout < <(sgdisk_layout)
inst sgdisk "${layout[@]}" "$DISK" >/dev/null
inst partprobe "$DISK" >/dev/null 2>&1 || true
settle
for _ in $(seq 10); do [[ -b $(part 7) && -b $(part 8) ]] && break; inst partprobe "$DISK" >/dev/null 2>&1 || true; settle; sleep 1; done
for i in 1 2 3 4 5 6 7 8; do [[ -b $(part $i) ]] || die "no $(part $i) after partitioning"; done
table=$(inst sgdisk -p "$DISK")
declare -A start
for i in 1 2 3 7; do
    start[$i]=$(table_start "$i" <<<"$table")
    [[ ${start[$i]} =~ ^[0-9]+$ ]] || die "no start sector for partition $i in sgdisk -p"
done
for i in 1 2 3 4 5 6 7 8; do
    l=$(blkid -p -o value -s PART_ENTRY_NAME "$(part $i)" || true)
    g=$(blkid -p -o value -s PART_ENTRY_UUID "$(part $i)" | tr 'A-F' 'a-f' || true)
    [[ $l == "${NAMES[$((i - 1))]}" ]] || die "$(part $i) is named \"$l\", not ${NAMES[$((i - 1))]}"
    [[ $g == "$(tr 'A-F' 'a-f' <<<"${GUIDS[$((i - 1))]}")" ]] || die "$(part $i) has GUID $g, not ${GUIDS[$((i - 1))]}"
done
sed 's/^/    /' <<<"$table"

# Ours: p4, p5 and p6 zeroed whole (the installer leaves the old bytes).
step "zeroing p4, p5 and p6 (casaos-kernel1, casaos-system1, casaos-bootstate)"
for i in 4 5 6; do
    b=$(blockdev --getsize64 "$(part $i)")
    (( b > 0 && b % 1048576 == 0 )) || die "$(part $i) is $b bytes, not whole MiB"
    dd if=/dev/zero of="$(part $i)" bs=1M count=$((b / 1048576)) conv=fsync status=none || die "can't zero $(part $i)"
    [[ -z $(blkid -p -o value -s TYPE "$(part $i)" 2>/dev/null) ]] || die "$(part $i) still shows a signature"
done

# --- Write (1162-1196) ----------------------------------------------------------------
step "writing boot.vfat, kernel.img and rootfs.squashfs onto $byid (sector $lss bytes)"
t0=$SECONDS
inst gzip -dc /DATA/data/boot.vfat.gz |
    inst dd of="$byid" bs=4M iflag=fullblock oflag=seek_bytes seek=$((start[1] * lss)) conv=notrunc,fsync status=none
inst dd if=/DATA/data/kernel.img of="$byid" bs=4M iflag=fullblock oflag=seek_bytes seek=$((start[2] * lss)) conv=notrunc,fsync status=none
inst dd if=/DATA/data/rootfs.squashfs of="$byid" bs=4M iflag=fullblock oflag=seek_bytes seek=$((start[3] * lss)) conv=notrunc,fsync status=none
echo "  written in $((SECONDS - t0)) s"

# --- Format (1198-1237) ---------------------------------------------------------------
inst partprobe "$DISK" >/dev/null 2>&1 || true
settle
for _ in $(seq 10); do [[ -b $(part 7) && -b $(part 8) ]] && break; inst partprobe "$DISK" >/dev/null 2>&1 || true; settle; sleep 1; done
[[ -b $(part 7) && -b $(part 8) ]] || die "partition nodes were not ready before filesystem formatting"
step "mkfs.ext4 casaos-overlay (p7) and casaos-data (p8), the installer's mke2fs and mke2fs.conf"
inst mkfs.ext4 -L casaos-overlay -I 256 -E lazy_itable_init=0,lazy_journal_init=0 "$(part 7)" </dev/null >/dev/null
inst mkfs.ext4 -L casaos-data -I 256 -E lazy_itable_init=0,lazy_journal_init=0 -m 0 "$(part 8)" </dev/null >/dev/null

# --- verify_base_installation (831-902) -----------------------------------------------
step "verifying: p1-p3 read back, sgdisk --verify, e2fsck -pf p7 p8"
readback() { inst dd if="$1" bs=4M iflag=count_bytes count="$2" status=none | inst sha256sum | awk '{ print $1 }'; }
[[ $(readback "$(part 1)" "$BOOT_VFAT_BYTES") == "$BOOT_VFAT_SHA256" ]] || die "verification hash mismatch: boot.vfat -> $(part 1)"
[[ $(readback "$(part 2)" "$KERNEL_BYTES") == "$KERNEL_SHA256" ]] || die "verification hash mismatch: kernel.img -> $(part 2)"
[[ $(readback "$(part 3)" "$ROOTFS_BYTES") == "$ROOTFS_SHA256" ]] || die "verification hash mismatch: rootfs.squashfs -> $(part 3)"
inst sgdisk --verify "$DISK" >/dev/null || die "GPT verification failed for $DISK"
for i in 7 8; do
    rc=0; inst e2fsck -pf "$(part $i)" >/dev/null 2>&1 || rc=$?
    (( rc <= 1 )) || die "filesystem check failed for $(part $i) (status=$rc)"
done

# --- register_uefi_boot_entry (91-162) ------------------------------------------------
step "NVRAM: ZimaOS entries and the old partitions' (${old_partuuids:-none}), then the installer's entry"
while IFS=$'\t' read -r num lbl rest; do
    low=${rest,,} del=no
    [[ $lbl != ZimaOS ]] || del=yes
    for u in $old_partuuids; do [[ $low != *"$u"* ]] || del=yes; done
    if [[ $del == yes ]]; then
        echo "  deleting Boot$num ($lbl)"
        inst efibootmgr -q -b "$num" -B || die "can't delete Boot$num"
    fi
done < <(inst efibootmgr -v | boot_entries)
esp_guid=$(blkid -p -o value -s PART_ENTRY_UUID "$(part 1)" | tr 'A-F' 'a-f')
inst efibootmgr -q -c -d "$DISK" -p 1 -L ZimaOS -l "$EFI_LOADER" || die "efibootmgr -c failed"
ev=$(inst efibootmgr -v) || die "efibootmgr -v failed"
entry=$(zimaos_entry "$esp_guid" <<<"$ev")
[[ -n $entry ]] || die "the firmware kept no ZimaOS entry for $EFI_LOADER on $(part 1) ($esp_guid)"
order=$(awk '/^BootOrder:/ { print $2 }' <<<"$ev")
inst efibootmgr -q -o "$(order_first "$entry" "$order")" || die "can't put Boot$entry first in BootOrder"
ev=$(inst efibootmgr -v) || die "efibootmgr -v failed"
[[ $(awk '/^BootOrder:/ { print $2 }' <<<"$ev") == "$entry"* ]] || die "BootOrder doesn't start with Boot$entry"
grep -E "^(BootCurrent|BootOrder|Boot$entry)" <<<"$ev" || true

# --- The ESP, as written -----------------------------------------------------------------
mount -t vfat -o ro "$(part 1)" "$W/newesp"
[[ $(blkid -p -o value -s LABEL "$(part 1)") == "$ESP_LABEL" && $(blkid -p -o value -s UUID "$(part 1)") == "$ESP_SERIAL" ]] ||
    die "$(part 1) isn't FAT $ESP_LABEL, serial $ESP_SERIAL"
envf=$(find "$W/newesp" -maxdepth 3 -ipath "$W/newesp/efi/boot/grubenv" | head -n 1)
loader=$(find "$W/newesp" -maxdepth 3 -ipath "$W/newesp/efi/boot/bootx64.efi" | head -n 1)
[[ -n $envf && -n $loader ]] || die "the ESP has no EFI/BOOT/grubenv or EFI/BOOT/BOOTX64.EFI"
grep -aqx 'ORDER=A B' "$envf" && grep -aqx 'A_OK=1' "$envf" || die "EFI/BOOT/grubenv doesn't boot slot A"
! grep -aq '^MACHINE_ID=.' "$envf" || die "EFI/BOOT/grubenv already has a MACHINE_ID: the first boot wouldn't be one"
umount "$W/newesp"

# --- BackShot1's seed, offline ----------------------------------------------------------
step "the seed: /etc's upper on p7 (sshd_config, the fixed host key, $HOST, the backup drive hidden), root's key on p8"
mount -t squashfs -o ro "$(part 3)" "$W/lower"
L=$W/lower/etc
# (Read inside the squashfs only: /etc/os-release is a link to ../usr/lib/os-release.)
grep -qx 'ID=zimaos' "$W/lower/usr/lib/os-release" && grep -qx 'VERSION_ID=1.8.1' "$W/lower/usr/lib/os-release" ||
    die "p3's os-release isn't ZimaOS 1.8.1"
home=$(awk -F: '$1 == "root" { print $6; exit }' "$L/passwd")
[[ $home == /DATA ]] || die "root's home in the image is \"$home\", not /DATA"
[[ $(readlink "$L/systemd/system/multi-user.target.wants/sshd.service") == /usr/lib/systemd/system/sshd.service ]] ||
    die "the image doesn't enable sshd.service"
grep -qx 'ConditionFirstBoot=yes' "$W/lower/usr/lib/systemd/system/casaos-first-boot.service" ||
    die "casaos-first-boot.service isn't first-boot only"
grep -q -- '--set-default-hostname' "$W/lower/usr/libexec/first-boot.d/02-set-default-hostname" &&
    grep -q '^update_hostname()' "$W/lower/usr/libexec/every-boot.d/06-generate-device-info" &&
    grep -qF '"${BASH_SOURCE[0]}" != "$0"' "$W/lower/usr/libexec/every-boot.d/06-generate-device-info" ||
    die "the image's first-boot host name isn't the one this seed undoes"
sshd_config_seed "$L/ssh/sshd_config" >"$W/sshd_config" || die "can't seed the image's sshd_config"
lacks=$(hide_drive_lacks "$W/lower")
[[ -z $lacks ]] || die "the image isn't the one this seed hides the backup drive on: $(paste -sd ';' - <<<"$lacks")"
mode() { stat -c %a "$1"; }

mount -t ext4 "$(part 7)" "$W/overlay"
[[ $(find "$W/overlay" -mindepth 1 -maxdepth 1 ! -name lost+found | wc -l) == 0 ]] || die "p7 isn't empty"
U=$W/overlay/upper_etc
install -d -m 755 -o 0 -g 0 "$U"
install -d -m "$(mode "$L/ssh")" -o 0 -g 0 "$U/ssh"
install -m "$(mode "$L/ssh/sshd_config")" -o 0 -g 0 "$W/sshd_config" "$U/ssh/sshd_config"
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$U/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$U/ssh/ssh_host_ed25519_key.pub"
echo "$HOST" >"$W/hostname"
install -m "$(mode "$L/hostname")" -o 0 -g 0 "$W/hostname" "$U/hostname"
install -d -m 755 -o 0 -g 0 "$U/backshot1"
hostname_helper "$HOST" >"$W/hostname-helper"
install -m 755 -o 0 -g 0 "$W/hostname-helper" "$U/backshot1/zimaos-first-boot-hostname"
hide_drive_helper >"$W/hide-drive"
install -m 755 -o 0 -g 0 "$W/hide-drive" "$U/backshot1/zimaos-hide-drive"
install -d -m "$(mode "$L/udev")" -o 0 -g 0 "$U/udev"
install -d -m "$(mode "$L/udev/rules.d")" -o 0 -g 0 "$U/udev/rules.d"
hide_drive_rule >"$W/hide-rule"
install -m 644 -o 0 -g 0 "$W/hide-rule" "$U/udev/rules.d/61-bs1-hide-drive.rules"
install -d -m "$(mode "$L/systemd")" -o 0 -g 0 "$U/systemd"
install -d -m "$(mode "$L/systemd/system")" -o 0 -g 0 "$U/systemd/system"
install -d -m 755 -o 0 -g 0 "$U/systemd/system/casaos-first-boot.service.d"
hostname_dropin >"$W/dropin"
install -m 644 -o 0 -g 0 "$W/dropin" "$U/systemd/system/casaos-first-boot.service.d/50-bko-hostname.conf"
for u in zimaos-local-storage.service zimaos-local-storage-first.service; do
    install -d -m 755 -o 0 -g 0 "$U/systemd/system/$u.d"
    hide_drive_dropin "$u" >"$W/hide-dropin"
    install -m 644 -o 0 -g 0 "$W/hide-dropin" "$U/systemd/system/$u.d/50-bs1-hide-drive.conf"
done
bad=$(find "$U" \( \( -type f -empty \) -o \( ! -type f ! -type d \) \) -print)
[[ -z $bad ]] || die "the seed has an empty file or something that isn't a file or a directory: $bad"
find "$U" -printf '%M %u:%g %s %P\n' | sed 's/^/    upper_etc: /'
grep -E '^(PermitRootLogin|PerSourceMaxStartups|PerSourcePenalties|PasswordAuthentication|MaxStartups|MaxAuthTries) ' "$U/ssh/sshd_config" | sed 's/^/    sshd_config: /'
grep -h '^ACTION' "$U/udev/rules.d/61-bs1-hide-drive.rules" | sed 's/^/    61-bs1-hide-drive.rules: /'
umount "$W/overlay"

mount -t ext4 "$(part 8)" "$W/data"
[[ $(find "$W/data" -mindepth 1 -maxdepth 1 ! -name lost+found | wc -l) == 0 ]] || die "p8 isn't empty"
[[ $(stat -c '%a %u' "$W/data") == "755 0" ]] || die "p8's root isn't 755 root: sshd's StrictModes would refuse /DATA"
install -d -m 700 -o 0 -g 0 "$W/data/.ssh"
install -m 600 -o 0 -g 0 "$KEYS/authorized_keys" "$W/data/.ssh/authorized_keys"
umount "$W/data"
umount "$W/lower"
for i in 7 8; do
    rc=0; inst e2fsck -fn "$(part $i)" >/dev/null 2>&1 || rc=$?
    [[ $rc == 0 ]] || die "e2fsck -fn $(part $i) after the seed: status $rc"
done

# --- Facts --------------------------------------------------------------------------------
step "facts"
lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL,PARTUUID "$DISK"
inst sgdisk -p "$DISK" | sed -n '/^Number/,$p'
inst efibootmgr -v | grep -Ev '^ +(dp|data):' || true
others=$(lsblk -rnpo NAME,PARTUUID,PKNAME | fixed_guid_disks "$DISK")
[[ -z $others ]] || die "$others carries ZimaOS's fixed partition GUIDs too"
ssh-keygen -lf "$KEYS/ssh_host_ed25519_key.pub" 2>/dev/null || true

step "unmounting"
sync
teardown
losetup -d "$LOOP"
LOOP=""
rmdir "$W"
W_OWNED=no
sync
echo BKO-ZIMAOS-INSTALL-OK
