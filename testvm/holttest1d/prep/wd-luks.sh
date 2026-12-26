# HT_SOURCE_PREP for debian13-hostile (ht1.sh, with HT_SOURCE_DISKS=1G and
# HT_SOURCE_PREP_KEY=1): the whole-disk comparison's G-L (2026-12-23), a LUKS2 container on a
# disk itself, over an older GPT whose backup copy still lists a partition.  Its keyslots are
# the guest's passphrase (/run/ht-prep-pass) and its /crypto_keyfile.bin, with small argon2id
# costs; crypttab opens it by the key file, and in it is an ext4 at /srv/wd.  (By the
# initramfs, as the root's: Debian 13 has systemd-cryptsetup in a package of its own, which
# this guest lacks, so nothing else would open it.)
# Two rounds: the shape made, then, after a boot (AGAIN), what the system made of it by itself.
# Run as root in the guest's throwaway overlay.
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
LUKS=7d1550ae-0a01-4000-8000-000000000001 FS=7d1550ae-0a01-4001-8000-000000000001
KEY=/crypto_keyfile.bin PASS=/run/ht-prep-pass
D=$(disks 1)
if first; then
    blank "$D"; [ -s "$KEY" ] && [ -s "$PASS" ] || bad "luks: no $KEY or no $PASS"
    gpt "$D"
    x="--pbkdf argon2id --pbkdf-memory 65536 --pbkdf-parallel 1 --pbkdf-force-iterations 4"
    cryptsetup luksFormat -q --type luks2 --disable-blkid $x --uuid "$LUKS" --label ht-wd --key-file "$PASS" "$D" || bad "luks: luksFormat"
    cryptsetup luksAddKey -q $x --key-file "$PASS" "$D" "$KEY" || bad "luks: luksAddKey"
    cryptsetup open --key-file "$KEY" "$D" wd || bad "luks: open"
    settle
    # (4 MiB smaller than its device: mke2fs zeroes the end of that, where the old GPT's copy is.)
    mke2fs -q -t ext4 -b 4096 -E nodiscard -U "$FS" -L ht-wd /dev/mapper/wd $((($(sectors /dev/mapper/wd) - 8192) / 8)) || bad "luks: mke2fs"
    corpus /dev/mapper/wd
    cryptsetup close wd || bad "luks: close"
    echo "wd UUID=$LUKS $KEY luks,initramfs" >> /etc/crypttab
    line "UUID=$FS" /srv/wd ext4 defaults
    update-initramfs -u > /dev/null 2>&1 || bad "luks: update-initramfs"
    settle; blockdev --rereadpt "$D" 2>/dev/null; settle; is "$D" "none 0 1 0 crypto_LUKS" luks
    echo AGAIN; exit 0
fi
is "$D" "none 0 1 0 crypto_LUKS" "luks, after a boot"
mounted /srv/wd ext4
[ "$(lsblk -nr -o NAME,TYPE "$D" | sed -n 2p)" = "wd crypt" ] || bad "luks: after a boot, $D has no mapping wd"
echo "the shape came back by the system's own boot"
