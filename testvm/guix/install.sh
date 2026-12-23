#!/bin/sh
# Run as root in Guix's installation image (make-guix.sh types the command
# that fetches it, on the image's serial console): the manual's "manual
# installation", unattended.  Partition /dev/vda for FLAVOR, make the file
# systems, mount them on /mnt, put the store's new items on the target
# (herd start cow-store /mnt), write /mnt/etc/config.scm and run
# `guix system init`, with the release's own Guix and substitutes from its
# default servers.  docs/design/guix.md, "Guests".
#
#   guix15       UEFI, GPT: 512 MiB ESP at /boot/efi, 2 GiB swap, / ext4 by
#                UUID; grub-efi-bootloader (EFI/Guix and its NVRAM entry),
#                plus a copy at the fallback path EFI/BOOT/BOOTX64.EFI
#   guix15-bios  BIOS, GPT: 1 MiB BIOS boot partition, 2 GiB swap, / Btrfs
#                (label guixroot) with subvolumes @ (/), @home, @gnu (/gnu,
#                compress=zstd), by label; grub-bootloader on /dev/vda
#   guix15-luks  UEFI, GPT: 512 MiB ESP at /boot/efi, 2 GiB swap, LUKS
#                (the installer's own `cryptsetup -q luksFormat`: Guix's
#                cryptsetup makes LUKS1, PBKDF2) opened as cryptroot, holding
#                Btrfs guixroot with @ (/), @home, @gnu (/gnu,
#                compress=zstd), by /dev/mapper/cryptroot as the installer
#                writes them; grub-efi-bootloader, whose GRUB opens the LUKS
#                volume itself (the store and /boot are in it), then the
#                initrd again: the passphrase is asked twice at each boot
#   guix15-lvm   UEFI, GPT: 512 MiB ESP at /boot/efi, 2 GiB swap, LUKS1 (as
#                guix15-luks) opened as cryptroot, holding an LVM PV: VG
#                guixvg with LVs root (10 GiB, ext4, /) and home (4 GiB, XFS,
#                /home), the rest of the VG free; mapped-devices the LUKS
#                volume, then lvm-device-mapping of guixvg, the file systems
#                by /dev/mapper/guixvg-LV (the manual's LVM form);
#                grub-efi-bootloader (GRUB opens LUKS, then finds the LV);
#                lvm2 in the system's packages
#   guix15-zfs   UEFI, GPT: 512 MiB ESP at /boot/efi, 2 GiB swap, 9 GiB / ext4
#                by UUID, the rest a partition for a ZFS pool (type Solaris
#                /usr & Apple ZFS, name zfs), left empty here: the
#                installation image's kernel has no ZFS, so make-guix.sh makes
#                the pool on the first boot.  Guix has no ZFS service, so the
#                configuration has what one would: the kernel linux-libre-lts
#                (zfs's #:linux), zfs's "module" output in
#                kernel-loadable-modules, zfs in the packages, and a one-shot
#                Shepherd service "zfs" that loads the module, imports every
#                pool and mounts their datasets.  zfs is never substituted
#                (#:substitutable? #f), so `guix system init` builds it here.
#                tester's home is made on the pool, not by activation
#
# The facts (os-release, layout, grub.cfg, the generation's parameters, the
# ESP's files) go out as a tar on the second disk, /dev/vdb.  Prints
# BACKOTTER-INSTALL-OK at the end, or BACKOTTER-INSTALL-FAILED, then halts.

FLAVOR='@FLAVOR@'
HOST='@HOSTNAME@'
USERNAME='@USERNAME@'
PASSWORD_HASH='@PASSWORD_HASH@'
AUTHORIZED_KEY='@AUTHORIZED_KEY@'
LUKS_PASSPHRASE='@LUKS_PASSPHRASE@'
DISK=/dev/vda
FACTS=/dev/vdb

set -eu
fail() { echo "BACKOTTER-INSTALL-FAILED: $*"; sync; halt; exit 1; }
trap 'fail "line $LINENO"' EXIT 2>/dev/null || true
step() { echo "== bko-install: $*"; }

part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }

step "partitioning $DISK for $FLAVOR"
wipefs -a "$DISK"
case $FLAVOR in
guix15)
    sfdisk --quiet "$DISK" <<EOF
label: gpt
size=512MiB, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name=esp
size=2GiB, type=0657FD6D-A4AB-43C4-84E5-0933C84B4F4F, name=swap
type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name=root
EOF
    udevadm settle
    mkfs.fat -F 32 -n ESP "$(part 1)"
    mkswap -L swap "$(part 2)"
    mkfs.ext4 -q -F -L root "$(part 3)"
    mount "$(part 3)" /mnt
    mkdir -p /mnt/boot/efi
    mount "$(part 1)" /mnt/boot/efi
    ;;
