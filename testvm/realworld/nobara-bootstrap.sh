#!/bin/bash
# Install Nobara 44 (the Desktop ISO of 2026-12-04, Nobara's own Tessel
# desktop) on a real machine from another running Linux (the BackOtter rescue
# stick), the way Nobara's own installer, Calamares 3.3.14-151.fc44 with
# kpmcore 26.08.3 and Nobara's patches, does "Erase disk" with "Encrypt
# system" and everything else left as it was (or, with --fs btrfs, the file
# system set to btrfs and the swap as --swap says), for BackShot1
# (docs/design/nobara.md).  The installer's exec sequence is replayed step by
# step from its settings and module code (the ISO's
# /usr/share/calamares/settings.conf and modules/*.conf, the Python modules
# and the patched C++ partition module, read from Nobara's published
# rpm-sources), and the tools it runs on the live system (sfdisk, mkfs,
# cryptsetup, lvm, rsync, grub2-probe, efibootmgr) are the live system's
# own: the ISO's LiveOS/squashfs.img under a tmpfs overlay, chrooted into,
# as the live session is; the target-side jobs run chrooted into the new
# system, as Calamares's target_env_call does.  As root, on the rescue:
#
#   nobara-bootstrap.sh [--fs ext4|btrfs] [--swap suspend|file] SERIAL ISO KEYS_DIR HOSTNAME
#
#   --fs      the installer's file system drop-down: ext4 (its default, "ext4
#             with LVM") or btrfs, the only other one it offers
#   --swap    its swap drop-down, for btrfs: suspend ("Swap (with
#             Hibernate)", initialSwapChoice, the default) or file ("Swap to
#             file"); ext4 takes only suspend (its swap is a volume)
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       Nobara-44-Desktop-2026-12-04.iso; its sha256 is checked here
#             against the vendor's .sha256sum (Nobara publish no signature)
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the volume's passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at the
#             installer's "Encrypt system" and at each boot until bs1-adopt)
#
# The default is NOT btrfs: partition.conf's defaultFileSystemType is ext4,
# and Nobara's patched partition module turns an ext4 (or xfs) "Erase disk"
# into LVM (its choice reads "ext4 with LVM"), with swap as a volume, not a
# partition.  The disk, as the module's doAutopartition and kpmcore's sfdisk
# backend make it (UEFI, GPT, 512-byte sectors, every start and end on 4 KiB):
#   p1  at 2 MiB, 600 MiB (partition.conf's efi.recommendedSize), GPT name
#       EFI, FAT32 (mkfs.fat -F32 -I, then fatlabel -r: no label), /boot/efi
#   p2  2 GiB, GPT name boot (layoutApply's default label), ext4
#       (mkfs.ext4 -qF, e2label ""), /boot, not encrypted (the patch's
#       /boot exception)
#   p3  to the last usable sector (N-67, its end on 4 KiB), GPT name "Nobara
#       LVM (system, home, rollback)", type 0FC63DAF: LUKS2 (kpmcore's
#       luksFormat: --use-random --sector-size 4096 --key-size 512 --hash
#       sha512, cryptsetup's other defaults), opened as luks-<LUKS UUID>,
#       holding one LVM PV (lvm pvcreate --force)
# nobaralvm (create) then makes the VG nobara_<12 random hex> (4 MiB
# extents) and its volumes root, home, swap and nobara_reserve (read-only,
# not zeroed, tag nobara.rollback.reserve), sized by Nobara's plan
# (NobaraLvmLayout.h: root 45% of the space, between 40 and 96 GiB; the
# reserve root+5%+8 MiB; swap the partition module's suggestion for
# "suspend", 1.1 x the RAM ramp, from this machine's MemTotal; home the
# rest), ext4 root and home labelled nobara_root and nobara_home (with
# metadata_csum), swap labelled swap.  fstab: UUID= lines with the mount
# module's options (ext4 defaults,relatime,nodiscard; the ESP
# defaults,relatime,umask=0077), no /tmp line (the fstab module's SSD test
# reads /sys/block/root for the root volume); crypttab: luks-<UUID>
# UUID=<UUID> none luks,discard,x-initrd.attach; no key file.  nobaralvm
# (configure) writes /etc/lvm/devices/system.devices (lvmdevices --adddev),
# /etc/dracut.conf.d/90-nobara-lvm.conf (lvm, crypt, systemd-cryptsetup and
# the rd.lvm.lv/rd.luks.* words), offline.json and storage.json.  grubcfg
# (overwrite true) writes /etc/default/grub with GRUB_CMDLINE_LINUX_DEFAULT
# 'quiet rhgb rd.lvm.lv=VG/root rd.lvm.lv=VG/swap rd.luks.uuid=U
# rd.luks.options=U=discard,x-initrd.attach splash resume=UUID=<swap>'.
# The bootloader module (sb-shim) calls efibootmgr with grub2-probe's disk
# name still ending in its newline, and the loader path under the
# installer's mount point (both Calamares's own), then grub2-mkconfig;
# shellprocess runs kernel-install for both kernels, grub2-mkconfig, dracut,
# writes the ESP's stub grub.cfg (search for /boot's UUID), removes the
# NVIDIA packages when the machine has no NVIDIA GPU, makes the rescue
# kernel (kernel-manager) and removes /home/liveuser.  The first boot comes
# through the ESP's fallback EFI/BOOT/BOOTX64.EFI (shim, whose fbx64 makes
# the "Fedora" NVRAM entry from EFI/fedora/BOOTX64.CSV).
#
# --fs btrfs (docs/design/nobara.md, "The btrfs layout"): no LVM (the patched
# doAutopartition sets nobaraLvmFileSystem only for ext4 and xfs), and the
# swap is the stock partition module's.  p1 and p2 as above; then
#   p3  to the root's end, GPT name root (layoutApply's default label),
#       type 0FC63DAF: LUKS2 as above, opened as luks-<LUKS UUID>, holding
#       btrfs (mkfs.btrfs --force; btrfs filesystem label "": no label;
#       btrfs check), subvolumes /@ at / and /@home at /home (mount.conf's
#       btrfsSubvolumes), and with --swap file /@swap at /swap
#   p4  --swap suspend: the swap partition, UNENCRYPTED (doAutopartition's
#       createNewPartition, and the patch's swap exception in
#       createPartitions), from the root's end (4 KiB-aligned) to the last
#       usable sector, the suggestion's size (1.1 x the RAM ramp, as for
#       ext4's swap volume), no GPT name, type 0657FD6D, mkswap then
#       swaplabel --label swap; left out when the disk hasn't room for
#       32 GiB + 600 MiB + the swap after the ESP (the installer's rule)
# --swap file: no p4; fstab's job makes /swap/swapfile, 512 MiB of zeros
# (chattr +C +m first: no CoW, no compression), mode 600, mkswap.  The mount
# module mounts the btrfs with mount.conf's options, makes the subvolumes,
# unmounts it and mounts each (subvol=/@,... ; /@swap with the btrfs_swap
# options).  fstab: the btrfs lines name /dev/mapper/luks-<UUID>, pass 0,
# options subvol=/@,defaults,relatime,compress=zstd:1,discard=async,
# X-fstrim.notrim,x-systemd.device-timeout=0 (/@swap: subvol=/@swap,
# defaults,relatime,discard=async,X-fstrim.notrim), swap UUID= or
# /swap/swapfile, and /tmp on a tmpfs when the root's disk is an SSD (here
# the partition's disk is read).  crypttab: the fstab module's padded line,
# luks-<UUID> UUID=<UUID> none luks,discard,x-initrd.attach (no rewrite).
# luksbootkeyfile: /boot is unencrypted, so no key file; dracutlukscfg
# writes /etc/dracut.conf.d/calamares-luks.conf (install_items /etc/crypttab;
# no swap line: the swap isn't LUKS).  nobaralvm (configure) writes only
# offline.json, storage.json {"fs": "btrfs"} and GRUB_DEFAULT=saved.
# grubcfg: GRUB_CMDLINE_LINUX_DEFAULT 'quiet rhgb rd.luks.uuid=U
# rd.luks.options=U=discard,x-initrd.attach splash [resume=UUID=<p4>]', no
# GRUB_ENABLE_CRYPTODISK (/boot is unencrypted: GRUB asks for nothing);
# grub2-mkconfig's 10_linux adds root=UUID=<btrfs> rootflags=subvol=@.
#
# A stock installer-made system: unlocked at boot by the typed passphrase
# (systemd-cryptsetup in dracut's initramfs asks behind Plymouth), no key
# file, no BackShot1 unlock (bs1-adopt adds it afterwards: family S, which
# takes rd.luks.options off GRUB's BLS command line; docs/design/nobara.md,
# G1).  The user "tester" in
# users and wheel, a random password in /root/tester-password; root a random
# password of its own in /root/root-password (setRootPassword true,
# doReusePassword false; both mode 600, printed nowhere); the locale
# en_US.UTF-8, the US keyboard, the time zone Europe/Paris (GeoIP's answer
# stood in for).  Then, for BackShot1 only: root by key only, the fixed host
# key, sshd enabled (installed but preset off in Nobara), avahi enabled (it
# is already).  No network is needed: every installer step is offline.  The
# passphrase is read only by cryptsetup, from KEYS_DIR on its stdin: never
# printed, logged, copied or put on a command line, and checked to be in no
# file of the new system.  Prints BKO-NOBARA-INSTALL-OK.
#
# Where this is not the installer: the live session's swapon of the new swap
# volume (btrfs: partition) is left out (it only puts the live session's pages there);
# /etc/grub.d/30_os-prober is non-executable while the script builds
# (restored after), so the stick and the backup drive aren't listed in the
# new grub.cfg; the live kernel is Nobara's EAC kernel (the ISO's pxeboot
# vmlinuz), so every dracut call Calamares makes without a kernel version
# gets that version here; the machine's MemTotal comes from the stick's
# kernel, not the live one (a 16 GB machine's swap and home may differ by a
# few MiB); SELinux is disabled in the image, so Calamares's chcon calls are
# left out.

