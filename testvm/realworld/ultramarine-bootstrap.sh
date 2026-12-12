#!/bin/bash
# Install Ultramarine Linux 45 "Cyberdyne" (the KDE Plasma edition, FyraLabs,
# Fedora-based) on a real machine from another running Linux (the BackOtter
# rescue system), the way its own installer does it: Anaconda 45.30's Web UI
# (anaconda-webui 90), "Use entire disk" with "Encrypt" ticked, everything
# else left as it was, for BackShot1 (docs/design/ultramarine.md).  The
# installer's steps are replayed one by one from its own code (the ISO's
# pyanaconda, blivet 3.14.2, grub2 2.12, dracut 111; facts with file and line
# in the study on czerny, /bkoscratch/rebuild-inputs/ultramarine45/reference/
# NOTES.md), and the tools it runs are the live system's own: the ISO's
# LiveOS/squashfs.img (EROFS, despite its name) under a tmpfs overlay,
# chrooted into, and then the new system itself, chrooted into, as Anaconda
# does.  As root, on the rescue:
#
#   ultramarine-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             rescue system's
#   ISO       ultramarine-45-live-anaconda-x86_64.iso; its sha256 is checked
#             here against the vendor's .sha256sum (FyraLabs publish no
#             signature)
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the volume's passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at the
#             installer's "Encrypt" and at each boot until bs1-adopt)
#
# The disk, as Anaconda's automatic partitioning makes it on UEFI with the
# profile's default_scheme BTRFS (platform.py, automatic/utils.py, blivet;
# the same as the farm guest fedora44-uefi's anaconda-made GPT):
#   p1  at 1 MiB, 600 MiB (500 MiB growing to its 600 MiB maximum), GPT name
#       "EFI System Partition", vfat (libblockdev: mkfs.vfat -I), /boot/efi
#   p2  2 GiB ext4 (libblockdev: mke2fs -t ext4), no name, no label, /boot,
#       not encrypted
#   p3  the rest, its end on a MiB, no name: LUKS2 (blivet's defaults through
#       libblockdev: aes-xts-plain64, 512-bit key, cryptsetup's argon2id; the
#       sector size cryptsetup's when the disk's logical and physical sizes
#       agree, else 512), the persistent flag allow-discards, opened as
#       luks-<LUKS UUID>, holding btrfs labelled "ultramarine" (blivet's
#       container name: the short product name, the live host name being
#       localhost-live) with subvolumes root (/) and home (/home); no swap
#       (zram)
# GPT's first usable sector stays parted's 34 (sfdisk's own default would be
# 2048).  Mount options the profile's: subvol=X,compress=zstd:1 (and
# x-systemd.device-timeout=0 in fstab: on LUKS), the ESP umask=0077,
# shortname=winnt, /boot defaults.  fstab is blivet's FSTabManager's
# (libmount's writer: one space between fields, sorted by mount point, the
# image's /var/tmp tmpfs line gone); crypttab "luks-<U> UUID=<U> none
# discard,x-initrd.attach", mode 600.
#
# The copy is the live payload's three rsync passes from the pristine image
# (InstallFromImageTask, live_image/installation.py), the KIWI fixup's -rx
# pass included (/boot/grub2, /etc/sysconfig, /usr/lib/grub: fresh mtimes,
# no xattrs, no symlinks, so no /etc/sysconfig/grub or selinux links).  The
# boot loader is Anaconda's task list (bootloader.py, utils.py, grub2.py,
# efi.py): a new machine-id, /etc/sysconfig/kernel, kernel-install (BLS
# entries, dracut, the rescue image), grub2-mkconfig, then EFIGRUB: the NVRAM
# entries labelled Ultramarine removed and one made for
# \EFI\fedora\shimx64.efi, gen_grub_cfgstub, /etc/default/grub
# (GRUB_CMDLINE_LINUX="rd.luks.uuid=luks-<U> rhgb quiet"), grub2-editenv,
# grub2-set-default, menu_auto_hide, grub2-mkconfig (which writes
# /etc/kernel/cmdline and every entry's options: root=UUID=<btrfs> ro
# rootflags=subvol=root rd.luks.uuid=luks-<U> rhgb quiet).  Then the
# configuration queue (boss/installation.py), in order: the time zone (the
# link, /etc/adjtime UTC, hwclock, chronyd), services (default.target, its
# /etc/sysconfig/anaconda), localization (locale.conf, vconsole.conf,
# localed's 00-keyboard.conf), the firewall (firewall-offline-cmd --enabled
# --service=ssh: the Web UI never sets it, so FirewallMode.DEFAULT), root's
# chage -d "", the initramfs (depmod, a host-only dracut -f), BTRFS's
# boot-loader rerun (FixBTRFSBootloaderTask), anaconda-ks.cfg, the logs, and
# the final relabel of restorecon -ir's directory list.
#
# The first boot: the copied /.unconfigured makes Taidan, the vendor's
# setup screen, run before the display manager (Plasma Login Manager,
# plasmalogin: the image has no SDDM), and it can't be driven unattended.  So its
# root steps are stood in for here, with fixed answers (libtaidan helper.rs):
# the user "tester" (useradd -c tester -m -G wheel: the shell /usr/bin/zsh,
# /etc/default/useradd's), in video too, a random password in
# /root/tester-password (mode 600, printed nowhere); the host name HOSTNAME;
# LANG=en_US.UTF-8 as localed writes it; the time zone Europe/Paris; NTP on;
# both marker files gone and taidan-initial-setup-reconfiguration disabled,
# so the system boots to Plasma Login.  Root stays locked.  Then, for BackShot1
# only: root by key only (sshd_config.d/10-backshot1.conf), the fixed host
# key, sshd and avahi-daemon enabled (both in the image), firewalld's mdns
# service when the default zone lacks it (HOSTNAME.local).  No network
# needed.  The passphrase is read only by cryptsetup, from KEYS_DIR on its
# stdin: never printed, logged, copied or put on a command line, and checked
# to be in no file of the new system.  Prints BKO-ULTRAMARINE-INSTALL-OK.
#
# A stock installer-made system: unlocked at boot by the typed passphrase
# (dracut's systemd-cryptsetup asks through Plymouth), no key file, no
# BackShot1 hook (bs1-adopt's family S adds the drive's key to crypttab
# afterwards, testvm/realworld/backshot1/bs1-luks).
#
# Where this is not the installer: the rescue's kernel has no SELinux, so
# files made here get no label when they're made; the final relabel runs the
# image's setfiles (restorecon's engine) from the live root over restorecon
# -ir's list (the target's /dev is the rescue's: its mount point only), then
# over every file still without one, so nothing is left unlabelled but what
# the policy gives no label (<<none>>) and the image has none for either
# (/var/lib/nfs/rpc_pipefs: kept as the image has it, where the installer's
# copy keeps the label the live kernel gave it at mkdir); the ESP is
# skipped, as restorecon skips a file system without labels.
# grub2-mkconfig runs with GRUB_DISABLE_OS_PROBER=true (the rescue and the
# backup drive stay out of grub.cfg).  The rsync passes' file lists go to a
# log in RAM, not the screen.  Stand-ins: the time zone Europe/Paris (the
# installer geolocates; Taidan asks), no NetworkManager profile (the
# installer copies the live session's: NetworkManager makes one for the wired
# port at boot), anaconda-ks.cfg and /var/log/anaconda/* notes saying so,
# Taidan's answers above; its keyboard page (localectl set-x11-keymap) is
# left at the installer's US layout and its optional dnf, codec and theme
# steps aren't taken.

