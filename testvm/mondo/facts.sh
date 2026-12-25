#!/usr/bin/env bash
# What a guest says about itself just before a backup with -I /etc: what the
# backup then leaves out, and the truth to hold a layout against.
#
#   facts.sh OUT-DIR     (as root in the guest, after recipe.sh install)
#
#   truth.txt   lsblk, blkid, sfdisk, efibootmgr, pvs, lvs, tune2fs, xfs_info,
#               and more below "== COMMAND" lines
#   names.gz    every name Mondo would list: type, size, path (find)
#   files/      the small files mondo/tests/fixtures/layout/cut.py keeps
#   odd         those of them that are no regular files, as cut.py has it
#   loaders     size, SHA-256 and name of the boot loaders on the ESP
set -u
O=$1; mkdir -p "$O/files"; export LC_ALL=C
run() { echo "== $*"; "$@" 2>&1; echo; }

mapfile -t disks < <(lsblk -dnro PATH,TYPE | awk '$2 == "disk" && $1 !~ /ram|zram|loop/ {print $1}')
mapfile -t ext < <(lsblk -nro PATH,FSTYPE | awk '$2 ~ /^ext/ && !s[$1]++ {print $1}')
{
    lsblk -J -O
    blkid
    for d in "${disks[@]}"; do sfdisk -d "$d" 2>/dev/null; done
    efibootmgr -v
    pvs -v; lvs -v
    findmnt -nro TARGET -t xfs | while read -r m; do xfs_info "$m"; done
    for d in "${ext[@]}"; do echo "== tune2fs -l $d"; tune2fs -l "$d"; done
    run findmnt -A
    run cat /proc/swaps
    run cat /proc/mdstat
    for m in /dev/md[0-9]*; do [ -b "$m" ] && run mdadm --detail "$m"; done
    run mdadm --examine --scan
    run dmsetup ls --tree
    run dmsetup table
    run lvs -a -o +lv_uuid,seg_type,seg_size_pe,devices,pool_lv,thin_id,chunk_size,data_percent,metadata_percent
    run vgs -o +vg_uuid,vg_extent_size,vg_extent_count,vg_free_count
    for d in $(blkid -t TYPE=crypto_LUKS -o device); do run cryptsetup luksDump "$d"; done
    run ls -l /dev/mapper
    if findmnt -t btrfs > /dev/null; then
        run btrfs filesystem show
        for m in $(findmnt -nro TARGET -t btrfs); do
            run btrfs subvolume list -apqu "$m"; run btrfs subvolume list -r "$m"
            run btrfs subvolume get-default "$m"; run btrfs filesystem df "$m"; run btrfs qgroup show "$m"
        done
    fi
    for d in $(blkid -t TYPE=f2fs -o device); do run dump.f2fs "$d" < /dev/null; done
    for d in $(blkid -t TYPE=nilfs2 -o device); do run nilfs-tune -l "$d"; run lscp -r -n 20 "$d"; done
    run uname -a
    run cat /proc/cmdline
} > "$O/truth.txt" 2>&1

# As Mondo walks the disk: not /proc, /sys, /dev, /run and /tmp, nor the
# disk with the backup.
find / \( -path /proc -o -path /sys -o -path /dev -o -path /run -o -path /tmp -o -path "${WORK:-/mnt/work}" \) -prune \
    -o -printf '%y %s %p\n' 2> "$O/names.err" | gzip -9n > "$O/names.gz"
[ -s "$O/names.err" ] || rm "$O/names.err"

SMALL='etc/fstab etc/os-release usr/lib/os-release etc/hostname etc/crypttab
    etc/mdadm.conf etc/mdadm/mdadm.conf etc/raidtab etc/default/grub
    etc/kernel/cmdline etc/selinux/config etc/initramfs-tools/conf.d/resume
    etc/lvm/devices/system.devices etc/mke2fs.conf boot/grub/grub.cfg
    boot/grub2/grub.cfg etc/debian_version etc/lsb-release etc/redhat-release
    etc/rocky-release etc/almalinux-release etc/centos-release
    usr/lib/fedora-release boot/grub/grubenv boot/grub2/grubenv'
esp() { find /boot/efi /boot /efi -xdev -ipath "*/efi/*" -type f 2>/dev/null | sort -u; }
{
    for f in $SMALL; do echo "/$f"; done
    find /etc/lvm/backup /boot/loader/entries -type f 2>/dev/null
    esp | grep -iE '/efi/[^/]+/(bootx64\.csv|grub\.cfg)$'
} | while IFS= read -r f; do
    if [ -h "$f" ]; then echo "l ${f#/}"
    elif [ -f "$f" ]; then mkdir -p "$O/files$(dirname "$f")" && cat "$f" > "$O/files$f"
    fi
done > "$O/odd"
# ... and the empty directories of the ESP.
find /boot/efi /boot /efi -ipath "*/efi/*" -type d -empty 2>/dev/null | sort -u | sed 's,^/,d ,' >> "$O/odd"
sort -k2 -o "$O/odd" "$O/odd"
esp | grep -iE '/((shim|grub)[^/]*\.efi|bootx64\.efi|bootmgfw\.efi)$' | while IFS= read -r f; do
    echo "$(stat -c %s "$f") $(sha256sum < "$f" | cut -d' ' -f1) ${f#/}"
done > "$O/loaders"