guix15-bios)
    sfdisk --quiet "$DISK" <<EOF
label: gpt
size=1MiB, type=21686148-6449-6E6F-744E-656564454649, name=bios
size=2GiB, type=0657FD6D-A4AB-43C4-84E5-0933C84B4F4F, name=swap
type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name=root
EOF
    udevadm settle
    mkswap -L swap "$(part 2)"
    mkfs.btrfs -q -f -L guixroot "$(part 3)"
    mount "$(part 3)" /mnt
    for s in @ @home @gnu; do btrfs subvolume create "/mnt/$s" >/dev/null; done
    umount /mnt
    mount -o subvol=@ "$(part 3)" /mnt
    mkdir -p /mnt/home /mnt/gnu
    mount -o subvol=@home "$(part 3)" /mnt/home
    mount -o subvol=@gnu,compress=zstd "$(part 3)" /mnt/gnu
    ;;
guix15-luks)
    [ -n "$LUKS_PASSPHRASE" ] || fail "guix15-luks without a passphrase"
    sfdisk --quiet "$DISK" <<EOF
label: gpt
size=512MiB, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name=esp
size=2GiB, type=0657FD6D-A4AB-43C4-84E5-0933C84B4F4F, name=swap
type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name=root
EOF
    udevadm settle
    mkfs.fat -F 32 -n ESP "$(part 1)"
    mkswap -L swap "$(part 2)"
    # The installer's luks-format-and-open (gnu/installer/parted.scm):
    # `cryptsetup -q luksFormat FILE KEY-FILE`, then open with the key file.
    # Guix's cryptsetup is built --with-default-luks-format=LUKS1, so this
    # is LUKS1 with PBKDF2 (GRUB 2.12, Guix's, has no Argon2).
    key=/tmp/bko-luks-key
    (umask 077; printf '%s' "$LUKS_PASSPHRASE" >$key)
    cryptsetup -q luksFormat "$(part 3)" $key
    cryptsetup open --type luks --key-file $key "$(part 3)" cryptroot
    rm -f $key
    mkfs.btrfs -q -f -L guixroot /dev/mapper/cryptroot
    mount /dev/mapper/cryptroot /mnt
    for s in @ @home @gnu; do btrfs subvolume create "/mnt/$s" >/dev/null; done
    umount /mnt
    mount -o subvol=@ /dev/mapper/cryptroot /mnt
    mkdir -p /mnt/home /mnt/gnu /mnt/boot/efi
    mount -o subvol=@home /dev/mapper/cryptroot /mnt/home
    mount -o subvol=@gnu,compress=zstd /dev/mapper/cryptroot /mnt/gnu
    mount "$(part 1)" /mnt/boot/efi
    ;;
guix15-lvm)
    [ -n "$LUKS_PASSPHRASE" ] || fail "guix15-lvm without a passphrase"
    sfdisk --quiet "$DISK" <<EOF
label: gpt
size=512MiB, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name=esp
size=2GiB, type=0657FD6D-A4AB-43C4-84E5-0933C84B4F4F, name=swap
type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name=crypt
EOF
    udevadm settle
    mkfs.fat -F 32 -n ESP "$(part 1)"
    mkswap -L swap "$(part 2)"
    # LUKS1 as guix15-luks's (the installer's own luksFormat), then LVM in it.
    key=/tmp/bko-luks-key
    (umask 077; printf '%s' "$LUKS_PASSPHRASE" >$key)
    cryptsetup -q luksFormat "$(part 3)" $key
    cryptsetup open --type luks --key-file $key "$(part 3)" cryptroot
    rm -f $key
    pvcreate -q /dev/mapper/cryptroot
    vgcreate -q guixvg /dev/mapper/cryptroot
    lvcreate -q -y -L 10G -n root guixvg
    lvcreate -q -y -L 4G -n home guixvg
    vgscan --mknodes >/dev/null 2>&1 || true
    udevadm settle
    [ -e /dev/mapper/guixvg-root ] && [ -e /dev/mapper/guixvg-home ] || fail "no /dev/mapper/guixvg-root or -home"
    mkfs.ext4 -q -F -L root /dev/mapper/guixvg-root
    mkfs.xfs -q -f -L home /dev/mapper/guixvg-home
    mount /dev/mapper/guixvg-root /mnt
    mkdir -p /mnt/home /mnt/boot/efi
    mount /dev/mapper/guixvg-home /mnt/home
    mount "$(part 1)" /mnt/boot/efi
    ;;