set -euo pipefail
USAGE="usage: ultramarine-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_SHA256=98963feddad68572145d038ea129a5fe394a371a3f806b36a5b41ea70ee612c8
ISO_BYTES=4304371712
# The installer's layout (platform.py: the ESP 500 MiB growing to 600 MiB,
# /boot 2 GiB; parted's 1 MiB alignment).
ESP_MIB=600
BOOT_MIB=2048
ESP_NAME="EFI System Partition"
GUID_ESP=C12A7328-F81F-11D2-BA4B-00A0C93EC93B
GUID_LINUX=0FC63DAF-8483-4772-8E79-3D69D8477DE4
MIN_DISK_GIB=16
# The profile's (ultramarine.conf, ultramarine-plasma.conf).
BTRFS_LABEL=ultramarine
BTRFS_COMPRESS=zstd:1
EFI_DIR=fedora
EFI_LABEL=Ultramarine
ANACONDA_VERSION=45.30
LUKS_CIPHER=aes-xts-plain64
LUKS_KEY_BITS=512
# What a person picks: the installer's own defaults (US keyboard, English),
# and Taidan's pages.
TZONE=Europe/Paris
LOCALE=en_US.UTF-8
VC_KEYMAP=us
VC_FONT=eurlatgr
USERNAME=tester
W=/run/bko-ultramarine
SYSROOT=/mnt/sysroot            # Anaconda's, inside the live root
# boss/installation.py SetContextsTask: restorecon -ir's list.
RELABEL_DIRS="/boot /dev /etc /lib64 /root /usr/lib /usr/lib64 /var/cache/yum /var/home /var/lib /var/lock /var/log /var/media /var/mnt /var/opt /var/roothome /var/run /var/spool /var/srv"
umask 022    # the installer's: the files written below get its modes

die() { echo "ultramarine-bootstrap: $*" >&2; exit 1; }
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

# layout_sfdisk SECTOR_BYTES TOTAL_SECTORS: the partition table, as sfdisk
# input: GPT's first usable sector parted's (2 + the entry array's 16 KiB),
# p1 at 1 MiB, p3 ending on the last whole MiB before the backup table.
layout_sfdisk() {
    local ss=$1 total=$2 mib first last s1 s2 s3 end
    mib=$((1048576 / ss))
    first=$((2 + 16384 / ss))
    last=$((total - first))
    s1=$mib
    s2=$((s1 + ESP_MIB * mib))
    s3=$((s2 + BOOT_MIB * mib))
    end=$(( (last + 1) / mib * mib - 1 ))
    echo "label: gpt"
    echo "first-lba: $first"
    echo "start=$s1, size=$((ESP_MIB * mib)), type=$GUID_ESP, name=\"$ESP_NAME\""
    echo "start=$s2, size=$((BOOT_MIB * mib)), type=$GUID_LINUX"
    echo "start=$s3, size=$((end - s3 + 1)), type=$GUID_LINUX"
}

# luks_sector_args LOGICAL PHYSICAL: blivet's get_optimal_luks_sector_size:
# cryptsetup decides when the two agree, else 512.
luks_sector_args() {
    if [[ $1 == "$2" ]]; then echo ""; else echo "--sector-size 512"; fi
}

# luks_memory_kib AVAILABLE_KIB TOTAL_KIB: blivet's
# calculate_luks2_max_memory, in KiB, or nothing (cryptsetup's own limit):
# at least 128 MiB; none with 1 GiB free or half the RAM; else what's free,
# down to a multiple of 128 MiB.
luks_memory_kib() {
    local free=$1 total=$2
    if (( free < 131072 )); then echo 131072
    elif (( free >= 1048576 || free * 2 >= total )); then echo ""
    else echo $(( free / 131072 * 131072 ))
    fi
}

# asctime: Python's time.asctime() now ("Thu Dec 11 10:22:33 2026", the
# day padded with a space).
asctime() { LC_ALL=C date '+%a %b %e %H:%M:%S %Y'; }

# fstab_text ASCTIME BTRFS_UUID BOOT_UUID ESP_UUID: /etc/fstab as blivet's
# FSTabManager writes it through libmount: the intro comment (a blank line
# first), then "spec file vfstype mntopts freq passno" sorted by mount point:
# btrfs no fsck (0 0), ext4 dump and fsck (1 2), the ESP fsck (0 2).
fstab_text() {
    printf '\n#\n# /etc/fstab\n# Created by anaconda on %s\n#\n' "$1"
    printf "# Accessible filesystems, by reference, are maintained under '/dev/disk/'.\n"
    printf '# See man pages fstab(5), findfs(8), mount(8) and/or blkid(8) for more info.\n#\n'
    printf "# After editing this file, run 'systemctl daemon-reload' to update systemd\n"
    printf '# units generated from this file.\n#\n'
    printf 'UUID=%s / btrfs subvol=root,compress=%s,x-systemd.device-timeout=0 0 0\n' "$2" "$BTRFS_COMPRESS"
    printf 'UUID=%s /boot ext4 defaults 1 2\n' "$3"
    printf 'UUID=%s /boot/efi vfat umask=0077,shortname=winnt 0 2\n' "$4"
    printf 'UUID=%s /home btrfs subvol=home,compress=%s,x-systemd.device-timeout=0 0 0\n' "$2" "$BTRFS_COMPRESS"
}

# crypttab_text LUKS_UUID: CryptTab.crypttab's line, with the options
# _adjust_luks_options gives the root's volume.
crypttab_text() { printf 'luks-%s UUID=%s none discard,x-initrd.attach\n' "$1" "$1"; }

# initrd_crypttab_text LUKS_UUID: that line as host-only dracut 111 copies it
# into the initramfs (modules.d/70crypt/module-setup.sh): x-initrd.attach
# makes it keep the line whatever devices it found, and it rewrites the
# device field UUID=<U> to /dev/disk/by-uuid/<U>, fields one space apart.
initrd_crypttab_text() { printf 'luks-%s /dev/disk/by-uuid/%s none discard,x-initrd.attach\n' "$1" "$1"; }

# grub_args LUKS_UUID: the kernel arguments Anaconda collects
# (GRUB_CMDLINE_LINUX): the volume's rd.luks.uuid, then rhgb quiet
# (Plymouth installed, the console a VT); no crashkernel (kdump off).
grub_args() { printf 'rd.luks.uuid=luks-%s rhgb quiet\n' "$1"; }