set -euo pipefail
USAGE="usage: nobara-bootstrap.sh [--fs ext4|btrfs] [--swap suspend|file] SERIAL ISO KEYS_DIR HOSTNAME"
ISO_SHA256=0d2c5426370645b6590ac785607cc9d7d858dd54385ebc4d987887af2e8124ea
ISO_NAME=Nobara-44-Desktop-2026-12-04.iso
# The installer's layout (doAutopartition, partition.conf, Nobara's patches).
ESP_START_MIB=2
ESP_MIB=600
BOOT_MIB=2048
GPT_TAIL=67
ESP_NAME=EFI
BOOT_NAME=boot
PV_NAME="Nobara LVM (system, home, rollback)"
GUID_ESP=C12A7328-F81F-11D2-BA4B-00A0C93EC93B
GUID_LINUX=0FC63DAF-8483-4772-8E79-3D69D8477DE4
# btrfs: the root partition's default label, the swap partition's type
# (kpmcore's sfdisk typemap), mount.conf's options and subvolumes, the
# fstab module's swap file.
ROOT_NAME=root
GUID_SWAP=0657FD6D-A4AB-43C4-84E5-0933C84B4F4F
BTRFS_OPTS=defaults,relatime,compress=zstd:1,discard=async,X-fstrim.notrim,x-systemd.device-timeout=0
BTRFS_SWAP_OPTS=defaults,relatime,discard=async,X-fstrim.notrim
SWAPFILE_MIB=512
REQUIRED_GIB=32
EFI_ID=fedora
# The image's two kernels; the live session runs the EAC one.
KN=7.3.7-201.nobara.fc44.x86_64
KEAC=7.3.7-201.eac.nobara.fc44.x86_64
DESKTOP=tessel
GREETER_USER=tom_bombadil
# What a person picks in the installer's pages.
TZONE=Europe/Paris
LOCALE=en_US.UTF-8
USERNAME=tester
W=/run/bko-nobara
umask 022    # the installer's: the files written below get its modes