guix15-zfs)
    sfdisk --quiet "$DISK" <<EOF
label: gpt
size=512MiB, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name=esp
size=2GiB, type=0657FD6D-A4AB-43C4-84E5-0933C84B4F4F, name=swap
size=9GiB, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name=root
type=6A898CC3-1DD2-11B2-99A6-080020736631, name=zfs
EOF
    udevadm settle
    mkfs.fat -F 32 -n ESP "$(part 1)"
    mkswap -L swap "$(part 2)"
    mkfs.ext4 -q -F -L root "$(part 3)"
    wipefs -a "$(part 4)"
    mount "$(part 3)" /mnt
    mkdir -p /mnt/boot/efi
    mount "$(part 1)" /mnt/boot/efi
    ;;
*) fail "unknown flavor $FLAVOR" ;;
esac
swapon "$(part 2)"

step "cow-store on /mnt"
herd start cow-store /mnt

root_uuid=$(blkid -s UUID -o value "$(part 3)")
swap_uuid=$(blkid -s UUID -o value "$(part 2)")
mkdir -p /mnt/etc
MAPPED_DEVICES=""
# Additions to the configuration, by flavor (guix15-lvm, guix15-zfs).
MODULES="(use-modules (gnu))"
SERVICE_MODULES="networking ssh"
KERNEL=""
PACKAGES=""
EXTRA_SERVICES=""
HOME_DIR=""
case $FLAVOR in
guix15)
    esp_uuid=$(blkid -s UUID -o value "$(part 1)")
    BOOTLOADER="(bootloader grub-efi-bootloader)
                (targets (list \"/boot/efi\"))"
    FILE_SYSTEMS="(file-system
                   (mount-point \"/\")
                   (device (uuid \"$root_uuid\" 'ext4))
                   (type \"ext4\"))
                 (file-system
                   (mount-point \"/boot/efi\")
                   (device (uuid \"$esp_uuid\" 'fat32))
                   (type \"vfat\"))" ;;
guix15-bios)
    BOOTLOADER="(bootloader grub-bootloader)
                (targets (list \"$DISK\"))"
    FILE_SYSTEMS="(file-system
                   (mount-point \"/\")
                   (device (file-system-label \"guixroot\"))
                   (type \"btrfs\")
                   (options \"subvol=@\"))
                 (file-system
                   (mount-point \"/home\")
                   (device (file-system-label \"guixroot\"))
                   (type \"btrfs\")
                   (options \"subvol=@home\"))
                 (file-system
                   (mount-point \"/gnu\")
                   (device (file-system-label \"guixroot\"))
                   (type \"btrfs\")
                   (options \"subvol=@gnu,compress=zstd\")
                   (needed-for-boot? #t))" ;;
guix15-luks)
    # As the installer writes them (user-partition->mapped-device and
    # ->file-system): the LUKS volume by its UUID, the file systems on it by
    # /dev/mapper/cryptroot, with (dependencies mapped-devices).
    esp_uuid=$(blkid -s UUID -o value "$(part 1)")
    MAPPED_DEVICES="(mapped-devices (list (mapped-device
                                (source (uuid \"$root_uuid\"))
                                (target \"cryptroot\")
                                (type luks-device-mapping))))"
    BOOTLOADER="(bootloader grub-efi-bootloader)
                (targets (list \"/boot/efi\"))"
    FILE_SYSTEMS="(file-system
                   (mount-point \"/\")
                   (device \"/dev/mapper/cryptroot\")
                   (type \"btrfs\")
                   (options \"subvol=@\")
                   (dependencies mapped-devices))
                 (file-system
                   (mount-point \"/home\")
                   (device \"/dev/mapper/cryptroot\")
                   (type \"btrfs\")
                   (options \"subvol=@home\")
                   (dependencies mapped-devices))
                 (file-system
                   (mount-point \"/gnu\")
                   (device \"/dev/mapper/cryptroot\")
                   (type \"btrfs\")
                   (options \"subvol=@gnu,compress=zstd\")
                   (needed-for-boot? #t)
                   (dependencies mapped-devices))
                 (file-system
                   (mount-point \"/boot/efi\")
                   (device (uuid \"$esp_uuid\" 'fat32))
                   (type \"vfat\"))" ;;
guix15-lvm)
    # The LUKS volume first (by its UUID, as guix15-luks's), then the VG in
    # it (lvm-device-mapping: `lvm vgchange -ay guixvg` in the initrd); the
    # initrd opens them in this order, both being needed for /.  The file
    # systems by their /dev/mapper names, as the manual's LVM example.
    esp_uuid=$(blkid -s UUID -o value "$(part 1)")
    MAPPED_DEVICES="(mapped-devices (list (mapped-device
                                (source (uuid \"$root_uuid\"))
                                (target \"cryptroot\")
                                (type luks-device-mapping))
                              (mapped-device
                                (source \"guixvg\")
                                (targets (list \"guixvg-root\" \"guixvg-home\"))
                                (type lvm-device-mapping))))"
    BOOTLOADER="(bootloader grub-efi-bootloader)
                (targets (list \"/boot/efi\"))"
    FILE_SYSTEMS="(file-system
                   (mount-point \"/\")
                   (device \"/dev/mapper/guixvg-root\")
                   (type \"ext4\")
                   (dependencies mapped-devices))
                 (file-system
                   (mount-point \"/home\")
                   (device \"/dev/mapper/guixvg-home\")
                   (type \"xfs\")
                   (dependencies mapped-devices))
                 (file-system
                   (mount-point \"/boot/efi\")
                   (device (uuid \"$esp_uuid\" 'fat32))
                   (type \"vfat\"))"
    MODULES="(use-modules (gnu) (gnu packages linux))"
    PACKAGES="(packages (cons* lvm2 %base-packages))" ;;
guix15-zfs)
    root_uuid=$(blkid -s UUID -o value "$(part 3)")
    esp_uuid=$(blkid -s UUID -o value "$(part 1)")
    BOOTLOADER="(bootloader grub-efi-bootloader)
                (targets (list \"/boot/efi\"))"
    FILE_SYSTEMS="(file-system
                   (mount-point \"/\")
                   (device (uuid \"$root_uuid\" 'ext4))
                   (type \"ext4\"))
                 (file-system
                   (mount-point \"/boot/efi\")
                   (device (uuid \"$esp_uuid\" 'fat32))
                   (type \"vfat\"))"
    # zfs builds its module against linux-libre-lts (its #:linux), so that is
    # the kernel; the module is zfs's "module" output.
    MODULES="(use-modules (gnu) (gnu packages linux) (gnu packages file-systems))"
    SERVICE_MODULES="networking ssh shepherd"
    KERNEL="(kernel linux-libre-lts)
  (kernel-loadable-modules (list (list zfs \"module\")))"
    PACKAGES="(packages (cons* zfs %base-packages))"
    # Guix has no ZFS service (1.5.0, nor the channel's head on 2026-12-01):
    # this one-shot loads the module (by the kernel's modprobe helper, as
    # kernel-module-loader does), imports every pool it finds (none before
    # make-guix.sh makes it) and mounts their datasets where their
    # mountpoint property says.
    EXTRA_SERVICES="(simple-service 'bko-zfs shepherd-root-service-type
                    (list (shepherd-service
                            (provision '(zfs))
                            (requirement '(udev file-systems))
                            (documentation \"Load ZFS, import every pool, mount its datasets.\")
                            (one-shot? #t)
                            (modules \`((ice-9 rdelim) ,@%default-modules))
                            (start #~(lambda _
                                       (let ((modprobe (call-with-input-file
                                                           \"/proc/sys/kernel/modprobe\" read-line)))
                                         (and (zero? (system* modprobe \"zfs\"))
                                              (begin
                                                (system* #\$(file-append zfs \"/sbin/zpool\")
                                                         \"import\" \"-a\" \"-N\")
                                                (zero? (system* #\$(file-append zfs \"/sbin/zfs\")
                                                                \"mount\" \"-a\"))))))))))"
    # On the pool (make-guix.sh makes it): activation must not make it first
    # on /, under the mount.
    HOME_DIR="(create-home-directory? #f)" ;;
esac

step "writing /mnt/etc/config.scm"
cat >/mnt/etc/config.scm <<EOF
;; A BackOtter test guest ($FLAVOR); testvm/guix/install.sh wrote this.
$MODULES
(use-service-modules $SERVICE_MODULES)

(operating-system
  (host-name "$HOST")
  (timezone "UTC")
  (locale "en_US.utf8")
  (keyboard-layout (keyboard-layout "us"))
  $KERNEL
  (kernel-arguments (list "console=tty0" "console=ttyS0,115200n8"))
  (bootloader (bootloader-configuration
                $BOOTLOADER
                (timeout 2)
                (terminal-inputs '(console serial))
                (terminal-outputs '(console serial))
                (serial-unit 0)
                (serial-speed 115200)))
  $MAPPED_DEVICES
  $PACKAGES
  (swap-devices (list (swap-space (target (uuid "$swap_uuid")))))
  (file-systems (cons* $FILE_SYSTEMS
                       %base-file-systems))
  (users (cons (user-account
                 (name "$USERNAME")
                 (comment "BackOtter tester")
                 (group "users")
                 (supplementary-groups '("wheel"))
                 $HOME_DIR
                 (password "$PASSWORD_HASH"))
               %base-user-accounts))
  (services
    (append (list $EXTRA_SERVICES
                  (service dhcpcd-service-type)
                  (service openssh-service-type
                    (openssh-configuration
                      (permit-root-login 'prohibit-password)
                      (password-authentication? #f)
                      (authorized-keys
                        \`(("root" ,(plain-file "root.pub" "$AUTHORIZED_KEY")))))))
            %base-services)))
EOF

step "guix system init"
t0=$(date +%s)
guix system init /mnt/etc/config.scm /mnt
echo "== bko-install: guix system init took $(( $(date +%s) - t0 )) s"

# root's password: activation keeps the hashes of accounts already in
# /etc/shadow (it makes the file on the first boot otherwise, root's empty).
printf 'root:%s:20000:0:99999:7:::\n' "$PASSWORD_HASH" >/mnt/etc/shadow
chmod 600 /mnt/etc/shadow

if [ "$FLAVOR" != guix15-bios ]; then
    # vm-run gives each boot a fresh variable store, with no NVRAM entries:
    # the fallback path too (the guest keeps the install's store in
    # uefi-vars.fd, with Guix's entry, for boots through it).
    mkdir -p /mnt/boot/efi/EFI/BOOT
    cp /mnt/boot/efi/EFI/Guix/grubx64.efi /mnt/boot/efi/EFI/BOOT/BOOTX64.EFI
fi

step "facts"
f=/tmp/facts; rm -rf $f; mkdir -p $f
sys=$(readlink -f /mnt/var/guix/profiles/system | sed 's|^/mnt||')
{
    echo "system: $sys"; ls -l /mnt/var/guix/profiles/
    cat "/mnt$sys/parameters"; echo
} >$f/generations.txt 2>&1 || true
cp -L /mnt/etc/config.scm $f/ 2>/dev/null || true
cp -L /mnt/boot/grub/grub.cfg $f/ 2>/dev/null || true
cp -L "/mnt$sys/etc/os-release" $f/ 2>/dev/null || true
cp -L "/mnt$sys/etc/fstab" $f/ 2>/dev/null || true
sfdisk -d "$DISK" >$f/sfdisk.txt 2>&1 || true
lsblk -o NAME,SIZE,TYPE,FSTYPE,LABEL,UUID,PARTLABEL,MOUNTPOINTS "$DISK" >$f/lsblk.txt 2>&1 || true
findmnt -R /mnt >$f/findmnt.txt 2>&1 || true
case $FLAVOR in guix15-bios|guix15-luks) btrfs subvolume list -a /mnt >$f/subvolumes.txt 2>&1 || true ;; esac
case $FLAVOR in guix15-luks|guix15-lvm)
    cryptsetup luksDump "$(part 3)" >$f/luksdump.txt 2>&1 || true
    ls -la /mnt/boot/grub /mnt/boot/grub/x86_64-efi/load.cfg >$f/boot-grub.txt 2>&1 || true
    cat /mnt/boot/grub/x86_64-efi/load.cfg >$f/load.cfg 2>&1 || true ;;
esac
[ "$FLAVOR" != guix15-lvm ] || { pvs; vgs; lvs -o +devices; } >$f/lvm.txt 2>&1 || true
[ ! -d /mnt/boot/efi/EFI ] || (cd /mnt/boot/efi && find . -type f -exec sha256sum {} +) >$f/esp.txt 2>&1 || true
efibootmgr -v >$f/efibootmgr.txt 2>&1 || true
du -sh /mnt/gnu/store >$f/store-size.txt 2>&1 || true
find /mnt/gnu/store -xdev -type f -links +1 | wc -l >$f/store-hardlinked-files.txt 2>&1 || true
ls /mnt/gnu/store | grep -E -- '-grub(-pc|-efi)?-[0-9]' >$f/store-grubs.txt 2>&1 || true
tar -C $f -cf "$FACTS" .

sync
trap - EXIT
echo BACKOTTER-INSTALL-OK
umount -R /mnt || true
[ "$FLAVOR" != guix15-lvm ] || vgchange -q -an guixvg || true
case $FLAVOR in guix15-luks|guix15-lvm) cryptsetup close cryptroot || true ;; esac
halt