# grub_defaults_text ARGS: GRUB2.write_defaults's /etc/default/grub.
grub_defaults_text() {
    printf 'GRUB_TIMEOUT=5\n'
    printf "GRUB_DISTRIBUTOR=\"\$(sed 's, release .*\$,,g' /etc/system-release)\"\n"
    printf 'GRUB_DEFAULT=saved\nGRUB_DISABLE_SUBMENU=true\nGRUB_TERMINAL_OUTPUT="console"\n'
    printf 'GRUB_CMDLINE_LINUX="%s"\n' "$1"
    printf 'GRUB_DISABLE_RECOVERY="true"\nGRUB_ENABLE_BLSCFG=true\n'
}

# kernel_cmdline BTRFS_UUID LUKS_UUID: what grub2-mkconfig's 10_linux
# (update_bls_cmdline) writes to /etc/kernel/cmdline and every BLS entry's
# options: root=, ro, rootflags=subvol=root (/ is a subvolume), then
# GRUB_CMDLINE_LINUX; one space more for the empty
# GRUB_CMDLINE_LINUX_DEFAULT (not printed here: the checks allow it).
kernel_cmdline() { printf 'root=UUID=%s ro rootflags=subvol=root %s\n' "$1" "$(grub_args "$2")"; }

# sysconfig_kernel_text PACKAGE: _write_sysconfig_kernel's file.
sysconfig_kernel_text() {
    printf '# UPDATEDEFAULT specifies if kernel-install should make\n# new kernels the default\nUPDATEDEFAULT=yes\n\n'
    printf '# DEFAULTKERNEL specifies the default kernel package type\nDEFAULTKERNEL=%s\n' "$1"
}

# anaconda_sysconfig_text: ConfigurePostInstallationToolsTask's
# /etc/sysconfig/anaconda (ConfigParser's writer: " = ", a blank line after
# the section).
anaconda_sysconfig_text() {
    printf '# This file has been generated by the Anaconda Installer %s\n\n' "$ANACONDA_VERSION"
    printf '[General]\npost_install_tools_disabled = 0\n\n'
}

# adjtime_text FILE: _write_etc_adjtime: FILE's first two lines (or the
# defaults when there's no FILE), then UTC.
adjtime_text() {
    if [[ -r $1 ]]; then head -n 2 "$1"; else printf '0.0 0 0.0\n0\n'; fi
    printf 'UTC\n'
}

# x11_keyboard_text LAYOUT: systemd-localed's 00-keyboard.conf, which the
# installer copies from the live system after setting the layout there.
x11_keyboard_text() {
    printf "# Written by systemd-localed(8), read by systemd-localed and Xorg. It's\n"
    printf '# probably wise not to edit this file manually. Use localectl(1) to\n# update this file.\n'
    printf 'Section "InputClass"\n        Identifier "system-keyboard"\n        MatchIsKeyboard "on"\n'
    printf '        Option "XkbLayout" "%s"\nEndSection\n' "$1"
}

# efi_entries_named LABEL: the BootXXXX numbers of efibootmgr's output (on
# stdin) whose label is LABEL, as remove_efi_boot_target parses it (the
# name ends at a tab; the number is hex).
efi_entries_named() {
    awk -v want="$1" '
        { slot = $1; rest = $0; sub(/^[^ \t]+[ \t]+/, "", rest); if (rest == $0) next
          split(rest, f, "\t"); if (f[1] == want) { id = substr(slot, 5, 4); if (id ~ /^[0-9A-Fa-f]+$/) print id } }'
}

# relabel_dirs ROOT: restorecon -ir's list, the ones that exist under ROOT
# (-i), as paths of the installed system; /dev left out (the target's is the
# rescue's while mounted; its mount point is labelled with the rest of what
# has none).
relabel_dirs() {
    local d
    for d in $RELABEL_DIRS; do
        [[ $d == /dev ]] && continue
        if [[ -e $1$d || -L $1$d ]]; then printf '%s\n' "$d"; fi
    done
    return 0
}

