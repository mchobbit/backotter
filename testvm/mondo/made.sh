#!/usr/bin/env bash
# The sources made to defeat a guess (docs/design/mondo-testing.md, "Sources made to
# defeat a guess"), and two guests' systems on ext4: a guest's system, copied onto
# file systems made on purpose.  Runs in the rescue system, as root, from cell.sh; the
# guest's disk is only read, and what comes out is never published.
#
# debian13-sv is btrfs.  By subvolume, from the top of the file system:
#   @rootfs   /, and the default one (the top is, where nobody chose another)
#   @home     /home, in fstab
#   @byhand   what guest.sh by-hand mounts at /srv/byhand; fstab hasn't got it
#   @old      nothing mounts it, and no directory leads to it
#   @rootfs/srv/nested             nothing mounts it: it is seen as a directory of /
#   @rootfs/.snapshots             the same, as snapper has it
#   @rootfs/.snapshots/1/snapshot  a snapshot of /, read-only: every file once more
#
#   made.sh NAME GUEST-DISK BLANK-DISK
#
# The file systems are made by the guest's own mkfs, as its installer would make
# them.  All the guests have /boot, swap and / on an MBR disk and start by BIOS.
set -eu -o pipefail
NAME=$1 FROM=$2 TO=$3 HERE=$(cd "$(dirname "$0")" && pwd) A=/mnt/tree B=/mnt/made

"$HERE/rescuer.sh" mount "$FROM"
# (Slaves, or taking them away would take the rescue system's own.)
for d in dev proc sys; do mount --rbind --make-rslave /$d $A/$d; done
own() { chroot $A "$@"; }
opts=defaults

case $NAME in
debian13-old)
    # /, swap and /home on logical partitions; ext4 as Debian 11's e2fsprogs
    # makes it, 1024-byte blocks in /boot, and four times the usual inodes.
    printf 'label: dos\n,1000M,83,*\n,,5\n,2000M,82\n,10G,83\n,,83\n' | sfdisk -q "$TO"
    boot=1 swap=5 root=6 home=7
    old=(-q -F -O '^metadata_csum_seed,^orphan_file')
    make() {
        own mkfs.ext4 "${old[@]}" -b 1024 "$TO$boot"
        own mkfs.ext4 "${old[@]}" -i 4096 "$TO$root"
        own mkfs.ext4 "${old[@]}" -i 4096 "$TO$home"
    } ;;
rocky10-old)
    # XFS as Rocky 8 makes it, without what came later.
    sfdisk -d "$FROM" | sed '/^label-id/d' | sfdisk -q "$TO"
    boot=1 swap=2 root=3 home=""
    make() { for p in $boot $root; do own mkfs.xfs -q -f -m bigtime=0,inobtcount=0,rmapbt=0 -i nrext64=0 "$TO$p"; done; } ;;
mint22-ext4 | zorin18-ext4)
    sfdisk -d "$FROM" | sed '/^label-id/d' | sfdisk -q "$TO"
    boot=1 swap=2 root=3 home=""
    make() { for p in $boot $root; do own mkfs.ext4 -q -F "$TO$p"; done; } ;;
debian13-sv)
    sfdisk -d "$FROM" | sed '/^label-id/d' | sfdisk -q "$TO"
    boot=1 swap=2 root=3 home=3 opts=defaults,compress=zstd:1
    make() {
        own mkfs.ext4 -q -F "$TO$boot"
        own mkfs.btrfs -q -f "$TO$root"
        mkdir -p $B; mount "$TO$root" $B
        for v in @rootfs @home @byhand @old; do btrfs -q subvolume create $B/$v; done
        for v in @byhand @old; do echo "in $v" > $B/$v/file; ln $B/$v/file $B/$v/link; done
        btrfs subvolume set-default $B/@rootfs
        umount $B
    } ;;
*) echo "made.sh doesn't know $NAME" >&2; exit 2 ;;
esac
udevadm settle
make
own mkswap -q "$TO$swap"

