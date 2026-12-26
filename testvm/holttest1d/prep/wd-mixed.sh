# HT_SOURCE_PREP for fedora44-uefi (ht1.sh, with HT_SOURCE_DISKS=1G,1G,1G,1G): the whole-disk
# comparison's G-F (2026-12-23), each over an older GPT whose backup copy still lists a
# partition: a FAT32 (mkfs.fat -I) at /srv/fat, swap, an ext4 at /srv/ext, and an ext4 at
# /srv/auto that fstab has as type auto behind an automount that nothing has used.
# Two rounds: the shapes made, then, after a boot (AGAIN), what the system made of them by
# itself.  Run as root in the guest's throwaway overlay.
# --- the same lines in wd-luks.sh, wd-md.sh and wd-mixed.sh (cmp-wd-test.py) ---
set -u
bad() { echo "HARNESS: shape $*"; exit 1; }
settle() { sync; udevadm settle; }
# The last N virtio disks, HT_SOURCE_DISKS' own.
disks() { lsblk -dnr -o NAME,TYPE | awk '$2 == "disk" && $1 ~ /^vd/ { print "/dev/" $1 }' | sort | tail -n "$1"; }
sectors() { blockdev --getsz "$1"; }
blank() {
    [ -z "$(wipefs -n "$1" 2>/dev/null)" ] && [ "$(blockdev --getsize64 "$1")" -le 4294967296 ] ||
        bad "$1 isn't one of HT_SOURCE_DISKS' blank disks"
}
# An older GPT with one partition over all the disk; nothing else on it touched.
gpt() { printf 'label: gpt\nstart=2048, type=L\n' | sfdisk -q --wipe never --wipe-partitions never "$1" || bad "$1: sfdisk"; settle; }
sect() { dd if="$1" bs=512 skip="$2" count=1 2>/dev/null; }
head_at() { if [ "$(sect "$1" "$2" | head -c 8 | tr -d '\000')" = "EFI PART" ]; then echo 1; else echo 0; fi; }
# DEV's state: its MBR's first entry's type ("none": no 55aa), whether a GPT header is at LBA 1
# and at the last LBA, how many partitions the kernel shows, and what blkid finds on it.
state() {
    local t=none n
    [ "$(sect "$1" 0 | tail -c 2 | od -An -tx1 | tr -d ' \n')" != 55aa ] || t=$(sect "$1" 0 | od -An -tx1 -j 450 -N 1 | tr -d ' \n')
    n=$(find "/sys/block/${1#/dev/}/" -maxdepth 1 -name "${1#/dev/}[0-9]*" | wc -l)
    echo "$t $(head_at "$1" 1) $(head_at "$1" $(($(sectors "$1") - 1))) $((n)) $(blkid -p -s TYPE -o value "$1")"
}
is() {  # DEV STATE WHAT
    local have; have=$(state "$1")
    echo "$1: $have ($3)"
    [ "$have" = "$2" ] || bad "$3: $1 is '$have', not '$2'"
}
# The first round's mark, the shapes' fstab lines after it.
MARK="# HT_SOURCE_PREP wd-"
first() { ! grep -q "^$MARK" /etc/fstab; }
line() {  # SPEC POINT TYPE OPTIONS
    grep -q "^$MARK" /etc/fstab || echo "$MARK*.sh (the whole-disk comparison)" >> /etc/fstab
    [ "$2" = none ] || mkdir -p "$2"
    echo "$1 $2 $3 $4 0 0" >> /etc/fstab
}
# corpus DEV [fat]: a few files of every kind in it, for fsmeta.py.
corpus() {
    local at=/mnt/ht-wd
    mkdir -p "$at" && mount "$1" "$at" || bad "mount $1"
    (
        cd "$at" && umask 022 && mkdir -p dir/sub && seq 1 200000 > numbers.txt && : > empty &&
        echo "on the disk itself" > "dir/A long name, with spaces.txt" && printf 'x%.0s' $(seq 1 700) > dir/sub/small || exit 1
        if [ "${2:-}" != fat ]; then
            mkdir sticky private && chmod 1777 sticky && chmod 2770 private && chown 1:7 private || exit 1
            echo '#!/bin/true' > dir/setuid && chown 0:7 dir/setuid && chmod 4750 dir/setuid || exit 1
            echo owned > dir/owned && chown 12345:23456 dir/owned && chmod 0604 dir/owned || exit 1
            ln numbers.txt dir/hard && ln -s ../numbers.txt dir/rel && ln -s /nowhere/at/all dir/dangling && mkfifo -m 0622 dir/fifo || exit 1
            truncate -s 16M sparse && seq 1 1000 | dd of=sparse bs=4096 seek=1024 conv=notrunc 2>/dev/null || exit 1
            if command -v python3 > /dev/null; then
                python3 -c 'import os; os.setxattr("dir/owned", "user.ht-wd", b"a value\t\x01"); os.setxattr("dir/owned", "trusted.ht-wd", b"\0")' || exit 1
            elif command -v setfattr > /dev/null; then
                setfattr -n user.ht-wd -v "a value" dir/owned || exit 1
            else echo "note: no python3 and no setfattr: no xattrs in $1's files"; fi
            if command -v setfacl > /dev/null; then setfacl -m u:1234:rw dir/owned && setfacl -d -m g:7:rx private || exit 1
            else echo "note: no setfacl: no ACLs in $1's files"; fi
            if command -v restorecon > /dev/null; then restorecon -RF . || exit 1; fi
            touch -h -d "2021-03-04 05:06:07.000000009" dir/rel dir/dangling dir/fifo || exit 1
        fi
        touch -d "2020-02-29 12:34:56.123456789" numbers.txt "dir/A long name, with spaces.txt" &&
        touch -d "1999-12-31 23:59:58.5" empty dir/sub dir
    ) || bad "the files on $1"
    settle; umount "$at" && rmdir "$at" || bad "umount $1"
}
mounted() {  # POINT TYPE
    [ "$(findmnt -n -o FSTYPE -M "$1" | tail -n 1)" = "$2" ] && [ -s "$1/numbers.txt" ] || bad "after a boot, $1 isn't mounted as $2"
}
# --- to here ---
SWAP=7d1550ae-0a03-4000-8000-000000000003 EXT=7d1550ae-0a03-4001-8000-000000000003 AUTO=7d1550ae-0a03-4002-8000-000000000003
set -- $(disks 4)
ext4() { mke2fs -q -F -t ext4 -b 4096 -E nodiscard -U "$2" -L "$3" "$1" $((($(sectors "$1") - 8192) / 8)) || bad "ext4: mke2fs $1"; }
again=""
if first; then
    again=1
    for d; do blank "$d"; gpt "$d"; done
    mkfs.fat -I -i B0D10A03 -n HTWDFAT "$1" > /dev/null || bad "fat: mkfs.fat"
    # (Its first sector has an MBR's entry, from sector 0: the kernel shows it as a partition.)
    settle; blockdev --rereadpt "$1" 2>/dev/null; settle
    corpus "$1" fat
    mkswap -f -U "$SWAP" -L ht-wd-swap "$2" > /dev/null 2>&1 || bad "swap: mkswap"
    ext4 "$3" "$EXT" ht-wd-ext; corpus "$3"
    ext4 "$4" "$AUTO" ht-wd-auto; corpus "$4"
    line UUID=B0D1-0A03 /srv/fat vfat defaults
    line "UUID=$SWAP" none swap defaults
    line "UUID=$EXT" /srv/ext ext4 defaults
    line "UUID=$AUTO" /srv/auto auto x-systemd.automount
    for d; do settle; blockdev --rereadpt "$d" 2>/dev/null; done; settle
fi
is "$1" "$(state "$1" | cut -c1-2) 0 1 1 vfat" fat
is "$2" "none 0 1 0 swap" swap
is "$3" "none 0 1 0 ext4" ext4
is "$4" "none 0 1 0 ext4" auto
[ -z "$again" ] || { echo AGAIN; exit 0; }
mounted /srv/fat vfat
mounted /srv/ext ext4
grep -q "^$2 " /proc/swaps || bad "swap: after a boot, $2 isn't in use"
[ "$(findmnt -n -o FSTYPE -M /srv/auto | tr '\n' ' ')" = "autofs " ] || bad "auto: after a boot, its automount isn't waiting: $(findmnt -n -o FSTYPE -M /srv/auto | tr '\n' ' ')"
echo "the shapes came back by the system's own boot"
