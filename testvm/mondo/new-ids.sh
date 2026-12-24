#!/usr/bin/env bash
# Gives the running rescue system (Ubuntu, UEFI, / on ext4) new ids for its file
# systems, so that a disk with the same ones can be in the machine with it.
# cell.sh runs it as root on an overlay, with no other disk there.
set -eu -o pipefail
root=$(findmnt -no SOURCE /) esp=$(findmnt -no SOURCE /boot/efi)
id() { blkid -p -s UUID -o value "$1"; }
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