# --- Arguments --------------------------------------------------------------------------
[[ $# -eq 4 ]] || die "$USAGE"
SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
[[ $EUID -eq 0 ]] || die "run it as root"
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
bits=$(cat /sys/firmware/efi/fw_platform_size 2>/dev/null || echo 64)
[[ $bits == 64 ]] || die "the firmware is ${bits}-bit: the installer would install shimia32"
[[ -s $ISO ]] || die "no $ISO"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
KEY=$KEYS/disk-passphrase
check_passphrase "$KEY"
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot losetup cryptsetup find cmp od modprobe tac; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw erofs /proc/filesystems || modprobe erofs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true
grep -qw erofs /proc/filesystems || die "this kernel can't mount EROFS (the ISO's live root, LiveOS/squashfs.img)"

step "checking $(basename "$ISO")"
[[ $(stat -c %s "$ISO") == "$ISO_BYTES" ]] || die "$ISO is $(stat -c %s "$ISO") bytes, not $ISO_BYTES"
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256 (ultramarine-45-live-anaconda-x86_64.iso)"

# The disk, by serial and nothing else: not USB, nor the one holding the ISO
# or the keys (the backup drive), nor the rescue system's.  findmnt -v: the
# device alone, without a "[/subvol]" or bind-mount fsroot suffix, which
# lsblk wouldn't take.
holders() { lsblk -snlpo NAME,TYPE "$1" 2>/dev/null | awk '$2 == "disk" { print $1 }'; }
on_disk() { holders "$1" | grep -qxF "$2"; }
disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$SERIAL" '$2 == "disk" && $3 == s { print $1 }')
[[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] || die "not exactly one disk has serial $SERIAL (found: $(paste -sd ' ' - <<<"${disks:-none}"))"
DISK=$disks
[[ $(lsblk -dno TRAN "$DISK" | tr -d ' ') != usb ]] || die "$DISK (serial $SERIAL) is a USB disk"
for p in "$ISO" "$KEYS"; do
    src=$(findmnt -nvro SOURCE --target "$p") && [[ -n $src ]] || die "can't tell which device holds $p"
    ! on_disk "$src" "$DISK" || die "$p is on $DISK"
done
if src=$(findmnt -nvro SOURCE /cdrom 2>/dev/null) && [[ -n $src ]]; then
    ! on_disk "$src" "$DISK" || die "the rescue system is on $DISK"
fi
if lsblk -nro MOUNTPOINTS "$DISK" | grep -q .; then die "something on $DISK is mounted"; fi
size_gib=$(( $(blockdev --getsize64 "$DISK") / 1073741824 ))
(( size_gib >= MIN_DISK_GIB )) || die "$DISK is $size_gib GiB: the install needs $MIN_DISK_GIB GiB or more"
part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }
ESP=$(part 1) BOOTP=$(part 2) ROOTP=$(part 3)

# --- The live system: the ISO's EROFS under a tmpfs, chrooted into -----------------------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.  The target is mounted inside the live root, at the
# installer's /mnt/sysroot, so the live tools see it.
MAP=""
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
cleanup() {
    set +e
    teardown
    if [[ -n $MAP && -e /dev/mapper/$MAP ]]; then cryptsetup close "$MAP"; fi
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "ultramarine-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
# mkdir is the lock: a run that loses the race stops here, before its EXIT
# trap could tear down the winner's $W.
mkdir -m 700 "$W" 2>/dev/null || die "$W appeared meanwhile: another run"
trap cleanup EXIT
mount -t tmpfs -o size=2G,mode=0700 bko-ultramarine "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
IMGF=$W/iso/LiveOS/squashfs.img
[[ -f $IMGF ]] || die "$ISO has no LiveOS/squashfs.img"
# EROFS's magic, 0xE0F5E1E2 little-endian, at byte 1024.
[[ $(od -An -tx1 -j 1024 -N 4 "$IMGF" | tr -d ' \n') == e2e1f5e0 ]] || die "$ISO's LiveOS/squashfs.img isn't EROFS"
mount -t erofs -o loop,ro "$IMGF" "$W/lower"
SQ=$W/lower L=$W/live
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
if ! grep -qx 'ID=ultramarine' "$L/usr/lib/os-release" || ! grep -qx 'VERSION_ID=45' "$L/usr/lib/os-release"; then
    die "the ISO's live root isn't Ultramarine 45"
fi
grep -qx 'Variant=plasma' "$L/.buildstamp" || die "the ISO's .buildstamp isn't the Plasma edition's"
[[ -d $L/usr/share/cockpit/anaconda-webui ]] || die "the ISO's live root has no anaconda-webui (the installer this replays)"
if ! grep -qE '^efi_dir *= *fedora$' "$L/etc/anaconda/profile.d/ultramarine.conf" ||
    ! grep -qE '^btrfs_compression *= *zstd:1$' "$L/etc/anaconda/profile.d/ultramarine.conf"; then
    die "the installer's profile (ultramarine.conf) isn't the one this replays"
fi
[[ -e $SQ/.unconfigured ]] || die "the image has no /.unconfigured (Taidan's first-boot marker)"
# shellcheck disable=SC1091
echo "image: $(. "$L/usr/lib/os-release" && echo "$PRETTY_NAME"), $(sed -n 's/^Version=//p' "$L/.buildstamp")"
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
live() { chroot "$L" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
for t in sfdisk mkfs.vfat mke2fs cryptsetup mkfs.btrfs btrfs rsync hwclock setfiles python3; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done

# --- Storage: erase, the table, the file systems, LUKS -----------------------------------
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
for n in $(lsblk -lnpo NAME "$DISK"); do swapoff "$n" 2>/dev/null || true; done
# What sits on $DISK's partitions, children first (each once: an md array on
# two partitions is listed under both).  Wiping one that also sits on
# another disk (an md array, an LV of a wider volume group) would write
# there too, so any such stops the run; the rest (a LUKS volume, an LV the
# rescue activated, an md array) is taken down, and only then are the
# partitions and the disk wiped.
stack=$(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 != "disk" && $2 != "part" && !seen[$1]++' | tac) ||
    die "lsblk can't list what sits on $DISK"
while read -r n t; do
    [[ -n $n ]] || continue
    case $t in crypt|lvm|raid*) ;; *) die "$n on $DISK is a $t: this script takes down only crypt, lvm and raid holders" ;; esac
    others=$(lsblk -snlpo NAME,TYPE "$n" | awk -v d="$DISK" '$2 == "disk" && $1 != d { print $1 }' | sort -u | paste -sd ' ' -) ||
        die "lsblk can't tell which disks $n sits on"
    [[ -z $others ]] || die "$n ($t) on $DISK also sits on $others: take it down by hand first"
done <<<"$stack"
while read -r n t; do
    case $t in
    crypt) cryptsetup close "$n" ;;
    lvm) command -v dmsetup >/dev/null || die "this system has no dmsetup for $n"; dmsetup remove "$n" ;;
    raid*) command -v mdadm >/dev/null || die "this system has no mdadm for $n"; mdadm --stop "$n" ;;
    esac
done <<<"$stack"
lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 != "disk" && $2 != "part" { f = 1 } END { exit f }' ||
    die "something still sits on $DISK's partitions"
lsblk -lnpo NAME "$DISK" | sort -r | xargs wipefs -aq
# Zero the first 4 MiB and the last 1 MiB (old GPT backup header, signatures).
sectors=$(blockdev --getsz "$DISK")
dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none
blockdev --rereadpt "$DISK" 2>/dev/null || true
udevadm settle

lss=$(blockdev --getss "$DISK")
total=$(( $(blockdev --getsize64 "$DISK") / lss ))
step "partitioning: ESP ${ESP_MIB} MiB, /boot ${BOOT_MIB} MiB, LUKS2 the rest (${lss}-byte sectors)"
layout_sfdisk "$lss" "$total" | live sfdisk --quiet --wipe always "$DISK"
udevadm settle
for _ in $(seq 20); do [[ -b $ESP && -b $BOOTP && -b $ROOTP ]] && break; sleep 1; udevadm settle; done
[[ -b $ESP && -b $BOOTP && -b $ROOTP ]] || die "no $ESP, $BOOTP and $ROOTP after partitioning"
for p in "$ESP" "$BOOTP" "$ROOTP"; do dd if=/dev/zero of="$p" bs=1M count=4 conv=fsync status=none; done

step "file systems and LUKS2, with the live system's tools (blivet's and libblockdev's calls)"
live mkfs.vfat -I --mbr=no "$ESP" >/dev/null
live mke2fs -q -t ext4 -F "$BOOTP"
luks_opts=()
read -r -a luks_opts <<<"$(luks_sector_args "$(blockdev --getss "$ROOTP")" "$(blockdev --getpbsz "$ROOTP")")"
mem=$(luks_memory_kib "$(awk '$1 == "MemAvailable:" { print $2 }' /proc/meminfo)" "$(awk '$1 == "MemTotal:" { print $2 }' /proc/meminfo)")
[[ -z $mem ]] || luks_opts+=(--pbkdf-memory "$mem")
live cryptsetup --type luks2 --cipher "$LUKS_CIPHER" --key-size "$LUKS_KEY_BITS" "${luks_opts[@]}" \
    --batch-mode --force-password luksFormat --key-file=- "$ROOTP" <"$KEY"