# The files: all that cp keeps is owners, modes, times, links, holes and attributes.
# (sv PATH: the options that choose a subvolume, for debian13-sv.)
sv() { [ "$NAME" != debian13-sv ] || echo ",subvol=$1"; }
mkdir -p $B; mount -o "$opts$(sv @rootfs)" "$TO$root" $B
[ -z "$home" ] || { mkdir $B/home; mount -o "$opts$(sv @home)" "$TO$home" $B/home; }
cp -a -x --sparse=always $A/. $B/
mount "$TO$boot" $B/boot; cp -a -x --sparse=always $A/boot/. $B/boot/

# The old ids by the new ones, wherever a text names them.
id() { blkid -p -s UUID -o value "$1"; }
mapfile -t texts < <(grep -rlIE '[0-9a-f]{8}-[0-9a-f]{4}' $B/etc/{fstab,default,kernel,initramfs-tools,dracut.conf.d} $B/boot/{grub,grub2,loader} 2>/dev/null)
for p in "1 $boot" "2 $swap" "3 $root"; do
    read -r was is <<< "$p"
    sed -i "s/$(id "$FROM$was")/$(id "$TO$is")/g" "${texts[@]}"
done
type=$(blkid -p -s TYPE -o value "$TO$root")
sed -i -E "s|^([^# ]\S*\s+/\s+)\S+(\s+)\S+|\1$type\2$opts$(sv @rootfs)|" $B/etc/fstab
[ -z "$home" ] || echo "UUID=$(id "$TO$home") /home $type $opts$(sv @home) 0 $([ "$type" = btrfs ] && echo 0 || echo 2)" >> $B/etc/fstab

# Started by the system's own GRUB, with an initramfs of its own.
for d in dev proc sys; do mount --rbind --make-rslave /$d $B/$d; done
# Mint looks for other systems, and would list the one on FROM.
hidden=$B/usr/bin/os-prober; [ ! -e $hidden ] || mount --bind $B/usr/bin/true $hidden
if [ -x $B/usr/sbin/grub2-install ]; then
    chroot $B dracut -f --regenerate-all
    chroot $B grub2-install --target=i386-pc "$TO"; chroot $B grub2-mkconfig -o /boot/grub2/grub.cfg
    # Nothing here labels what these made.
    chroot $B setfiles -F /etc/selinux/targeted/contexts/files/file_contexts /boot /etc /var
else
    # (btrfs's subvolume was named on the kernel's command line by update-grub.)
    chroot $B update-initramfs -u -k all
    chroot $B grub-install --target=i386-pc "$TO"; chroot $B update-grub
fi
[ ! -e $hidden ] || umount $hidden
if [ "$NAME" = debian13-sv ]; then
    # What only btrfs has.
    mkdir $B/srv/byhand $B/srv/nocow $B/srv/packed
    chattr +C $B/srv/nocow; head -c 3M /dev/urandom > $B/srv/nocow/image
    btrfs property set $B/srv/packed compression zstd; seq 200000 > $B/srv/packed/numbers
    echo "in @home" > $B/home/file
    btrfs -q subvolume create $B/srv/nested; mkdir -m 2750 $B/srv/nested/dir
    echo "in nested" > $B/srv/nested/file; ln $B/srv/nested/file $B/srv/nested/dir/link; chown -R daemon:adm $B/srv/nested/dir
    btrfs -q subvolume create $B/.snapshots; chmod 750 $B/.snapshots; mkdir $B/.snapshots/1
    btrfs -q subvolume snapshot -r $B $B/.snapshots/1/snapshot
    # Only the snapshot has this one still, and only / has the other.
    rm $B/srv/packed/numbers; seq 100000 > $B/srv/packed/fewer
    btrfs subvolume list -pqu $B; btrfs subvolume get-default $B
fi
for d in dev proc sys; do umount -R -l $A/$d $B/$d; done
umount -R $B; umount -R $A
sfdisk -d "$TO"; blkid "$TO"*
echo "made $NAME"