die() { echo "nobara-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# --- The installer's rules, as functions (the unit tests run them) -----------------------

# check_passphrase FILE: its shape, never its bytes: 8 to 512 of them,
# printable ASCII (typed at the boot prompt), no newline.
check_passphrase() {
    local n
    n=$(wc -c <"$1" | tr -d ' ')
    (( n >= 8 && n <= 512 )) || die "$1 is $n bytes: 8 to 512, please"
    [[ $(tail -c 1 "$1" | od -An -tx1 | tr -d ' ') != 0a ]] || die "$1 ends with a newline: it must be printf '%s' PASSPHRASE"
    [[ $(tr -dc '\r\n' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a newline or CR in it"
    [[ $(LC_ALL=C tr -d ' -~' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a character that isn't printable ASCII: it must be typeable at the boot prompt"
}

# last_usable SECTORS: doAutopartition's last usable sector on a GPT disk of
# SECTORS 512-byte sectors: room for a 256-entry backup table (67 sectors),
# then endSectorTo4KAlign (the end sector plus one divisible by 8).
last_usable() {
    local u=$(($1 - GPT_TAIL))
    echo $((u - (u + 1) % 8))
}

# layout_sfdisk SECTORS: the partition table, as sfdisk input (512-byte
# sectors; Calamares's sizes are whole MiB, every start a multiple of 8).
layout_sfdisk() {
    local mib=2048 s1 s2 s3 last
    s1=$((ESP_START_MIB * mib))
    s2=$((s1 + ESP_MIB * mib))
    s3=$((s2 + BOOT_MIB * mib))
    last=$(last_usable "$1")
    echo "label: gpt"
    echo "start=$s1, size=$((ESP_MIB * mib)), type=$GUID_ESP, name=\"$ESP_NAME\""
    echo "start=$s2, size=$((BOOT_MIB * mib)), type=$GUID_LINUX, name=\"$BOOT_NAME\""
    echo "start=$s3, size=$((last - s3 + 1)), type=$GUID_LINUX, name=\"$PV_NAME\""
}

# swap_partition_fits SECTORS SWAP_BYTES: doAutopartition's shouldCreateSwap:
# the space after the ESP (to the last usable sector) is more than
# requiredStorage + 600 MiB + the swap.
swap_partition_fits() {
    local first=$(( (ESP_START_MIB + ESP_MIB) * 2048 ))
    (( ($(last_usable "$1") - first + 1) * 512 > REQUIRED_GIB * 1073741824 + 600 * 1048576 + $2 ))
}

# btrfs_root_end SECTORS SWAP_BYTES: the root partition's last sector:
# doAutopartition's lastSectorForRoot, the last usable sector less the swap
# (SWAP_BYTES / 512 + 1 sectors), its end on 4 KiB; with no swap partition
# (SWAP_BYTES 0) the last usable sector.
btrfs_root_end() {
    local last x
    last=$(last_usable "$1")
    if (( $2 == 0 )); then echo "$last"; return 0; fi
    x=$((last - ($2 / 512 + 1)))
    echo $((x - (x + 1) % 8))
}

# layout_btrfs_sfdisk SECTORS SWAP_BYTES: the btrfs choice's partition table:
# the ESP and /boot as for ext4, the root (GPT name root) to btrfs_root_end,
# and with SWAP_BYTES > 0 the swap partition after it to the last usable
# sector (no GPT name: partition.conf sets no swapPartitionName).
layout_btrfs_sfdisk() {
    local mib=2048 s1 s2 s3 end
    s1=$((ESP_START_MIB * mib))
    s2=$((s1 + ESP_MIB * mib))
    s3=$((s2 + BOOT_MIB * mib))
    end=$(btrfs_root_end "$1" "$2")
    echo "label: gpt"
    echo "start=$s1, size=$((ESP_MIB * mib)), type=$GUID_ESP, name=\"$ESP_NAME\""
    echo "start=$s2, size=$((BOOT_MIB * mib)), type=$GUID_LINUX, name=\"$BOOT_NAME\""
    echo "start=$s3, size=$((end - s3 + 1)), type=$GUID_LINUX, name=\"$ROOT_NAME\""
    if (( $2 > 0 )); then echo "start=$((end + 1)), size=$(( $(last_usable "$1") - end )), type=$GUID_SWAP"; fi
}

# swap_suggestion RAM_BYTES: the partition module's swapSuggestion for
# initialSwapChoice suspend (FullSwap: no 8 GiB cap, no 10% cap): twice the
# RAM up to 4 GiB, 8 GiB up to 8 GiB, the RAM above; times 1.1, rounded
# (qRound64: half up).
swap_suggestion() {
    local ram=$1 gib=1073741824 s
    if (( ram <= 4 * gib )); then s=$((ram * 2))
    elif (( ram <= 8 * gib )); then s=$((8 * gib))
    else s=$ram; fi
    echo $(( (s * 11 + 5) / 10 ))
}

# lvm_plan PV_BYTES SWAP_BYTES REQUIRED_BYTES: NobaraLvm::plan
# (core/NobaraLvmLayout.h) for the raw partition's bytes: "ROOT HOME RESERVE
# SWAP", or nothing and status 1 where the installer sets nobaraLvmError
# (its Next button stays off).
lvm_plan() {
    local pv=$1 sw=$2 req=$3 mib=1048576 gib=1073741824 e=4194304 s avail min x root res
    s=$(( (sw + e - 1) / e * e ))
    (( pv > 64 * mib + s )) || return 1
    avail=$(( (pv - 64 * mib - s) / e * e ))
    min=$(( req > 40 * gib ? req : 40 * gib ))
    min=$(( (min + e - 1) / e * e ))
    x=$(( avail * 45 / 100 ))
    (( x < 96 * gib )) || x=$((96 * gib))
    x=$(( x / e * e ))
    root=$(( min > x ? min : x ))
    res=$(( (root * 105 / 100 + 8 * mib + e - 1) / e * e ))
    (( avail >= root + res + 4 * gib )) || return 1
    echo "$root $((avail - root - res)) $res $s"
}

# kernel_params VG LUKS_UUID: nobaralvm's nobaraLvmKernelParams.
kernel_params() {
    printf 'rd.lvm.lv=%s/root rd.lvm.lv=%s/swap rd.luks.uuid=%s rd.luks.options=%s=discard,x-initrd.attach\n' "$1" "$1" "$2" "$2"
}

# btrfs_kernel_params LUKS_UUID: grubcfg's cryptdevice_params for a claimed
# LUKS root under dracut (no nobaraLvmKernelParams, no key file word: no
# mkinitcpio systemd hook).
btrfs_kernel_params() {
    printf 'rd.luks.uuid=%s rd.luks.options=%s=discard,x-initrd.attach\n' "$1" "$1"
}

# fstab_disk_name DEVICE: the fstab module's disk_name_for_partition (the
# root volume's /dev/VG/root gives "root").
fstab_disk_name() {
    case ${1##*/} in
        nvme*|mmcblk*) printf '%s\n' "${1##*/}" | sed 's/p[0-9][0-9]*$//' ;;
        *) printf '%s\n' "${1##*/}" | sed 's/[0-9]*$//' ;;
    esac
}
# disk_ssd SYS_BLOCK DISK: yes when SYS_BLOCK/DISK/queue/rotational says 0.
disk_ssd() {
    if [[ -f $1/$2/queue/rotational && $(cat "$1/$2/queue/rotational") == 0 ]]; then echo yes; else echo no; fi
}

# fstab_line DEVICE MOUNTPOINT FS OPTIONS CHECK, crypttab_line NAME DEVICE
# PASSWORD OPTIONS: the fstab module's print_fstab_line and
# print_crypttab_line (Python's "{:41} {:<14} {:<7} {:<10} 0 {}" and
# "{:21} {:<45} {} {}").
fstab_line() { printf '%-41s %-14s %-7s %-10s 0 %s\n' "$1" "$2" "$3" "$4" "$5"; }
crypttab_line() { printf '%-21s %-45s %s %s\n' "$1" "$2" "$3" "$4"; }

# fstab_text ESP_UUID BOOT_UUID ROOT_UUID HOME_UUID SWAP_UUID ROOT_SSD:
# /etc/fstab: globalstorage's partitions after nobaralvm (the ESP, /boot,
# the LUKS container, which has no mount point and no line, the root, home
# and swap volumes), each with the mount module's options for its mount
# point (none for swap: defaults); /tmp on a tmpfs only when the root's
# disk is an SSD.
fstab_header() {
    cat <<'EOF'
# /etc/fstab: static file system information.
#
# Use 'blkid' to print the universally unique identifier for a device; this may
# be used with UUID= as a more robust way to name devices that works even if
# disks are added and removed. See fstab(5).
#
# <file system>             <mount point>  <type>  <options>  <dump>  <pass>
EOF
}
fstab_text() {
    fstab_header
    fstab_line "UUID=$1" /boot/efi vfat defaults,relatime,umask=0077 2
    fstab_line "UUID=$2" /boot ext4 defaults,relatime,nodiscard 2
    fstab_line "UUID=$3" / ext4 defaults,relatime,nodiscard 1
    fstab_line "UUID=$4" /home ext4 defaults,relatime,nodiscard 2
    fstab_line "UUID=$5" swap swap defaults 0
    if [[ $6 == yes ]]; then fstab_line tmpfs /tmp tmpfs defaults,relatime,mode=1777 0; fi
}

# fstab_btrfs_text ESP_UUID BOOT_UUID MAPPER SWAP_UUID SWAPFILE ROOT_SSD: the
# btrfs choice's /etc/fstab, globalstorage's partitions in disk order: the
# ESP, /boot, the root, whose line becomes one per subvolume (mount's
# btrfsSubvolumes: /, /home, and /swap with SWAPFILE yes), named by its LUKS
# mapping, pass 0; the swap partition (SWAP_UUID, empty for none); then
# the swap file the fstab module adds (SWAPFILE yes); /tmp as fstab_text.
fstab_btrfs_text() {
    fstab_header
    fstab_line "UUID=$1" /boot/efi vfat defaults,relatime,umask=0077 2
    fstab_line "UUID=$2" /boot ext4 defaults,relatime,nodiscard 2
    fstab_line "/dev/mapper/$3" / btrfs "subvol=/@,$BTRFS_OPTS" 0
    fstab_line "/dev/mapper/$3" /home btrfs "subvol=/@home,$BTRFS_OPTS" 0
    if [[ $5 == yes ]]; then fstab_line "/dev/mapper/$3" /swap btrfs "subvol=/@swap,$BTRFS_SWAP_OPTS" 0; fi
    if [[ -n $4 ]]; then fstab_line "UUID=$4" swap swap defaults 0; fi
    if [[ $5 == yes ]]; then fstab_line /swap/swapfile swap swap defaults 0; fi
    if [[ $6 == yes ]]; then fstab_line tmpfs /tmp tmpfs defaults,relatime,mode=1777 0; fi
}

CRYPTTAB_HEADER='# /etc/crypttab: mappings for encrypted partitions.
#
# Each mapped device will be created in /dev/mapper, so your /etc/fstab
# should use the /dev/mapper/<name> paths for encrypted devices.
#
# See crypttab(5) for the supported syntax.
#
# NOTE: You need not list your root (/) partition here, but it must be set up
#       beforehand by the initramfs (/etc/mkinitcpio.conf). The same applies
#       to encrypted swap, which should be set up with mkinitcpio-openswap
#       for resume support.
#
# <name>               <device>                         <password> <options>'

# crypttab_text MAPPER LUKS_UUID: the fstab module's /etc/crypttab: the
# container's line, Nobara's patch for a claimed LVM PV (password none,
# luks,discard,x-initrd.attach).
crypttab_text() {
    printf '%s\n' "$CRYPTTAB_HEADER"
    crypttab_line "$1" "UUID=$2" none luks,discard,x-initrd.attach
}

# crypttab_rewrite FILE MAPPER LUKS_UUID: FILE as nobaralvm's configure
# leaves it: the one line whose first field is MAPPER rewritten with single
# spaces (exactly one such line, or status 1), every line ended by a newline.
crypttab_rewrite() {
    awk -v m="$2" -v u="$3" '
        $1 == m { print m " UUID=" u " none luks,discard,x-initrd.attach"; hits++; next }
        { print }
        END { exit hits != 1 }' "$1"
}

# dracut_lvm_conf VG LUKS_UUID: nobaralvm's 90-nobara-lvm.conf.
dracut_lvm_conf() {
    printf 'add_dracutmodules+=" lvm crypt systemd-cryptsetup "\nadd_drivers+=" dm_snapshot "\nkernel_cmdline+=" %s "\n' \
        "$(kernel_params "$1" "$2")"
}

# dracut_luks_conf: dracutlukscfg's /etc/dracut.conf.d/calamares-luks.conf
# for an encrypted root with an unencrypted /boot and no LUKS swap.
dracut_luks_conf() {
    printf '# Configuration file automatically written by the Calamares system installer\n'
    printf '# (This file is written once at install time and should be safe to edit.)\n'
    printf '# Enables support for LUKS full disk encryption with single sign on from GRUB.\n\n'
    printf '# force installing /etc/crypttab even if hostonly="no"\ninstall_items+=" /etc/crypttab "\n'
}

# grub_default_text KERNEL_PARAMS SWAP_UUID PLYMOUTH DISTRIBUTOR: grubcfg's
# /etc/default/grub (overwrite true): its defaults in key order (the
# module's configuration reaches Python as a QVariantMap, so sorted), then
# the command line (kernel_params, nobaraLvmKernelParams, splash with
# Plymouth, resume= for the swap volume) and the distributor.  No
# GRUB_ENABLE_CRYPTODISK: the root volume carries no luksMapperName (and
# with btrfs, /boot is unencrypted).  btrfs: btrfs_kernel_params, and
# SWAP_UUID empty with a swap file (no resume=).
grub_default_text() {
    local cmd="quiet rhgb $1"
    [[ $3 != yes ]] || cmd="$cmd splash"
    [[ -z $2 ]] || cmd="$cmd resume=UUID=$2"
    printf "GRUB_DEFAULT='saved'\nGRUB_DISABLE_RECOVERY='true'\nGRUB_DISABLE_SUBMENU='true'\nGRUB_ENABLE_BLSCFG='true'\n"
    printf "GRUB_TERMINAL_OUTPUT='console'\nGRUB_TIMEOUT='5'\nGRUB_CMDLINE_LINUX_DEFAULT='%s'\nGRUB_DISTRIBUTOR='%s'\n" "$cmd" "$4"
}

# vconsole_rewrite FILE LAYOUT: the keyboard module's /etc/vconsole.conf:
# the KEYMAP line becomes KEYMAP=LAYOUT (unquoted), the rest kept; appended
# when there is none.
vconsole_rewrite() {
    awk -v k="$2" '/^KEYMAP=/ { print "KEYMAP=" k; done = 1; next } { print } END { if (!done) print "KEYMAP=" k }' "$1"
}

# x11_keyboard_text LAYOUT: the keyboard module's 00-keyboard.conf: the
# layout, the XkbVariant line it always writes (empty: no variant), no
# model and no options.
x11_keyboard_text() {
    printf '# Read and parsed by systemd-localed. It'"'"'s probably wise not to edit this file\n# manually too freely.\n'
    printf 'Section "InputClass"\n        Identifier "system-keyboard"\n        MatchIsKeyboard "on"\n'
    printf '        Option "XkbLayout" "%s"\n        Option "XkbVariant" ""\nEndSection\n' "$1"
}

# locale_conf_text LOCALE: localecfg's /etc/locale.conf (and
# /etc/default/locale): the locale module's localeConf, a QVariantMap, so
# in key order, every key LOCALE.
locale_conf_text() {
    local k
    for k in LANG LC_ADDRESS LC_IDENTIFICATION LC_MEASUREMENT LC_MONETARY LC_NAME LC_NUMERIC LC_PAPER LC_TELEPHONE LC_TIME; do
        printf '%s=%s\n' "$k" "$1"
    done
}

# hosts_text HOSTNAME: the users module's /etc/hosts.
hosts_text() {
    printf '# Standard host addresses\n127.0.0.1  localhost\n::1        localhost ip6-localhost ip6-loopback\nff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n'
    printf '# This host address\n127.0.1.1  %s\n' "$1"
}

# nvidia_gpu PCI_DEVICES_DIR: the welcome module's nobara.nvidia: 1 when a
# device there is NVIDIA's (vendor 0x10de) display controller (class
# 0x03...), else empty (and shellprocess removes the NVIDIA packages).
nvidia_gpu() {
    local d
    for d in "$1"/*; do
        [[ -r $d/vendor && -r $d/class ]] || continue
        if [[ $(cat "$d/vendor") == 0x10de && $(cat "$d/class") == 0x03* ]]; then echo 1; return 0; fi
    done
    return 0
}

# efi_partno DRIVE: the bootloader module's partition number from
# grub2-probe -t drive's output (with its newline): the first run of digits
# after the comma that something follows, e.g. "(hd0,gpt1)" gives 1.
efi_partno() {
    local s=${1//[()]/}
    s=${s#*,}
    [[ $s =~ ([0-9]+)[^0-9] ]] && echo "${BASH_REMATCH[1]}"
}

# greetd_command ROOT DE_COMMAND: the displaymanager module's greeter for
# greetd: gtkgreet under cage (with displaymanager.conf's
# greeter_css_location), tuigreet, ddlm, else agreety.
greetd_command() {
    if [[ -e $1/usr/bin/gtkgreet && -e $1/usr/bin/cage ]]; then echo "cage -d -s -- gtkgreet -s /etc/greetd/style.css"
    elif [[ -e $1/usr/bin/tuigreet ]]; then echo "tuigreet --remember --time --issue --asterisks --cmd $2"
    elif [[ -e $1/usr/bin/ddlm ]]; then echo "ddlm --target $2"
    else echo "agreety --cmd $2"; fi
}

# Python of the installer's own, run with "${PY[@]}" (the live system's
# python3 here; the tests' python3).
PY=(python3)

# greetd_config FILE USER COMMAND: the displaymanager module's DMgreetd
# config_load, set_autologin (no autologin) and config_write on FILE.
greetd_config() {
    "${PY[@]}" - "$@" <<'PY'
import os, sys, tomllib
path, user, command = sys.argv[1:4]
data = {}
if os.path.exists(path):
    with open(path, "rb") as f:
        data = tomllib.load(f)
data["terminal"] = dict(vt="next")
if not data.get("default_session", None):
    data["default_session"] = {}
data["default_session"]["user"] = user
data["default_session"]["command"] = command
data.pop("initial_session", None)

def value(v):
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, (int, float)):
        return str(v)
    if isinstance(v, (list, tuple)):
        return "[" + ", ".join(value(x) for x in v) + "]"
    text = str(v).replace("\\", "\\\\").replace('"', '\\"')
    return '"' + text.replace("\n", "\\n") + '"'

lines, tables = [], []
for key, v in data.items():
    if isinstance(v, dict):
        tables.append((key, v))
    else:
        lines.append(f"{key} = {value(v)}")
for name, table in tables:
    if lines:
        lines.append("")
    lines.append(f"[{name}]")
    for key, v in table.items():
        lines.append(f"{key} = {value(v)}")
with open(path, "w") as f:
    f.write("\n".join(lines) + "\n")
PY
}

# nobaralvm_files ROOT VG PV ROOT_BYTES HOME_BYTES RESERVE_BYTES SWAP_BYTES:
# nobaralvm's configure, its files: offline.json, storage.json
# (nobaraLvmCreated as globalstorage gives it back, a QVariantMap: keys in
# order) and /etc/default/grub's GRUB_DEFAULT=saved.  nobaralvm_files ROOT
# alone: the btrfs choice's (nobaraGuidedStorage with nothing created:
# storage.json {"fs": "btrfs"}).
nobaralvm_files() {
    "${PY[@]}" - "$@" <<'PY'
import json, re, sys
from pathlib import Path
root = Path(sys.argv[1])
created = None
if len(sys.argv) > 2:
    plan = dict(rootBytes=int(sys.argv[4]), homeBytes=int(sys.argv[5]), reserveBytes=int(sys.argv[6]), swapBytes=int(sys.argv[7]))
    created = dict(sorted(dict(vg=sys.argv[2], pv=sys.argv[3], fs="ext4", encrypted=True, **plan).items()))
policy = root / "etc/nobara-updater/offline.json"
policy.parent.mkdir(parents=True, exist_ok=True)
settings = json.loads(policy.read_text()) if policy.exists() else {}
settings["require_offline_recovery"] = True
policy.write_text(json.dumps(settings, indent=2) + "\n")
(policy.parent / "storage.json").write_text(json.dumps(created or {"fs": "btrfs"}, indent=2) + "\n")
defaults = root / "etc/default/grub"
text = defaults.read_text() if defaults.exists() else ""
text = re.sub(r"(?m)^\s*GRUB_DEFAULT=.*\n?", "", text)
defaults.write_text(text.rstrip() + "\nGRUB_DEFAULT=saved\n")
PY
}

# --- Arguments --------------------------------------------------------------------------
FS=ext4 SWAP=suspend
while [[ $# -gt 0 && $1 == --* ]]; do
    case $1 in
    --fs) [[ $# -ge 2 ]] || die "$USAGE"; FS=$2; shift 2 ;;
    --swap) [[ $# -ge 2 ]] || die "$USAGE"; SWAP=$2; shift 2 ;;
    *) die "$USAGE" ;;
    esac
done
[[ $FS == ext4 || $FS == btrfs ]] || die "--fs takes ext4 or btrfs (the installer's two), not \"$FS\""
[[ $SWAP == suspend || $SWAP == file ]] || die "--swap takes suspend or file, not \"$SWAP\""
[[ $FS == btrfs || $SWAP == suspend ]] || die "--swap $SWAP is for --fs btrfs: ext4's swap is a volume of the installer's LVM layout"
[[ $# -eq 4 ]] || die "$USAGE"
SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
[[ $EUID -eq 0 ]] || die "run it as root"
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
[[ -s $ISO ]] || die "no $ISO"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
KEY=$KEYS/disk-passphrase
check_passphrase "$KEY"
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot losetup cryptsetup vgchange pvs swapoff find realpath cmp od; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true

step "checking $(basename "$ISO")"
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256 ($ISO_NAME)"

# The disk, by serial and nothing else: not USB, nor the one holding the ISO
# or the keys (the backup drive), nor the stick's.  Each check fails closed.
# on_disk SOURCE WHAT: dies if findmnt's SOURCE (a btrfs "[/subvol]" cut
# off) is on $DISK.  A source that is no block device (tmpfs, a network
# file system) is on no disk; a block device is on the disks under it
# (all of them: an md array or an LV may sit on several), a loop device on
# the one holding its backing file.
on_disk() {
    local s=${1%%\[*} d t l bf
    [[ -n $s ]] || die "can't tell what $2 is mounted from"
    [[ -b $s ]] || return 0
    d=$(lsblk -snlpo NAME,TYPE "$s" | awk '$2 == "disk" || $2 == "loop" { print $2, $1 }') ||
        die "lsblk can't tell which disk holds $2 ($s)"
    [[ -n $d ]] || die "can't tell which disk holds $2 ($s)"
    while read -r t l; do
        if [[ $t == disk ]]; then [[ $l != "$DISK" ]] || die "$2 is on $DISK"; continue; fi
        bf=$(losetup -nO BACK-FILE "$l" | sed 's/[[:space:]]*$//') && [[ $bf == /* ]] ||
            die "can't tell what file backs $l ($2)"
        bf=$(findmnt -nro SOURCE --target "$bf") || die "findmnt can't tell what holds $l's backing file ($2)"
        on_disk "$bf" "$2"
    done <<<"$d"
}
disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$SERIAL" '$2 == "disk" && $3 == s { print $1 }')
[[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] || die "not exactly one disk has serial $SERIAL (found: $(paste -sd ' ' - <<<"${disks:-none}"))"
DISK=$disks
[[ $(lsblk -dno TRAN "$DISK" | tr -d ' ') != usb ]] || die "$DISK (serial $SERIAL) is a USB disk"
for p in "$ISO" "$KEYS"; do
    src=$(findmnt -nro SOURCE --target "$p") || die "findmnt can't tell what holds $p"
    on_disk "$src" "$p"
done
if src=$(findmnt -nro SOURCE /cdrom 2>/dev/null) && [[ -n $src ]]; then on_disk "$src" "the stick"; fi
mps=$(lsblk -nro MOUNTPOINTS "$DISK") || die "lsblk can't list what is mounted from $DISK"
if grep -q . <<<"$mps"; then die "something on $DISK is mounted"; fi
part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }
ESP=$(part 1) BOOTP=$(part 2) PVP=$(part 3) SWAPP=""
lss=$(blockdev --getss "$DISK")
[[ $lss == 512 ]] || die "$DISK has $lss-byte logical sectors: this replay of the installer's layout knows only 512"
sectors=$(blockdev --getsz "$DISK")

# The installer's plan, before anything is written: the swap from this
# machine's RAM, the volumes from the partition the layout gives the PV.
ram=$(awk '$1 == "MemTotal:" { print $2 }' /proc/meminfo)
[[ $ram =~ ^[0-9]+$ ]] || die "no MemTotal in /proc/meminfo"
ram=$((ram * 1024))
SWAP_SUGGESTED=$(swap_suggestion "$ram")
if [[ $FS == ext4 ]]; then
    pv_sectors=$(layout_sfdisk "$sectors" | sed -n '4s/.* size=\([0-9]*\),.*/\1/p')
    plan=$(lvm_plan $((pv_sectors * 512)) "$SWAP_SUGGESTED" $((REQUIRED_GIB * 1073741824))) ||
        die "$DISK ($((sectors / 2097152)) GiB) can't hold the installer's LVM layout (its Next button stays off); it needs about 98 GiB"
    read -r ROOT_B HOME_B RESERVE_B SWAP_B <<<"$plan"
    echo "plan: root=$ROOT_B home=$HOME_B reserve=$RESERVE_B swap=$SWAP_B (MemTotal $ram B, suggested swap $SWAP_SUGGESTED B, PV partition $((pv_sectors * 512)) B)"
else
    # The welcome module's requiredStorage; with btrfs the partition module
    # needs nothing more (its swap partition is left out without room).
    (( sectors * 512 >= REQUIRED_GIB * 1073741824 )) || die "$DISK ($((sectors / 2097152)) GiB) is under welcome.conf's requiredStorage ($REQUIRED_GIB GiB)"
    SWAP_B=0
    if [[ $SWAP == suspend ]]; then
        if swap_partition_fits "$sectors" "$SWAP_SUGGESTED"; then SWAP_B=$SWAP_SUGGESTED SWAPP=$(part 4)
        else echo "no room for the swap partition ($SWAP_SUGGESTED B): the installer makes none"; fi
    fi
    root_end=$(btrfs_root_end "$sectors" "$SWAP_B")
    if [[ $SWAP == file ]]; then swapdesc="file /swap/swapfile ($SWAPFILE_MIB MiB)"
    elif [[ -n $SWAPP ]]; then swapdesc="partition $(( ($(last_usable "$sectors") - root_end) * 512 )) B, unencrypted"
    else swapdesc=none; fi
    echo "plan: btrfs root partition $(( (root_end - (ESP_START_MIB + ESP_MIB + BOOT_MIB) * 2048 + 1) * 512 )) B, swap $swapdesc (MemTotal $ram B, suggested swap $SWAP_SUGGESTED B)"
fi

# --- The live system: the ISO's squashfs under a tmpfs, chrooted into -----------------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.  The target is mounted inside the live root, at the
# installer's /tmp/calamares-root-*, so the live tools see it.
MAP="" VG="" OSPROBER_MODE=""
in_chroot_procs() {
    local p r
    for p in /proc/[0-9]*; do
        r=$(readlink "$p/root" 2>/dev/null) || continue
        [[ $r == "$W"/* ]] && echo "${p#/proc/}"
    done
    return 0
}
teardown() {
    local pids
    findmnt -rn "$W" >/dev/null || return 0
    pids=$(in_chroot_procs)
    if [[ -n $pids ]]; then
        echo "stopping $(wc -w <<<"$pids") processes left in the chroots"
        # shellcheck disable=SC2086
        kill $pids 2>/dev/null || true
        sleep 2
        pids=$(in_chroot_procs)
        # shellcheck disable=SC2086
        [[ -z $pids ]] || kill -9 $pids 2>/dev/null || true
    fi
    umount -R "$W" 2>/dev/null || umount -R -l "$W" || true
}
# release_lvm: the VG's volumes deactivated (the swap first, should anything
# have it), so the LUKS mapping under them can close.
release_lvm() {
    local n
    [[ -n $VG ]] || return 0
    for n in /dev/"$VG"/*; do [[ ! -e $n ]] || swapoff "$n" 2>/dev/null || true; done
    vgchange -q -a n "$VG" >/dev/null 2>&1 || vgchange -q -a n "$VG"
}
cleanup() {
    set +e
    teardown
    release_lvm
    if [[ -n $MAP && -e /dev/mapper/$MAP ]]; then cryptsetup close "$MAP"; fi
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "nobara-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-nobara "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
SQFS=$W/iso/LiveOS/squashfs.img
[[ -f $SQFS && -f $W/iso/images/pxeboot/vmlinuz ]] || die "$ISO has no LiveOS/squashfs.img or images/pxeboot/vmlinuz"
mount -t squashfs -o loop,ro "$SQFS" "$W/lower"
SQ=$W/lower L=$W/live
[[ -d $SQ/usr/lib/modules ]] || die "LiveOS/squashfs.img isn't a plain root file system (no usr/lib/modules)"
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
grep -qx 'ID=nobara' "$L/usr/lib/os-release" && grep -qx 'VERSION_ID=44' "$L/usr/lib/os-release" ||
    die "the ISO's live root isn't Nobara 44"
grep -qx 'branding: nobara_branding' "$L/usr/share/calamares/settings.conf" || die "the ISO's live root has no Nobara Calamares settings"
echo "image: $(. "$L/usr/lib/os-release" && echo "$NAME $VERSION_ID"), $ISO_NAME"
# The live kernel: the one whose vmlinuz is the ISO's pxeboot kernel.
LIVE_KVER=""
for k in "$KN" "$KEAC"; do
    [[ -s $SQ/usr/lib/modules/$k/vmlinuz ]] || die "the image has no kernel $k"
    if cmp -s "$SQ/usr/lib/modules/$k/vmlinuz" "$W/iso/images/pxeboot/vmlinuz"; then LIVE_KVER=$k; fi
done
[[ -n $LIVE_KVER ]] || die "neither of the image's kernels is the ISO's images/pxeboot/vmlinuz"
echo "the live session's kernel (uname -r for its dracut calls): $LIVE_KVER"
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mountpoint -q "$L/sys/firmware/efi/efivars" || mount -t efivarfs efivarfs "$L/sys/firmware/efi/efivars"
mount -t tmpfs -o mode=0755 run "$L/run"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; mount --make-rslave "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
live() { chroot "$L" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C LVM_SUPPRESS_FD_WARNINGS=1 "$@"; }
PY=(live python3)
for t in sfdisk mkfs.fat fatlabel fsck.fat mkfs.ext4 e2label e2fsck tune2fs cryptsetup lvm lvmdevices mkswap blkid udevadm \
    rsync systemd-machine-id-setup systemctl grub2-probe efibootmgr python3; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done
[[ -x $L/usr/lib/nobara-desktops/nobara-desktops ]] || die "the live root has no /usr/lib/nobara-desktops/nobara-desktops"
DISTRIBUTOR=$(awk '$1 == "bootloaderEntryName:" { gsub(/"/, "", $2); print $2; exit }' "$L"/usr/share/calamares/branding/nobara_branding/branding.desc)
[[ $DISTRIBUTOR == Nobara ]] || die "the branding's bootloaderEntryName is \"$DISTRIBUTOR\", not Nobara"
req=$(awk '$1 == "requiredStorage:" { print $2; exit }' "$L/usr/share/calamares/modules/welcome.conf")
[[ $req == "$REQUIRED_GIB" ]] || die "welcome.conf's requiredStorage is \"$req\", not $REQUIRED_GIB"
grep -qx 'defaultFileSystemType:  "ext4"' "$L/usr/share/calamares/modules/partition.conf" ||
    die "partition.conf's defaultFileSystemType isn't ext4: the layout below isn't the installer's"
if [[ $FS == btrfs ]]; then
    # The settings the btrfs replay follows, as the ISO has them.
    for t in mkfs.btrfs btrfs swaplabel chattr; do
        live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
    done
    for want in 'availableFileSystemTypes:  ["ext4","btrfs"]' 'initialSwapChoice: suspend' \
        '    - suspend   # At least main memory size' '    - file      # To swap file instead of partition'; do
        grep -qxF "$want" "$L/usr/share/calamares/modules/partition.conf" || die "partition.conf has no line \"$want\": the btrfs layout below isn't the installer's"
    done
    ! grep -qE '^[[:space:]]*swapPartitionName:' "$L/usr/share/calamares/modules/partition.conf" ||
        die "partition.conf names the swap partition: the btrfs layout below leaves it unnamed"
    for want in '    - mountPoint: /' '      subvolume: /@' '    - mountPoint: /home' '      subvolume: /@home' \
        'btrfsSwapSubvol: /@swap' "      options: [ ${BTRFS_OPTS//,/, } ]" "      options: [ ${BTRFS_SWAP_OPTS//,/, } ]"; do
        grep -qxF "$want" "$L/usr/share/calamares/modules/mount.conf" || die "mount.conf has no line \"$want\": the btrfs layout below isn't the installer's"
    done
fi

# --- partition: erase, the table, the file systems, LUKS, the PV ----------------------
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
# What is open on the disk, deepest first: swap, volume groups, LUKS.
for n in $(lsblk -lnpo NAME "$DISK"); do swapoff "$n" 2>/dev/null || true; done
for vg in $(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 == "crypt" || $2 == "part" { print $1 }' |
            xargs -r pvs --noheadings -o vg_name 2>/dev/null | awk 'NF { print $1 }' | sort -u); do
    vgchange -q -a n "$vg" >/dev/null
done
for m in $(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 == "crypt" { print $1 }' | sort -r); do cryptsetup close "$m"; done
lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 == "disk" || $2 == "part" { print $1 }' | sort -r | xargs wipefs -aq
# Zero the first 4 MiB and the last 1 MiB (old GPT backup header, signatures).
dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none
blockdev --rereadpt "$DISK" 2>/dev/null || true
udevadm settle

if [[ $FS == ext4 ]]; then
    step "partitioning: $ESP_NAME ${ESP_MIB} MiB at ${ESP_START_MIB} MiB, $BOOT_NAME ${BOOT_MIB} MiB, \"$PV_NAME\" to sector $(last_usable "$sectors")"
    layout_sfdisk "$sectors" | live sfdisk --quiet --wipe always "$DISK"
else
    step "partitioning: $ESP_NAME ${ESP_MIB} MiB at ${ESP_START_MIB} MiB, $BOOT_NAME ${BOOT_MIB} MiB, $ROOT_NAME to sector $root_end$([[ -z $SWAPP ]] || echo ", swap to sector $(last_usable "$sectors")")"
    layout_btrfs_sfdisk "$sectors" "$SWAP_B" | live sfdisk --quiet --wipe always "$DISK"
fi
udevadm settle
for _ in $(seq 20); do [[ -b $ESP && -b $BOOTP && -b $PVP ]] && break; sleep 1; udevadm settle; done
[[ -b $ESP && -b $BOOTP && -b $PVP ]] || die "no $ESP, $BOOTP and $PVP after partitioning"
if [[ -n $SWAPP ]]; then
    for _ in $(seq 20); do [[ -b $SWAPP ]] && break; sleep 1; udevadm settle; done
    [[ -b $SWAPP ]] || die "no $SWAPP after partitioning"
fi
for p in "$ESP" "$BOOTP" "$PVP" ${SWAPP:+"$SWAPP"}; do dd if=/dev/zero of="$p" bs=1M count=4 conv=fsync status=none; done

step "file systems, LUKS2 and $([[ $FS == ext4 ]] && echo "the PV" || echo "btrfs"), with the live system's tools (kpmcore's commands)"
live mkfs.fat -F32 -I -v "$ESP" >/dev/null
live fatlabel "$ESP" -r >/dev/null
live fsck.fat -a -w -v "$ESP" >/dev/null
live mkfs.ext4 -qF "$BOOTP"
live e2label "$BOOTP" ""
live e2fsck -f -y -v "$BOOTP" >/dev/null
live cryptsetup --use-random --sector-size 4096 --key-size 512 --hash sha512 --batch-mode --force-password --type luks2 \
    luksFormat --key-file=- "$PVP" <"$KEY"
LUKS_UUID=$(live cryptsetup luksUUID "$PVP")
[[ $LUKS_UUID =~ ^[0-9a-f-]{36}$ ]] || die "$PVP's LUKS UUID is \"$LUKS_UUID\""
MAP=luks-$LUKS_UUID
live cryptsetup open --key-file=- "$PVP" "$MAP" <"$KEY"
live cryptsetup luksDump "$PVP" | grep -E '^(Version|UUID|Label):|^\s+(cipher|sector|PBKDF|Hash):' | sort -u || true
udevadm settle
if [[ $FS == ext4 ]]; then
    PV=/dev/mapper/$MAP
    live lvm pvcreate --force "$PV" >/dev/null
    live lvm pvck --verbose "$PV" >/dev/null
else
    # The root: btrfs on the mapping (luks2::create, then the label and check
    # jobs on the inner file system: no label).
    live mkfs.btrfs --force "/dev/mapper/$MAP" >/dev/null
    live btrfs filesystem label "/dev/mapper/$MAP" ""
    live btrfs check "/dev/mapper/$MAP" >/dev/null
    # The swap partition, unencrypted: mkswap, the type (sfdisk --part-type,
    # in the table above), swaplabel; linuxswap has no check.
    if [[ -n $SWAPP ]]; then
        live mkswap "$SWAPP" >/dev/null
        live swaplabel --label swap "$SWAPP"
    fi
fi
uuid() { blkid -s UUID -o value "$1"; }

# --- nobaralvm (create) -------------------------------------------------------------------
if [[ $FS == ext4 ]]; then
    step "nobaralvm: the VG and its volumes"
    [[ $(live blkid -s TYPE -o value "$PV") == LVM2_member ]] || die "$PV isn't an LVM PV"
    pvsize=$(live lvm pvs --noheadings --units b --nosuffix -o pv_size "$PV" | tr -d ' ')
    (( pvsize >= ROOT_B + HOME_B + RESERVE_B + SWAP_B + 4194304 )) || die "the PV ($pvsize B) is smaller than the plan"
    VG=nobara_$(od -An -tx1 -N6 /dev/urandom | tr -d ' \n')
    live lvm vgcreate --physicalextentsize 4M --devices "$PV" "$VG" "$PV" >/dev/null
    vgfree=$(live lvm vgs --noheadings --units b --nosuffix -o vg_free "$VG" | tr -d ' ')
    (( vgfree >= ROOT_B + HOME_B + RESERVE_B + SWAP_B )) || die "the VG ($vgfree B free) can't hold the plan"
    live lvm lvcreate --yes --devices "$PV" --size "${ROOT_B}B" --name root "$VG" >/dev/null
    live lvm lvcreate --yes --devices "$PV" --size "${HOME_B}B" --name home "$VG" >/dev/null
    live lvm lvcreate --yes --devices "$PV" --size "${SWAP_B}B" --name swap "$VG" >/dev/null
    live lvm lvcreate --yes --devices "$PV" --size "${RESERVE_B}B" --name nobara_reserve \
        --permission r --zero n --wipesignatures n --addtag nobara.rollback.reserve "$VG" >/dev/null
    live udevadm settle
    # The stick's udev makes the /dev/VG/LV links; should it not, lvm does.
    [[ -b /dev/$VG/root && -b /dev/$VG/home && -b /dev/$VG/swap ]] || live lvm vgmknodes "$VG"
    [[ -b /dev/$VG/root && -b /dev/$VG/home && -b /dev/$VG/swap ]] || die "no /dev/$VG/root, home and swap"
    live mkfs.ext4 -L nobara_root -O metadata_csum "/dev/$VG/root" >/dev/null
    live tune2fs -l "/dev/$VG/root" | grep -E '^Filesystem features:' | grep -qw metadata_csum || die "the root volume has no metadata_csum"
    live mkfs.ext4 -L nobara_home -O metadata_csum "/dev/$VG/home" >/dev/null
    live tune2fs -l "/dev/$VG/home" | grep -E '^Filesystem features:' | grep -qw metadata_csum || die "the home volume has no metadata_csum"
    live mkswap -L swap "/dev/$VG/swap" >/dev/null
    udevadm settle
    ESP_UUID=$(uuid "$ESP") BOOT_UUID=$(uuid "$BOOTP")
    ROOT_UUID=$(uuid "/dev/$VG/root") HOME_UUID=$(uuid "/dev/$VG/home") SWAP_UUID=$(uuid "/dev/$VG/swap")
    for u in "$ESP_UUID" "$BOOT_UUID" "$ROOT_UUID" "$HOME_UUID" "$SWAP_UUID"; do [[ -n $u ]] || die "a new file system has no UUID"; done
    KPARAMS=$(kernel_params "$VG" "$LUKS_UUID")
    live lvm lvs -o lv_name,lv_size,lv_attr,lv_tags --units b "$VG"
else
    step "nobaralvm: nothing to create (btrfs: no nobaraLvmFileSystem)"
    udevadm settle
    ESP_UUID=$(uuid "$ESP") BOOT_UUID=$(uuid "$BOOTP") BTRFS_UUID=$(uuid "/dev/mapper/$MAP") SWAP_UUID=""
    [[ -z $SWAPP ]] || SWAP_UUID=$(uuid "$SWAPP")
    for u in "$ESP_UUID" "$BOOT_UUID" "$BTRFS_UUID" ${SWAPP:+"$SWAP_UUID"}; do [[ -n $u ]] || die "a new file system has no UUID"; done
    KPARAMS=$(btrfs_kernel_params "$LUKS_UUID")
fi

# --- mount ------------------------------------------------------------------------------
# In lexical order of the mount points, the partitions' and mount.conf's
# extraMounts together (Calamares's chcon --reference before each mount is
# left out: SELinux is disabled in the image).  The installer swaps onto the
# new swap volume (or btrfs's swap partition) too (left out, above).
TL=$(live mktemp -d /tmp/calamares-root-XXXXXXXX)
T=$L$TL
step "mounting the target at $TL"
if [[ $FS == ext4 ]]; then
    mount -t ext4 -o defaults,relatime,nodiscard "/dev/$VG/root" "$T"
else
    # The root's own mount: the btrfs as a whole, mount.conf's options; the
    # subvolumes made (mount.conf's btrfsSubvolumes, and /@swap for the swap
    # file); unmounted, then each subvolume mounted (/home before /boot: they
    # come with the root's).
    mount -t btrfs -o "$BTRFS_OPTS" "/dev/mapper/$MAP" "$T"
    subvols=(@ @home); [[ $SWAP != file ]] || subvols+=(@swap)
    for s in "${subvols[@]}"; do live btrfs subvolume create "$TL/$s" >/dev/null; done
    umount "$T"
    mount -t btrfs -o "subvol=/@,$BTRFS_OPTS" "/dev/mapper/$MAP" "$T"
    mkdir -p "$T/home"; mount -t btrfs -o "subvol=/@home,$BTRFS_OPTS" "/dev/mapper/$MAP" "$T/home"
    if [[ $SWAP == file ]]; then mkdir -p "$T/swap"; mount -t btrfs -o "subvol=/@swap,$BTRFS_SWAP_OPTS" "/dev/mapper/$MAP" "$T/swap"; fi
fi
mkdir -p "$T/boot"; mount -t ext4 -o defaults,relatime,nodiscard "$BOOTP" "$T/boot"
mkdir -p "$T/boot/efi"; mount -t vfat -o defaults,relatime,umask=0077 "$ESP" "$T/boot/efi"
mkdir -p "$T/dev"; mount --bind /dev "$T/dev"; mount --make-rslave "$T/dev"
if [[ $FS == ext4 ]]; then mkdir -p "$T/home"; mount -t ext4 -o defaults,relatime,nodiscard "/dev/$VG/home" "$T/home"; fi
mkdir -p "$T/proc"; mount -t proc -o defaults,relatime proc "$T/proc"
mkdir -p "$T/run"; mount -t tmpfs -o defaults,relatime tmpfs "$T/run"
if [[ -d /run/udev ]]; then mkdir -p "$T/run/udev"; mount --bind /run/udev "$T/run/udev"; mount --make-rslave "$T/run/udev"; fi
mkdir -p "$T/sys"; mount -t sysfs -o defaults,relatime sys "$T/sys"
mount -t efivarfs -o defaults,relatime efivarfs "$T/sys/firmware/efi/efivars"

# --- unpackfs ---------------------------------------------------------------------------
step "unpackfs: rsync of LiveOS/squashfs.img (the live /run/rootfsbase) to /"
mkdir -p "$L/tmp/bko-rootfsbase"; mount --bind "$SQ" "$L/tmp/bko-rootfsbase"
t0=$(date +%s)
set +e
live rsync -aHAXSr '--filter=-x trusted.overlay.*' --exclude /proc/ --exclude /sys/ --exclude /dev/ \
    --exclude /run/ --exclude /run/udev/ --exclude /sys/firmware/efi/efivars/ --exclude /usr/lib/nobara-desktops/ \
    /tmp/bko-rootfsbase/ "$TL"
rc=$?
set -e
# 23: owners and xattrs the ESP's FAT can't hold, which the installer lets pass.
[[ $rc -eq 0 || $rc -eq 23 ]] || die "rsync failed with $rc"
umount "$L/tmp/bko-rootfsbase"; rmdir "$L/tmp/bko-rootfsbase"
[[ $(stat -c %a "$T") != 777 ]] || chmod 755 "$T"
echo "copy took $(( $(date +%s) - t0 )) s (rsync $rc), $(du -sh -x "$T" | cut -f1) in /"
# Files written below from outside the target: none may be a link out of it
# (an absolute link would land on the stick's own file).
for f in etc/fstab etc/crypttab etc/timezone etc/vconsole.conf etc/X11/xorg.conf.d/00-keyboard.conf \
    etc/locale.conf etc/default/locale etc/dracut.conf.d/90-nobara-lvm.conf etc/dracut.conf.d/calamares-luks.conf \
    etc/nobara-updater/offline.json \
    etc/nobara-updater/storage.json etc/default/grub etc/hostname etc/hosts etc/sudoers.d/10-installer \
    etc/greetd/environments etc/greetd/config.toml root/tester-password root/root-password \
    var/lib/urandom/random-seed var/lib/systemd/random-seed etc/ssh/sshd_config.d/10-backshot1.conf; do
    [[ ! -L $T/$f || $(readlink "$T/$f") != /* ]] || die "the image's /$f is a link to $(readlink "$T/$f")"
done
in_root() { chroot "$T" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root LANG=C.UTF-8 "$@"; }
for k in "$KN" "$KEAC"; do [[ -d $T/usr/lib/modules/$k ]] || die "the new system has no /usr/lib/modules/$k"; done
n=$(find "$T/usr/lib/modules" -mindepth 1 -maxdepth 1 -type d | wc -l)
[[ $n -eq 2 ]] || die "the new system has $n kernels in /usr/lib/modules, not Nobara's two"
# No os-prober while building (grub2-mkconfig, which kernel-manager's
# update-grub reruns, would list the stick and the backup drive); its
# mode comes back below.
if [[ -f $T/etc/grub.d/30_os-prober ]]; then
    OSPROBER_MODE=$(stat -c %a "$T/etc/grub.d/30_os-prober")
    chmod a-x "$T/etc/grub.d/30_os-prober"
fi

# --- machineid --------------------------------------------------------------------------
step "machineid, locale, keyboard, localecfg"
for f in /var/lib/urandom/random-seed /var/lib/systemd/random-seed; do
    mkdir -p "$T${f%/*}"
    [[ -e $T$f ]] || head -c 512 /dev/urandom >"$T$f"
done
rm -f "$T/etc/machine-id" "$T/var/lib/dbus/machine-id"
live systemd-machine-id-setup --root="$TL" >/dev/null
[[ -s $T/etc/machine-id ]] || die "systemd-machine-id-setup made no /etc/machine-id"
mkdir -p "$T/var/lib/dbus"
in_root ln -sf /etc/machine-id /var/lib/dbus/machine-id
MID=$(cat "$T/etc/machine-id")

# --- locale (the time zone), keyboard, localecfg ------------------------------------------
[[ -e $T/usr/share/zoneinfo/$TZONE ]] || die "the image has no zoneinfo for $TZONE"
in_root ln -s -f "/usr/share/zoneinfo/$TZONE" /etc/localtime
echo "$TZONE" >"$T/etc/timezone"
[[ -e $T/lib/kbd/keymaps/xkb/us.map.gz ]] || die "the image has no /lib/kbd/keymaps/xkb/us.map.gz (the keyboard module's converted keymap)"
vconsole_rewrite "$T/etc/vconsole.conf" us >"$W/vconsole.conf"
cat "$W/vconsole.conf" >"$T/etc/vconsole.conf"
mkdir -p "$T/etc/X11/xorg.conf.d"
x11_keyboard_text us >"$T/etc/X11/xorg.conf.d/00-keyboard.conf"
[[ ! -e $T/etc/locale.gen ]] || die "the image has an /etc/locale.gen, which localecfg would rewrite"
locale_conf_text "$LOCALE" >"$T/etc/locale.conf"
[[ -d $T/etc/default ]] || die "the image has no /etc/default"
locale_conf_text "$LOCALE" >"$T/etc/default/locale"
# luksbootkeyfile: the container has no mount point ("Nothing to do for
# LUKS."); dracutlukscfg: the root volume has no luksMapperName ("/ not
# encrypted, skipping").  btrfs: luksbootkeyfile finds /boot unencrypted
# ("/boot partition is not encrypted, skipping keyfile creation"), and
# dracutlukscfg writes calamares-luks.conf (the root is LUKS, /boot isn't).
if [[ $FS == btrfs ]]; then
    mkdir -p "$T/etc/dracut.conf.d"
    dracut_luks_conf >"$T/etc/dracut.conf.d/calamares-luks.conf"
fi

# --- fstab ------------------------------------------------------------------------------
step "fstab, crypttab, nobaralvm (configure)"
if [[ $FS == ext4 ]]; then
    root_ssd=$(disk_ssd /sys/block "$(fstab_disk_name "/dev/$VG/root")")
    fstab_text "$ESP_UUID" "$BOOT_UUID" "$ROOT_UUID" "$HOME_UUID" "$SWAP_UUID" "$root_ssd" >"$T/etc/fstab"
    crypttab_text "$MAP" "$LUKS_UUID" >"$T/etc/crypttab"
    mkdir -p "$T/boot/efi" "$T/boot" "$T/home"
else
    swapfile=no
    if [[ $SWAP == file ]]; then
        # create_swapfile: made empty, chattr +C +m (on the live system: no
        # CoW, no compression), filled with zeros, mode 600, mkswap.
        swapfile=yes
        : >"$T/swap/swapfile"
        live chattr +C +m "$TL/swap/swapfile"
        head -c $((SWAPFILE_MIB * 1048576)) /dev/zero >"$T/swap/swapfile"
        chmod 600 "$T/swap/swapfile"
        live mkswap "$TL/swap/swapfile" >/dev/null
    fi
    # The root's disk: the LUKS partition's (globalstorage's device).
    root_ssd=$(disk_ssd /sys/block "$(fstab_disk_name "$PVP")")
    fstab_btrfs_text "$ESP_UUID" "$BOOT_UUID" "$MAP" "$SWAP_UUID" "$swapfile" "$root_ssd" >"$T/etc/fstab"
    crypttab_text "$MAP" "$LUKS_UUID" >"$T/etc/crypttab"
    mkdir -p "$T/boot/efi" "$T/boot"
fi

# --- nobaralvm@lvmconfigure ---------------------------------------------------------------
if [[ $FS == ext4 ]]; then
    rm -f "$T/etc/lvm/devices/system.devices"
    in_root lvmdevices --adddev "$PV" >/dev/null
    [[ -s $T/etc/lvm/devices/system.devices ]] || die "lvmdevices made no /etc/lvm/devices/system.devices"
    mkdir -p "$T/etc/dracut.conf.d"
    dracut_lvm_conf "$VG" "$LUKS_UUID" >"$T/etc/dracut.conf.d/90-nobara-lvm.conf"
    [[ -f $T/usr/lib/systemd/system/fstrim.timer ]] || die "the new system has no fstrim.timer"
    live systemctl --root="$TL" enable fstrim.timer >/dev/null 2>&1
    crypttab_rewrite "$T/etc/crypttab" "$MAP" "$LUKS_UUID" >"$W/crypttab" || die "crypttab hasn't exactly one $MAP line"
    cat "$W/crypttab" >"$T/etc/crypttab"
    nobaralvm_files "$TL" "$VG" "$PV" "$ROOT_B" "$HOME_B" "$RESERVE_B" "$SWAP_B"
    sed 's/^/    /' "$T/etc/fstab" | grep -v '^    #'
    sed 's/^/    /' "$T/etc/crypttab" | grep -v '^    #'
    sed 's/^/    /' "$T/etc/lvm/devices/system.devices" | grep -v '^    #'
else
    nobaralvm_files "$TL"
    sed 's/^/    /' "$T/etc/fstab" | grep -v '^    #'
    sed 's/^/    /' "$T/etc/crypttab" | grep -v '^    #'
fi

# --- shellprocess@desktop (on the live system), usersq --------------------------------------
step "the desktop ($DESKTOP), users: $USERNAME, host name $HOST"
live /usr/lib/nobara-desktops/nobara-desktops install "$TL" "$DESKTOP"
in_root useradd -m -U -K UMASK=077 -c "$USERNAME" "$USERNAME"
in_root usermod -aG users,wheel "$USERNAME"
in_root chown -R "$USERNAME:$USERNAME" "/home/$USERNAME"
umask 077
for who in "$USERNAME" root; do
    pw=$(head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20)
    [[ ${#pw} -eq 20 ]] || die "a short random password came out; run again"
    printf '%s\n' "$pw" >"$T/root/$who-password"
    # libxcrypt's default (yescrypt), as the users module's crypt_gensalt.
    printf '%s:%s\n' "$who" "$pw" | in_root chpasswd
done
unset pw
umask 022
chmod 600 "$T/root/$USERNAME-password" "$T/root/root-password"
printf '%%wheel ALL=(ALL) ALL\n' >"$T/etc/sudoers.d/10-installer"
chmod 440 "$T/etc/sudoers.d/10-installer"
echo "$HOST" >"$T/etc/hostname"
hosts_text "$HOST" >"$T/etc/hosts"

# --- displaymanager, networkcfg, hwclock, services-systemd, dracut ----------------------------
step "displaymanager (greetd), networkcfg, hwclock, services, dracut"
[[ -x $T/usr/bin/greetd ]] || die "the new system has no greetd"
for dm in sddm gdm lightdm plasmalogin slim mdm lxdm; do
    ! in_root sh -c "command -v $dm" >/dev/null 2>&1 || die "the new system has $dm, which the displaymanager module would set up too"
done
printf '%s\n' /usr/lib/tessel/tessel-session-launch >"$T/etc/greetd/environments"
greetd_config "$TL/etc/greetd/config.toml" "$GREETER_USER" "$(greetd_command "$T" /usr/lib/tessel/tessel-session-launch)"
# networkcfg: the live session's connections (none here: the image's are
# already in the target) and its resolv.conf, the image's link.
rm -f "$T/etc/resolv.conf"
cp -P "$L/etc/resolv.conf" "$T/etc/resolv.conf"
in_root hwclock --systohc --utc 2>/dev/null || in_root hwclock --systohc --utc --directisa 2>/dev/null ||
    echo "hwclock: neither the RTC nor the ISA method worked (the installer goes on too)"
in_root systemctl enable fstrim.timer >/dev/null 2>&1
in_root dracut -f /boot/initramfs-freebsd.img "$LIVE_KVER"

# --- grubcfg ----------------------------------------------------------------------------
step "grubcfg, the boot loader (sb-shim)"
plymouth=no; in_root sh -c 'which plymouth' >/dev/null 2>&1 && plymouth=yes
in_root sh -c 'which dracut' >/dev/null 2>&1 || die "the new system has no dracut: grubcfg would use cryptdevice= naming"
grub_default_text "$KPARAMS" "$SWAP_UUID" "$plymouth" "$DISTRIBUTOR" >"$T/etc/default/grub"
grep -E '^GRUB_(CMDLINE_LINUX_DEFAULT|DISTRIBUTOR|DEFAULT)=' "$T/etc/default/grub" | sed 's/^/    /'

# --- bootloader: sb-shim ----------------------------------------------------------------
# grub2-probe's outputs keep their newline in the module (check_output), and
# the -l path is the installer's mount point's: efibootmgr gets both as they
# are; its exit isn't checked (subprocess.call), nor is efi_boot_next's.
drive=$(live grub2-probe -t drive --device-map= "$TL/boot/efi")
edisk=$(live grub2-probe -t disk --device-map= "$TL/boot/efi")
partno=$(efi_partno "$drive"$'\n') || die "no partition number in grub2-probe's \"$drive\""
set +e
live efibootmgr -c -w -L "$EFI_ID" -d "$edisk"$'\n' -p "$partno" -l "$TL/boot/efi/shimx64.efi" >"$W/efibootmgr.out" 2>&1
rc=$?
set -e
echo "efibootmgr -c (the installer's call): exit $rc"
sed 's/^/    /' "$W/efibootmgr.out" | grep -Ev '^ +(dp|data):' | tail -n 4 || true
next=$(live efibootmgr | awk '$1 == "BootOrder:" { split($2, a, ","); print a[1]; exit }' || true)
if [[ -n $next ]]; then live efibootmgr -n "$next" >/dev/null 2>&1 || true; echo "BootNext: $next (the first of BootOrder)"; fi
in_root grub2-mkconfig -o "/boot/efi/EFI/$EFI_ID/grub.cfg"

# --- packages ---------------------------------------------------------------------------
step "packages: the installer's removal"
for p in calamares anaconda anaconda-install-env-deps anaconda-live; do
    in_root dnf-3 --disablerepo='*' -C -y remove "$p" >/dev/null 2>&1 || echo "dnf-3 remove $p: nothing removed (try_remove goes on)"
done

# --- shellprocess -----------------------------------------------------------------------
step "shellprocess: kernel-install, grub2-mkconfig, dracut, the ESP's grub.cfg, NVIDIA, the rescue kernel"
in_root /usr/bin/plymouth-set-default-theme nobara || echo "plymouth-set-default-theme failed (ignored by the installer)"
in_root bash -ce '
    for image in /lib/modules/*/vmlinuz; do
        kver=${image%/vmlinuz}
        kver=${kver##*/}
        /bin/kernel-install add "$kver" "$image"
    done'
in_root /usr/sbin/grub2-mkconfig -o /boot/grub2/grub.cfg
in_root /usr/bin/dracut -f --kver "$LIVE_KVER"
in_root sh -c 'echo "search --no-floppy --fs-uuid --set=dev $(cat /etc/fstab | grep boot | grep -v efi | cut -d " " -f 1 | cut -d "=" -f 2)" > /boot/efi/EFI/fedora/grub.cfg'
in_root sh -c 'echo "set prefix=(\$dev)/grub2" >> /boot/efi/EFI/fedora/grub.cfg'
in_root sh -c 'echo "export \$prefix" >> /boot/efi/EFI/fedora/grub.cfg'
in_root sh -c 'echo "configfile \$prefix/grub.cfg" >> /boot/efi/EFI/fedora/grub.cfg'
in_root sh -c "echo 'Exec=steam steam://unlockh264' >> /usr/share/applications/steam.desktop"
in_root sh -c "echo 'yes' > /etc/nobara/newinstall"
in_root authselect enable-feature with-fingerprint >/dev/null
in_root sh -c 'mv /etc/resolv.conf /etc/resolv.conf.bak'
in_root sh -c "echo 'nameserver 127.0.0.53' > /etc/resolv.conf"
in_root sh -c "echo 'options edns0 trust-ad' >> /etc/resolv.conf"
in_root sh -c "echo 'search Home' >> /etc/resolv.conf"
in_root sh -c 'rm /etc/resolv.conf'
in_root sh -c 'mv /etc/resolv.conf.bak /etc/resolv.conf'
NVIDIA=$(nvidia_gpu /sys/bus/pci/devices)
echo "nobara.nvidia: \"$NVIDIA\" ($([[ -n $NVIDIA ]] && echo "an NVIDIA GPU: its packages stay" || echo "no NVIDIA GPU: its packages go"))"
in_root env NOBARA_NVIDIA="$NVIDIA" bash -ce '
    if [ -z "$NOBARA_NVIDIA" ]; then
        nvidia_packages=(
            dkms-nvidia nvidia-driver libnvidia-ml libnvidia-ml.i686 libnvidia-fbc nvidia-driver-cuda
            nvidia-driver-cuda-libs nvidia-driver-cuda-libs.i686 nvidia-driver-libs nvidia-driver-libs.i686
            nvidia-kmod-common nvidia-libXNVCtrl nvidia-modprobe nvidia-persistenced nvidia-settings
            libnvidia-cfg libnvidia-gpucomp
        )
        installed_packages=()
        for package in "${nvidia_packages[@]}"; do
            if rpm -q "$package" >/dev/null 2>&1; then
                installed_packages+=("$package")
            fi
        done
        if (( ${#installed_packages[@]} )); then
            dnf --disablerepo="*" -C -y remove --no-autoremove "${installed_packages[@]}"
            dracut --regenerate-all --force
        fi
    fi' >"$W/nvidia.log" 2>&1 || { tail -n 20 "$W/nvidia.log" >&2; die "the NVIDIA removal failed"; }
tail -n 3 "$W/nvidia.log"
in_root /usr/lib/nobara-kernel-manager/kernel-manager rescue reinstall
in_root /usr/lib/kernel/install.d/95-nobara-eac.install apply-all || echo "95-nobara-eac.install apply-all failed (ignored by the installer)"
in_root rm -Rf /home/liveuser
in_root dracut -f --regenerate-all
# umount: srcLog /home/live/installation.log doesn't exist (the live user is
# liveuser), so no /var/log/installation.log.

# --- BackShot1's SSH ---------------------------------------------------------------------
step "SSH for BackShot1: root by key only, the fixed host key, sshd and avahi enabled"
for p in openssh-server avahi; do in_root rpm -q "$p" >/dev/null || die "the new system has no $p"; done
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -d -m 755 "$T/etc/ssh/sshd_config.d"
printf '# BackShot1: root by key only (nobara-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
    >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_root ssh-keygen -A >/dev/null
in_root systemctl enable sshd.service >/dev/null 2>&1
in_root systemctl enable avahi-daemon.service >/dev/null 2>&1

step "tidying the build's own files, the checks"
if [[ -n $OSPROBER_MODE ]]; then chmod "$OSPROBER_MODE" "$T/etc/grub.d/30_os-prober"; fi
[[ -L $T/etc/resolv.conf && $(readlink "$T/etc/resolv.conf") == ../run/systemd/resolve/stub-resolv.conf ]] ||
    die "/etc/resolv.conf isn't the image's link to ../run/systemd/resolve/stub-resolv.conf"
cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" &&
    cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
[[ ! -e $T/crypto_keyfile.bin ]] || die "the system has /crypto_keyfile.bin"
# The passphrase in no file of the new system's /etc, /root or /boot (read
# by grep from the key file: never a command line).
leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" 2>/dev/null || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"
! in_root rpm -q calamares >/dev/null 2>&1 || die "the installer's package calamares is still installed"
[[ ! -e $T/home/liveuser ]] || die "/home/liveuser is still there"
# The command lines the boot entries carry: the installer's words, nothing
# of the stick's (kernel-install falls back to /proc/cmdline without
# /etc/kernel/cmdline).
ent=$T/boot/loader/entries/$MID-$KN.conf
[[ -s $ent ]] || die "no boot entry ${ent#"$T"} (kernel-install's, for $KN)"
if [[ $FS == ext4 ]]; then
    grep -E '^options ' "$ent" | grep -qw "root=/dev/mapper/$VG-root" && grep -E '^options ' "$ent" | grep -qw "rd.luks.uuid=$LUKS_UUID" ||
        die "${ent#"$T"}'s options lack root=/dev/mapper/$VG-root or rd.luks.uuid=$LUKS_UUID"
else
    # 10_linux's: the btrfs's UUID, and rootflags=subvol= for the root's
    # subvolume (make_system_path_relative_to_its_root /, its / cut off).
    for w in "root=UUID=$BTRFS_UUID" rootflags=subvol=@ "rd.luks.uuid=$LUKS_UUID"; do
        grep -E '^options ' "$ent" | tr ' ' '\n' | grep -qxF "$w" || die "${ent#"$T"}'s options lack $w"
    done
    [[ -s $T/etc/dracut.conf.d/calamares-luks.conf && ! -e $T/etc/dracut.conf.d/90-nobara-lvm.conf ]] ||
        die "btrfs: no dracutlukscfg's calamares-luks.conf, or a 90-nobara-lvm.conf"
    ! grep -q '^GRUB_ENABLE_CRYPTODISK' "$T/etc/default/grub" || die "/etc/default/grub has GRUB_ENABLE_CRYPTODISK, but /boot isn't encrypted"
fi
for e in "$T/etc/kernel/cmdline" "$T/boot/loader/entries/$MID-"*.conf; do
    [[ -e $e ]] || continue
    ! grep -qE 'boot=casper|/casper/|bko-' "$e" || die "${e#"$T"} has the stick's command line in it"
done
grep -q "^search --no-floppy --fs-uuid --set=dev $BOOT_UUID\$" "$T/boot/efi/EFI/$EFI_ID/grub.cfg" ||
    die "the ESP's EFI/$EFI_ID/grub.cfg doesn't search for /boot ($BOOT_UUID)"
grep -q '^[[:space:]]*blscfg' "$T/boot/grub2/grub.cfg" || die "/boot/grub2/grub.cfg has no blscfg"
! grep -q '^[[:space:]]*menuentry .*(on /dev/' "$T/boot/grub2/grub.cfg" ||
    die "/boot/grub2/grub.cfg lists another disk's system (os-prober ran)"
[[ -s $T/boot/efi/EFI/BOOT/BOOTX64.EFI && -s $T/boot/efi/EFI/$EFI_ID/shimx64.efi && -s $T/boot/efi/EFI/$EFI_ID/BOOTX64.CSV ]] ||
    die "the ESP lacks EFI/BOOT/BOOTX64.EFI, EFI/$EFI_ID/shimx64.efi or its BOOTX64.CSV (the first boot's fallback)"

step "facts"
lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL,PARTTYPE "$DISK"
live cryptsetup luksDump "$PVP" | grep -E '^(Version|UUID):|^\s+(cipher|sector|PBKDF|Hash|Key):' | sort -u
if [[ $FS == ext4 ]]; then live lvm lvs -o lv_name,lv_size,lv_attr,lv_tags --units b "$VG"
else
    live btrfs subvolume list "$TL"
    if [[ $SWAP == file ]]; then
        live lsattr "$TL/swap/swapfile"
        live btrfs inspect-internal map-swapfile "$TL/swap/swapfile" || true
    fi
fi
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS -R "$T" | grep -vE " (proc|sysfs|tmpfs|efivarfs|devtmpfs) " | sed "s|^$T|/|; s|^//|/|"
grep -E '^GRUB_(DISTRIBUTOR|CMDLINE_LINUX_DEFAULT|DEFAULT)=' "$T/etc/default/grub"
echo "kernel/cmdline: $(cat "$T/etc/kernel/cmdline" 2>/dev/null)"
grep -H -E '^(title|options)' "$T"/boot/loader/entries/*.conf | sed "s|^$T||"
sed -n 's/^saved_entry=/grubenv saved_entry=/p' "$T/boot/grub2/grubenv"
cat "$T/etc/nobara-updater/storage.json"
find "$T/boot/efi" -type f | sed "s|^$T||" | sort
ls "$T/boot" | sed 's/^/    boot: /'
live efibootmgr -v | grep -Ev '^ +(dp|data):' || true
echo "default target: $(in_root systemctl get-default 2>&1 || true)"
for u in sshd avahi-daemon NetworkManager firewalld display-manager fstrim.timer; do echo "$u: $(in_root systemctl is-enabled "$u" 2>&1 || true)"; done
in_root id "$USERNAME"
ls -l "$T/root/$USERNAME-password" "$T/root/root-password"
ssh-keygen -lf "$T/etc/ssh/ssh_host_ed25519_key.pub" 2>/dev/null || cat "$T/etc/ssh/ssh_host_ed25519_key.pub"
df -h "$T" "$T/home" "$T/boot" "$T/boot/efi"

step "unmounting"
sync
trap - EXIT
teardown
release_lvm
VG=""
cryptsetup close "$MAP"
MAP=""
rmdir "$W"
sync
echo BKO-NOBARA-INSTALL-OK