LUKS_UUID=$(live cryptsetup luksUUID "$ROOTP")
[[ $LUKS_UUID =~ ^[0-9a-f-]{36}$ ]] || die "$ROOTP's LUKS UUID is \"$LUKS_UUID\""
MAP=luks-$LUKS_UUID
# blivet's _post_create: the persistent allow-discards flag (written here as
# the volume opens; the installer's later open takes it from the header).
live cryptsetup open --allow-discards --persistent --key-file=- "$ROOTP" "$MAP" <"$KEY"
live cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID|Flags):|^\s+(cipher|PBKDF|Memory|sector):' || true
udevadm settle
live mkfs.btrfs --label "$BTRFS_LABEL" "/dev/mapper/$MAP" >/dev/null
udevadm settle
uuid() { blkid -s UUID -o value "$1"; }
ESP_UUID=$(uuid "$ESP") BOOT_UUID=$(uuid "$BOOTP") BTRFS_UUID=$(uuid "/dev/mapper/$MAP")
[[ -n $ESP_UUID && -n $BOOT_UUID && -n $BTRFS_UUID ]] || die "no UUID for $ESP, $BOOTP or /dev/mapper/$MAP"
# The subvolumes, made on the volume's top level as blivet does.
bt=$(live mktemp -d /tmp/btrfs-tmp.XXXXXXXX)
mount -t btrfs "/dev/mapper/$MAP" "$L$bt"
for s in root home; do live btrfs subvolume create "$bt/$s" >/dev/null; done
umount "$L$bt"; rmdir "$L$bt"

# --- Mount the target as the installer does -----------------------------------------------
T=$L$SYSROOT
step "mounting the target at $SYSROOT"
mkdir -p "$T"
mount -t btrfs -o "subvol=root,compress=$BTRFS_COMPRESS" "/dev/mapper/$MAP" "$T"
mkdir -p "$T/home"; mount -t btrfs -o "subvol=home,compress=$BTRFS_COMPRESS" "/dev/mapper/$MAP" "$T/home"
mkdir -p "$T/boot"; mount -t ext4 -o defaults "$BOOTP" "$T/boot"
mkdir -p "$T/boot/efi"; mount -t vfat -o umask=0077,shortname=winnt "$ESP" "$T/boot/efi"
# The special file systems' mount points, made before the copy as blivet's
# are (the copy leaves out /dev, /proc, /sys and /run themselves).
mkdir -p "$T/dev" "$T/proc" "$T/sys" "$T/run"

# --- The payload: InstallFromImageTask's three rsync passes ------------------------------
step "the payload: rsync of the live image to /"
mkdir -p "$L/tmp/bko-erofs"; mount --bind "$SQ" "$L/tmp/bko-erofs"
t0=$(date +%s)
set +e
live rsync -pogAXtlHrDx --stats --info=flist2,name,progress2 --no-inc-recursive \
    --exclude /dev/ --exclude /proc/ --exclude '/tmp/*' --exclude /sys/ --exclude /run/ --exclude '/boot/*rescue*' \
    --exclude /boot/loader/ --exclude /boot/efi/ --exclude /boot/grub2/ --exclude /etc/sysconfig/ \
    --exclude /usr/lib/grub/ --exclude /etc/machine-id --exclude /etc/machine-info \
    /tmp/bko-erofs/ "$SYSROOT" >"$W/rsync-root.log" 2>&1
rc=$?
set -e
grep -aE '^(Number of files|Total file size|Total transferred file size):' "$W/rsync-root.log" | sed 's/^/    /' || true
[[ $rc -eq 0 ]] || { grep -av '^ ' "$W/rsync-root.log" | grep -a -i -m 5 'error\|failed' >&2 || true; die "rsync of / failed with $rc"; }
# /boot/efi apart (FAT): -rx, no metadata.
if [[ -d $SQ/boot/efi ]]; then
    live rsync -rx --stats --info=flist2,name,progress2 --no-inc-recursive --exclude /boot/efi/loader/ \
        /tmp/bko-erofs/boot/efi/ "$SYSROOT/boot/efi" >"$W/rsync-efi.log" 2>&1 || die "rsync of /boot/efi failed (rsync-efi.log in $W)"
fi
# The KIWI fixup: -rx again, no xattrs, times or links.
for rel in boot/grub2 etc/sysconfig usr/lib/grub; do
    [[ -e $SQ/$rel ]] || continue
    mkdir -p "$T/$rel"
    live rsync -rx --no-inc-recursive "/tmp/bko-erofs/$rel/" "$SYSROOT/$rel" >>"$W/rsync-kiwi.log" 2>&1 ||
        die "rsync of /$rel failed"
