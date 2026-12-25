#!/usr/bin/env bash
# Gives a rescue system new ids for its file systems, so that a disk with the same ones
# can be in the machine with it.  cell.sh runs it as root in the one for UEFI (Ubuntu,
# / on ext4), on an overlay.
#
#   new-ids.sh          the running system itself, with no other disk there
#   new-ids.sh DISK     the other one, for BIOS (Debian 13, / on btrfs), whose disk is DISK
set -eu -o pipefail
id() { blkid -p -s UUID -o value "$1"; }

if [ $# = 1 ]; then
    A=/mnt/other; mkdir -p $A; new=() root="" boot=""
    while read -r p type; do
        was=$(id "$p")
        case $type in
        btrfs) btrfstune -f -u "$p"; root=$p ;;
        ext4) e2fsck -fp "$p" || [ $? = 1 ]; tune2fs -U random "$p"; boot=$p ;;
        swap) swaplabel -U "$(cat /proc/sys/kernel/random/uuid)" "$p" ;;
        *) echo "$type on $p?" >&2; exit 1 ;;
        esac
        new+=(-e "s/$was/$(id "$p")/g")
    done < <(lsblk -nrpo PATH,FSTYPE "$1" | awk 'NF == 2')
    mount -o subvol=@rootfs "$root" $A; mount "$boot" $A/boot
    for f in $A/etc/fstab $A/etc/initramfs-tools/conf.d/resume $A/boot/grub/grub.cfg; do [ ! -e $f ] || sed -i "${new[@]}" $f; done
    for d in dev proc sys; do mount --rbind --make-rslave /$d $A/$d; done
    chroot $A update-initramfs -u -k all        # it waits for the swap to resume from
    for d in dev proc sys; do umount -R -l $A/$d; done
    umount -R $A; echo "${new[*]}"; exit
fi

root=$(findmnt -no SOURCE /) esp=$(findmnt -no SOURCE /boot/efi)
r0=$(id "$root") e0=$(id "$esp")
tune2fs -U random "$root"      # online: the checksums go by metadata_csum_seed
umount /boot/efi
v=$(od -An -N4 -tx1 /dev/urandom | tr -d ' \n')
for at in 67 $((6 * 512 + 67)); do     # FAT32's boot sector and its copy
    printf '%b' "\\x${v:0:2}\\x${v:2:2}\\x${v:4:2}\\x${v:6:2}" | dd of="$esp" bs=1 seek="$at" conv=notrunc status=none
done
sync; udevadm trigger; udevadm settle
r1=$(id "$root") e1=$(id "$esp")
sed -i "s/$r0/$r1/g; s/$e0/$e1/g" /etc/fstab
systemctl daemon-reload; mount /boot/efi
grep -rl "$r0" /boot/grub/grub.cfg /boot/efi/EFI | xargs sed -i "s/$r0/$r1/g"
# Its initramfs is dracut's and waits for the ESP by its id.
dracut --force --quiet "/boot/initrd.img-$(uname -r)" "$(uname -r)"
echo "$r0 is $r1, $e0 is $e1"
