# HT_SOURCE_PREP for fedora44-raid (ht1.sh, with HT_SOURCE_DISKS=1G,1G): the whole-disk
# comparison's G-M (2026-12-23), an md 1.2 mirror of two whole disks that had a GPT each: the
# backup copy is gone, the md superblock at 4 KiB is over the first copy's entries, and the
# protective MBR is left.  On it an xfs at /srv/md; the guest's own arrays, on partitions,
# are the control.  Two rounds: the shape made, then, after a boot (AGAIN), what the system
# made of it by itself.  Run as root in the guest's throwaway overlay.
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
MD=7d1550ae:0a024000:80000000:00000002 FS=7d1550ae-0a02-4001-8000-000000000002
set -- $(disks 2)
if first; then
    for d; do
        blank "$d"; gpt "$d"
        dd if=/dev/zero of="$d" bs=512 seek=$(($(sectors "$d") - 33)) count=33 conv=notrunc,fsync 2>/dev/null || bad "md: $d's backup GPT"
    done
    mdadm --create /dev/md/wd --run --quiet --level=1 --raid-devices=2 --metadata=1.2 --bitmap=none --assume-clean \
        --homehost='<none>' --name=wd --uuid="$MD" "$@" || bad "md: mdadm --create"
    settle
    mkfs.xfs -q -K -m uuid="$FS" -L ht-wd /dev/md/wd || bad "md: mkfs.xfs"
    corpus /dev/md/wd
    echo "ARRAY /dev/md/wd metadata=1.2 UUID=$MD" >> /etc/mdadm.conf
    line "UUID=$FS" /srv/md xfs defaults
    # (The array holds the disks, so until the next boot the kernel may show the old partition.)
    for d; do echo "$d: $(state "$d") (md)"; done
    echo AGAIN; exit 0
fi
for d; do is "$d" "ee 1 0 0 linux_raid_member" "md, after a boot"; done
mounted /srv/md xfs
cat "/sys/class/block/$(basename "$(readlink -f /dev/md/wd)")/md/degraded" | grep -qx 0 || bad "md: after a boot, /dev/md/wd isn't whole"
echo "the shape came back by the system's own boot"