done
umount "$L/tmp/bko-erofs"; rmdir "$L/tmp/bko-erofs"
echo "copy took $(( $(date +%s) - t0 )) s, $(du -sh -x "$T" | cut -f1) in /"
# Files written below from outside the target: none may be a link out of it
# (an absolute link would land on the rescue's own file).
for f in etc/fstab etc/crypttab etc/sysconfig/kernel etc/sysconfig/anaconda etc/default/grub etc/adjtime \
    etc/locale.conf etc/vconsole.conf etc/X11/xorg.conf.d/00-keyboard.conf etc/hostname root/anaconda-ks.cfg \
    root/tester-password etc/ssh/sshd_config.d/10-backshot1.conf; do
    [[ ! -L $T/$f || $(readlink "$T/$f") != /* ]] || die "the image's /$f is a link to $(readlink "$T/$f")"
done
kvers=("$T"/usr/lib/modules/*/)
[[ ${#kvers[@]} -eq 1 && -d ${kvers[0]} ]] || die "the image has ${#kvers[@]} kernels in /usr/lib/modules; Ultramarine's live image has one"
kver=$(basename "${kvers[0]}")
[[ -s $T/usr/lib/modules/$kver/vmlinuz && -s $T/boot/vmlinuz-$kver ]] || die "the image has no vmlinuz for $kver"

# --- The new system, chrooted into ---------------------------------------------------------
mount --bind /dev "$T/dev"
mount -t proc proc "$T/proc"
mount -t sysfs sysfs "$T/sys"
mount -t efivarfs efivarfs "$T/sys/firmware/efi/efivars"
mount -t tmpfs -o mode=0755 tmpfs "$T/run"
if [[ -d /run/udev ]]; then mkdir -p "$T/run/udev"; mount --bind /run/udev "$T/run/udev"; fi
in_root() { chroot "$T" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root LANG=C.UTF-8 GRUB_DISABLE_OS_PROBER=true "$@"; }

# --- WriteConfigurationTask: fstab and crypttab ---------------------------------------------
step "fstab and crypttab"
fstab_text "$(asctime)" "$BTRFS_UUID" "$BOOT_UUID" "$ESP_UUID" >"$W/fstab"
rm -f "$T/etc/fstab"; cat "$W/fstab" >"$T/etc/fstab"
( umask 077; crypttab_text "$LUKS_UUID" >"$T/etc/crypttab" )
grep -v '^#' "$T/etc/fstab" | grep . | sed 's/^/    /'
sed 's/^/    /' "$T/etc/crypttab"

# --- The boot loader (install_bootloader_with_tasks) ---------------------------------------
# install_bootloader: InstallBootloaderTask, EFIGRUB's install() and
# write_config().
CMDLINE_ARGS=$(grub_args "$LUKS_UUID")
install_bootloader() {
    local slot mid
    for slot in $(in_root efibootmgr 2>/dev/null | efi_entries_named "$EFI_LABEL"); do
        in_root efibootmgr -b "$slot" -B >/dev/null || die "efibootmgr couldn't remove Boot$slot ($EFI_LABEL)"
    done
    in_root efibootmgr -c -w -L "$EFI_LABEL" -d "$DISK" -p 1 -l "\\EFI\\$EFI_DIR\\shimx64.efi" >/dev/null ||
        die "efibootmgr couldn't make the NVRAM entry"
    in_root gen_grub_cfgstub /boot/grub2 "/boot/efi/EFI/$EFI_DIR" || die "gen_grub_cfgstub failed"
    grub_defaults_text "$CMDLINE_ARGS" >"$T/etc/default/grub"
    in_root grub2-editenv - create || echo "grub2-editenv create failed (the installer goes on)"
    mid=$(cat "$T/etc/machine-id")
    in_root grub2-set-default "$mid-$kver" || echo "grub2-set-default failed (the installer goes on)"
    in_root grub2-editenv - set menu_auto_hide=1 boot_success=1 || echo "grub2-editenv set failed (the installer goes on)"
    in_root grub2-mkconfig -o /boot/grub2/grub.cfg >/dev/null 2>&1 || die "grub2-mkconfig -o /boot/grub2/grub.cfg failed"
}
# write_sysconfig_kernel: ConfigureBootloaderTask's file.
write_sysconfig_kernel() {
    local pkg
    pkg=$(in_root rpm -qf --qf '%{NAME}\n' "/boot/vmlinuz-$kver" 2>/dev/null | head -n 1)
    [[ -n $pkg && $pkg != *" "* ]] || die "rpm owns no /boot/vmlinuz-$kver"
    sysconfig_kernel_text "$pkg" >"$T/etc/sysconfig/kernel"
}

step "the boot loader: machine-id, BLS entries, $EFI_LABEL's NVRAM entry, GRUB"
rm -f "$T/etc/machine-id"
in_root systemd-machine-id-setup >/dev/null
[[ -s $T/etc/machine-id ]] || die "systemd-machine-id-setup made no /etc/machine-id"
for f in "$T"/etc/kernel/postinst.d/*; do
    [[ -f $f && -x $f ]] || continue
    in_root "${f#"$T"}" "$kver" "/boot/vmlinuz-$kver" || true
done
write_sysconfig_kernel
rm -f "$T"/boot/loader/entries/*.conf
for f in vmlinuz vmlinuz-dtbloader.efi; do
    [[ -e $T/usr/lib/modules/$kver/$f ]] || continue
    in_root kernel-install add "$kver" "/lib/modules/$kver/$f" >"$W/kernel-install.log" 2>&1 ||
        { tail -n 5 "$W/kernel-install.log" >&2; die "kernel-install add $kver failed"; }
done
in_root grub2-mkconfig -o /etc/grub2.cfg >/dev/null 2>&1 || die "grub2-mkconfig -o /etc/grub2.cfg failed"
install_bootloader

# --- The configuration queue ------------------------------------------------------------------
step "time zone $TZONE, services, localization $LOCALE, the firewall, root's chage"
[[ -e $T/usr/share/zoneinfo/$TZONE ]] || die "the image has no zoneinfo for $TZONE"
rm -f "$T/etc/localtime"
ln -s "../usr/share/zoneinfo/$TZONE" "$T/etc/localtime"
adjtime_text "$T/etc/adjtime" >"$W/adjtime"
cat "$W/adjtime" >"$T/etc/adjtime"
live hwclock --systohc --utc 2>/dev/null || echo "hwclock: couldn't set the RTC (the installer goes on too)"
in_root systemctl enable chronyd.service >/dev/null 2>&1 || true
# Services: no initial-setup to disable; default.target graphical when a
# package provides service(graphical-login); the post-install tools file.
target=multi-user.target
in_root rpm -q --whatprovides 'service(graphical-login)' >/dev/null 2>&1 && target=graphical.target
[[ -d $T/etc/systemd/system ]] || die "the image has no /etc/systemd/system"
[[ ! -L $T/etc/systemd/system/default.target ]] || rm "$T/etc/systemd/system/default.target"
ln -s "/usr/lib/systemd/system/$target" "$T/etc/systemd/system/default.target"
anaconda_sysconfig_text >"$T/etc/sysconfig/anaconda"
# Localization: LANG, the X layout localed wrote on the live system, the
# console's keymap and font.
printf 'LANG="%s"\n' "$LOCALE" >"$T/etc/locale.conf"
mkdir -p "$T/etc/X11/xorg.conf.d"
x11_keyboard_text "$VC_KEYMAP" >"$T/etc/X11/xorg.conf.d/00-keyboard.conf"
printf 'KEYMAP="%s"\nFONT="%s"\n' "$VC_KEYMAP" "$VC_FONT" >"$T/etc/vconsole.conf"
# The firewall: FirewallMode.DEFAULT, ssh always let in.
in_root firewall-offline-cmd --enabled --service=ssh >/dev/null 2>&1 || echo "firewall-offline-cmd failed (the installer goes on)"
# Users: no user, root's password left alone, its last-change field cleared.
in_root chage -d "" root || echo "chage failed (the installer goes on)"
if [[ -e $T/usr/lib/systemd/system/kdump.service ]]; then in_root systemctl disable kdump.service >/dev/null 2>&1 || true; fi

step "the initramfs (host-only dracut), then the boot loader again (/ is btrfs)"
in_root depmod -a "$kver"
in_root dracut -f "/boot/initramfs-$kver.img" "$kver" >"$W/dracut.log" 2>&1 ||
    { tail -n 5 "$W/dracut.log" >&2; die "dracut failed"; }
write_sysconfig_kernel
install_bootloader

# anaconda-ks.cfg and the logs: stand-ins (this script isn't Anaconda).
note="ultramarine-bootstrap.sh (BackOtter) replayed Anaconda's installation from the rescue system"
( umask 077
  printf "# Generated by Anaconda %s\n# %s: a note, not the installer's kickstart.\n" "$ANACONDA_VERSION" "$note" >"$T/root/anaconda-ks.cfg"
  mkdir -p "$T/var/log/anaconda"
  for f in anaconda.log program.log packaging.log storage.log dbus.log journal.log; do echo "$note" >"$T/var/log/anaconda/$f"; done )
chmod 755 "$T/var/log/anaconda"

# --- Checks of the installer's result -------------------------------------------------------
step "checking the boot setup"
want=$(kernel_cmdline "$BTRFS_UUID" "$LUKS_UUID")
got=$(cat "$T/etc/kernel/cmdline")
[[ $got == "$want" || $got == "$want " ]] || die "/etc/kernel/cmdline is \"$got\", not \"$want\""
mid=$(cat "$T/etc/machine-id")
entries=("$T"/boot/loader/entries/*.conf)
[[ -f $T/boot/loader/entries/$mid-$kver.conf && -f $T/boot/loader/entries/$mid-0-rescue.conf ]] ||
    die "the BLS entries aren't $mid-$kver.conf and $mid-0-rescue.conf: $(cd "$T/boot/loader/entries" && ls)"
for e in "${entries[@]}"; do
    o=$(sed -n 's/^options //p' "$e")
    [[ $o == "$want" || $o == "$want " ]] || die "${e#"$T"}'s options are \"$o\""
done
grep -q '^blscfg' "$T/boot/grub2/grub.cfg" || die "/boot/grub2/grub.cfg doesn't read the BLS entries"
! grep -q '^[[:space:]]*menuentry .*(on /dev/' "$T/boot/grub2/grub.cfg" ||
    die "/boot/grub2/grub.cfg lists another disk's system (os-prober ran)"
grep -q "fs-uuid --set=dev $BOOT_UUID\$" "$T/boot/efi/EFI/$EFI_DIR/grub.cfg" || die "the ESP's EFI/$EFI_DIR/grub.cfg doesn't find /boot ($BOOT_UUID)"
for f in shimx64.efi grubx64.efi; do [[ -s $T/boot/efi/EFI/$EFI_DIR/$f ]] || die "no EFI/$EFI_DIR/$f on the ESP"; done
grep -q "^saved_entry=$mid-$kver\$" "$T/boot/grub2/grubenv" || die "grubenv's saved_entry isn't $mid-$kver"
initrd_mods=$(in_root lsinitrd -m "/boot/initramfs-$kver.img" 2>/dev/null)
for m in systemd crypt; do grep -qx "$m" <<<"$initrd_mods" || die "the initramfs has no dracut module $m"; done
initrd_tab=$(in_root lsinitrd -f etc/crypttab "/boot/initramfs-$kver.img" 2>"$W/lsinitrd.err") ||
    die "lsinitrd can't read the initramfs's /etc/crypttab: $(head -n 3 "$W/lsinitrd.err")"
if [[ $(grep -cv '^$' <<<"$initrd_tab") != 1 ]] || ! grep -qxF "$(initrd_crypttab_text "$LUKS_UUID")" <<<"$initrd_tab"; then
    awk '{ print "    initramfs crypttab: " $0 }' <<<"$initrd_tab" >&2
    die "the initramfs's /etc/crypttab isn't dracut's copy of the volume's line: it couldn't unlock the root"
fi
initrd_list=$(in_root lsinitrd "/boot/initramfs-$kver.img" 2>/dev/null) || die "lsinitrd can't list /boot/initramfs-$kver.img"
! grep -qE '(^|[[:space:]])(\./)?crypto_keyfile\.bin$' <<<"$initrd_list" || die "the initramfs has a crypto_keyfile.bin"
partuuid=$(blkid -s PARTUUID -o value "$ESP")
in_root efibootmgr -v | grep -F "$EFI_LABEL" | grep -iF "\\EFI\\$EFI_DIR\\shimx64.efi" | grep -qi "$partuuid" ||
    die "no NVRAM entry $EFI_LABEL for EFI/$EFI_DIR/shimx64.efi on $ESP ($partuuid)"

# --- First boot: Taidan's root steps, stood in for ------------------------------------------
step "Taidan's first boot, stood in for: $USERNAME, host name $HOST, $LOCALE, $TZONE"
[[ -e $T/usr/lib/systemd/system/taidan-initial-setup-reconfiguration.service ]] || die "the image has no Taidan trigger unit"
in_root useradd -c "$USERNAME" -m -G wheel -- "$USERNAME"
umask 077
pw=$(head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20)
printf '%s\n' "$pw" >"$T/root/tester-password"
umask 022
chmod 600 "$T/root/tester-password"
printf '%s:%s\n' "$USERNAME" "$pw" | in_root chpasswd
unset pw
in_root usermod -aG video "$USERNAME"
echo "$HOST" >"$T/etc/hostname"
printf 'LANG=%s\n' "$LOCALE" >"$T/etc/locale.conf"
in_root systemctl enable chronyd.service >/dev/null 2>&1 || true
rm -f "$T/.unconfigured" "$T/var/.unconfigured"
in_root systemctl disable taidan-initial-setup-reconfiguration.service >/dev/null 2>&1 || true

# --- BackShot1's SSH -------------------------------------------------------------------------
step "SSH for BackShot1: root by key only, the fixed host key, sshd, avahi, mdns"
for u in sshd.service avahi-daemon.service; do
    [[ -e $T/usr/lib/systemd/system/$u ]] || die "the image has no $u"
done
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -d -m 755 "$T/etc/ssh/sshd_config.d"
printf '# BackShot1: root by key only (ultramarine-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
    >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_root ssh-keygen -A >/dev/null
in_root systemctl enable sshd.service avahi-daemon.service >/dev/null 2>&1 || die "couldn't enable sshd and avahi-daemon"
fw=$(in_root firewall-offline-cmd --list-services 2>/dev/null || true)
[[ " $fw " == *" mdns "* ]] || in_root firewall-offline-cmd --add-service=mdns >/dev/null 2>&1 || die "couldn't let mdns through firewalld"

step "facts"
lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE "$DISK"
live cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID|Flags):|^\s+(cipher|PBKDF|Memory|sector|Key):' | sort -u
live btrfs subvolume list "$SYSROOT"
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS -R "$T" | grep -vE " (proc|sysfs|tmpfs|efivarfs|devtmpfs) " | sed "s|^$T|/|; s|^//|/|"
cat "$T/etc/kernel/cmdline"
(cd "$T/boot/loader/entries" && ls)
find "$T/boot/efi" -type f | sed "s|^$T||" | sort
in_root efibootmgr -v | grep -Ev '^ +(dp|data):' || true
echo "default target: $(in_root systemctl get-default 2>&1 || true)"
for u in sshd avahi-daemon firewalld chronyd taidan-initial-setup-reconfiguration; do
    echo "$u: $(in_root systemctl is-enabled "$u" 2>&1 || true)"
done
echo "display-manager.service: $(readlink "$T/etc/systemd/system/display-manager.service" || echo none)"
echo "firewalld: $(in_root firewall-offline-cmd --list-services 2>&1 || true)"
in_root id "$USERNAME"
getent_shell=$(awk -F: -v u="$USERNAME" '$1 == u { print $7 }' "$T/etc/passwd")
echo "$USERNAME's shell: $getent_shell"
ls -l "$T/root/tester-password" "$T/etc/crypttab"
ssh-keygen -lf "$T/etc/ssh/ssh_host_ed25519_key.pub" 2>/dev/null || cat "$T/etc/ssh/ssh_host_ed25519_key.pub"
df -h "$T" "$T/boot" "$T/boot/efi"

# --- The last checks -------------------------------------------------------------------------
if ! cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" ||
    ! cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"; then
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
fi
[[ ! -e $T/.unconfigured && ! -e $T/var/.unconfigured ]] || die "Taidan's marker is still there"
[[ $(stat -c %a "$T/etc/crypttab") == 600 ]] || die "/etc/crypttab isn't mode 600"
if [[ $(grep -cv '^$' "$T/etc/crypttab") != 1 ]] || ! grep -qxF "$(crypttab_text "$LUKS_UUID")" "$T/etc/crypttab"; then
    die "/etc/crypttab isn't the installer's one line"
fi
[[ ! -e $T/crypto_keyfile.bin ]] || die "the system has /crypto_keyfile.bin"
# The passphrase in no file of the new system's /etc, /root, /boot,
# /var/log, /home or temp dirs (read by grep from the key file: never a
# command line).  Not /var/lib: it holds the image's bulk (flatpak, rpm),
# which nothing here writes to.
leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" "$T/var/log" "$T/home" "$T/tmp" "$T/var/tmp" 2>/dev/null || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"

# --- SELinux labels (SetContextsTask, and what an SELinux kernel labels) ---------------------
step "SELinux labels: restorecon -ir's list, then every file without one"
for m in run/udev run sys/firmware/efi/efivars sys proc dev; do
    if findmnt -rn "$T/$m" >/dev/null; then umount "$T/$m"; fi
done
setype=$(sed -n 's/^SELINUXTYPE=//p' "$T/etc/selinux/config")
[[ $(sed -n 's/^SELINUX=//p' "$T/etc/selinux/config") == enforcing && -n $setype ]] || die "the image's SELinux isn't enforcing"
FC=$SYSROOT/etc/selinux/$setype/contexts/files/file_contexts
[[ -s $L$FC ]] || die "no $FC"
# The contexts checked against the image's own binary policy (-c): the
# rescue's kernel has none loaded.
pol=$(find "$T/etc/selinux/$setype/policy" -maxdepth 1 -name 'policy.[0-9]*' | sort -V | tail -n 1)
[[ -s $pol ]] || die "no binary policy in /etc/selinux/$setype/policy"
POL=${pol#"$L"}
mapfile -t dirs < <(relabel_dirs "$T" | sed "s|^|$SYSROOT|")
live setfiles -c "$POL" -r "$SYSROOT" -e "$SYSROOT/boot/efi" "$FC" "${dirs[@]}" ||
    die "setfiles over restorecon's list failed"
# unlabelled ROOT: the files under ROOT (NUL-separated) with no
# security.selinux, the ESP left out.
UNLABELLED_PY='import os, sys
root = sys.argv[1]
skip = os.path.join(root, "boot/efi")
def bare(p):
    try:
        os.getxattr(p, "security.selinux", follow_symlinks=False)
        return False
    except OSError:
        return True
if bare(root): sys.stdout.write(root + "\0")
for d, subdirs, files in os.walk(root):
    subdirs[:] = [s for s in subdirs if os.path.join(d, s) != skip]
    for n in subdirs + files:
        p = os.path.join(d, n)
        if bare(p): sys.stdout.write(p + "\0")'
n=$(live python3 -I -c "$UNLABELLED_PY" "$SYSROOT" | tr -cd '\0' | wc -c | tr -d ' ')
echo "$n files had no label (made on the rescue, or copied without one)"
if (( n > 0 )); then
    live python3 -I -c "$UNLABELLED_PY" "$SYSROOT" | live setfiles -c "$POL" -r "$SYSROOT" -0 -f - "$FC" ||
        die "setfiles over the unlabelled files failed"
fi
# policy_blames ROOT IMAGE FC: of the files under ROOT still without a label
# (NUL-separated, on stdin), the ones to stop for (on stdout).  One is let
# off, and named on stderr, only when the policy gives it no label
# (<<none>> in FC, as selabel_lookup and setfiles read it, so restorecon
# leaves it alone) and the image has it too, of the same type, with no
# label either (KIWI's setfiles skipped it: /var/lib/nfs/rpc_pipefs,
# rpc_pipefs's mount point).  The installer's rsync -X copies no label for
# it either (the source lists none); on the live system's SELinux kernel it
# keeps the one the kernel gave it at mkdir, which nothing here can know
# (the live session's context, rsync's timing), so it stays as the image
# has it.  Anything else without a label stops the run.
POLICY_BLAMES_PY='import errno, os, stat, sys, selinux
root, image, fc = sys.argv[1:4]
opt = selinux.selinux_opt()
opt.type, opt.value = selinux.SELABEL_OPT_PATH, fc
h = selinux.selabel_open(selinux.SELABEL_CTX_FILE, opt, 1)
def policy_none(rel, mode):
    try:
        selinux.selabel_lookup(h, rel, mode)
        return False
    except OSError as e:
        if e.errno == errno.ENOENT: return True
        raise
def image_bare(rel, mode):
    p = os.path.join(image, rel.lstrip("/"))
    try:
        if stat.S_IFMT(os.lstat(p).st_mode) != stat.S_IFMT(mode): return False
        os.getxattr(p, "security.selinux", follow_symlinks=False)
        return False
    except OSError as e:
        return e.errno == errno.ENODATA
broot = os.fsencode(root)
for b in sys.stdin.buffer.read().split(b"\0"):
    if not b: continue
    rel = os.fsdecode(b[len(broot):] or b"/")
    mode = os.lstat(b).st_mode
    if policy_none(rel, mode) and image_bare(rel, mode):
        sys.stderr.write("    %s: <<none>> in file_contexts, no label in the image: left so\n" % rel)
    else:
        sys.stdout.buffer.write(b + b"\0")'
mkdir -p "$L/tmp/bko-erofs"; mount --bind "$SQ" "$L/tmp/bko-erofs"
n=$(live python3 -I -c "$UNLABELLED_PY" "$SYSROOT" |
    live python3 -I -c "$POLICY_BLAMES_PY" "$SYSROOT" /tmp/bko-erofs "$FC" | tr -cd '\0' | wc -c | tr -d ' ') ||
    die "the check for files still without a label failed"
umount "$L/tmp/bko-erofs"; rmdir "$L/tmp/bko-erofs"
[[ $n == 0 ]] || die "$n files still have no SELinux label"
live sh -c "ls -Zd $SYSROOT/etc/crypttab $SYSROOT/root/.ssh/authorized_keys $SYSROOT/etc/ssh/ssh_host_ed25519_key $SYSROOT/home/$USERNAME" |
    sed "s|$SYSROOT||; s/^/    /" || true

step "unmounting"
sync
trap - EXIT
teardown
cryptsetup close "$MAP"
MAP=""
rmdir "$W"
sync
echo BKO-ULTRAMARINE-INSTALL-OK
