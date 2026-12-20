#!/bin/bash
# Install Linux Mint 27 "Adrien" Xfce (Ubuntu 26.04 underneath) on a real
# machine from another running Linux (the BackOtter rescue stick), the way
# Mint's own installer, live-installer 2026.12.14.1, does "Erase disk and
# install Linux Mint" with "Encrypt" ticked, for BackShot1
# (docs/design/mint27.md).  The installer's commands are replayed in its order
# from its code (/usr/lib/live-installer: installer.py, partitioning.py,
# main.py), and the tools it runs in the live session (parted, mkfs,
# cryptsetup, fallocate, mkswap, rsync, blkid) are the live system's own: the
# ISO's casper squashfs under a tmpfs overlay, chrooted into, as the live
# session is; what it runs in the installed system runs chrooted into the
# target, as its do_run_in_chroot does.  As root, on the rescue:
#
#   mint27-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       linuxmint-27-xfce-64bit.iso; its sha256 is checked here (the
#             one in the release's sha256sum.txt)
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the LUKS passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at the
#             installer's "Encrypt" and in the initramfs)
#
# The disk, as partitioning.full_disk_format and create_partitions make it
# (UEFI, so no bios_grub partition; GPT, parted --align optimal):
#   p1  1 MiB to 514 MiB, GPT name "EFI System Partition", boot flag (the
#       ESP type), mkfs.vfat -F 32, /boot/efi
#   p2  514 MiB to 2562 MiB, no GPT name, mkfs.ext4 -F, /boot
#   p3  2562 MiB to the end, no GPT name: mkfs.ext4 -F, then LUKS2
#       (cryptsetup luksFormat -c aes-xts-plain64 -h sha256 -s 512: cryptsetup
#       2.8's LUKS2 with argon2id), opened as cryptroot, mkfs.ext4 -F, /
# No LVM, no swap partition: a swapfile /swapfile (fallocate, chmod 600,
# mkswap) in the root file system.
#
# The swapfile's size, and BackShot1's R3: the installer's UI recommends,
# for a laptop (a system battery, or a portable DMI chassis type) whose root
# file system is big enough, RAM x 1.1, and then (the swapfile at least the
# RAM) writes /etc/default/grub.d/62_live-installer-resume.cfg with resume=
# and resume_offset=.  bko-holt refuses --reformat /=btrfs (R3) for a source
# that hibernates into a swap file (swap_refused).  So this run makes the
# swapfile SMALLER THAN THE RAM, as a person does in the UI's "Swapfile size
# (GB)": where the recommendation is at least the RAM, the person types the
# size the UI recommends for a computer that isn't a laptop (the square root
# of the RAM in GB, as its hint shows it, one decimal); anywhere else the
# recommendation stays.  No 62 drop-in, no resume_offset=, and R3 runs.  The
# size is printed ("swapfile: N MB").
#
# Then, in finish_installation's order: the host name and /etc/hosts, the
# locale (en_US: no l10n debs, no language support from the network), the
# time zone (Europe/Paris), the drivers (mint-drivers: a Broadcom card is
# refused here; NVIDIA only with install-nvidia on the live command line),
# the keyboard (pc105, us: console-setup and default/keyboard rewritten,
# setupcon --save-only), NetworkManager and Bluetooth settings (the live
# root's: none), mint-adjust.py (if the image has it), for LUKS the
# initramfs modules (aes-i586 aes_x86_64 dm-crypt dm-mod xts and the live
# session's GPU drivers), grub.d's 61_live-installer.cfg (GRUB_CMDLINE_LINUX
# cryptdevice=UUID=<LUKS UUID>:cryptroot root=/dev/mapper/cryptroot) and
# tmpfiles.d/encrypted-swap.conf; the pool's grub-efi-amd64-bin,
# -unsigned, -signed and shim-signed dpkg -i'd, shim's MOK removed,
# grub-install --force --target=x86_64-efi DISK with efivarfs bound in (so
# it makes the NVRAM entry for \EFI\ubuntu\shimx64.efi: GRUB_DISTRIBUTOR is
# "Ubuntu" in 50_linuxmint.cfg), memtest86+ purged, update-grub, grub-mkconfig
# twice, adjust-grub-title until a "Linux Mint" entry shows; update-initramfs
# -t -u -k all, the live hook removed, update-initramfs -u -k all again,
# adjust-grub-title, the initrd's sha1sum (it fails on Mint 27, which has no
# /var/lib/initramfs-tools; the installer ignores that, and so does this);
# dpkg --configure -a, autoremove;
# the logs in /var/log/installer.  Before that, in start_installation: the
# live packages (casper/filesystem.manifest-remove, less the en_US language
# packs and what they need, by the installer's own keep_language_packages)
# purged, the live leftovers removed, the user tester (adduser
# --disabled-password, its groups, chpasswd), root locked (passwd -dl),
# LightDM's greeter-hide-users=false, fstab and crypttab:
#
#   fstab     #### Static Filesystem Table File, then for /, /boot and
#             /boot/efi a "# DEVICE" comment and a UUID= line (ext4
#             errors=remount-ro 0 1, vfat umask=0077 0 1), then /swapfile
#   crypttab  the image's header line, then
#             "cryptroot   UUID=<LUKS UUID>   none   luks,discard,tries=3"
#
# initramfs-tools' cryptroot asks for the passphrase at each boot, behind
# Plymouth; /boot isn't encrypted, so GRUB asks nothing: bs1-adopt records
# family D and its keyscript unlocks from the drive.  No step needs the
# network but the one below.
#
# Then, for BackShot1 only: openssh-server, which neither the image nor the
# ISO's pool has.  Its debs are kept beside the ISO, in ISO's name with .debs
# for .iso (with a SHA256SUMS); if that directory's sums don't check, they are
# downloaded once with the live root's apt from its own sources
# (packages.linuxmint.com and the Ubuntu archive), into lists and caches of
# this run's own, before the disk is erased (this needs the network), and kept
# for the next run (deepin-bootstrap.sh's way).  They are dpkg -i'd into the
# target after the installer's steps; then root by key only, the fixed host
# key, ssh-keygen -A for the rest, ssh and avahi-daemon enabled.  bs1-adopt
# then finds sshd and needs no network.  The user tester's random password is
# in /root/tester-password (mode 600, printed nowhere).  The passphrase is
# read only by cryptsetup, from KEYS_DIR on its stdin: never printed, logged,
# copied or put on a command line, and checked to be in no file of the new
# system.  Prints BKO-MINT27-INSTALL-OK.
#
# Where this is not the installer: the disk is taken apart (LVM deactivated
# where the installer vgremove's it, LUKS mappings closed) and wiped first;
# the rescue's own swaps go off until the end (the installer's swapoff -a)
# and come back after; the kernel version is the image's (the installer's
# uname -r is the live kernel's, the same one); the target's /run is a tmpfs
# with the stick's /run/udev (the installer binds the live session's /run);
# grub-mkconfig runs with os-prober off (a build-time grub.d drop-in,
# removed after), so the stick and the backup drive aren't listed; a
# policy-rc.d keeps maintainer scripts from starting services while it
# builds; apt and dpkg run with DEBIAN_FRONTEND=noninteractive; the swapfile
# is smaller than the RAM (above); a failure the installer only warns about
# (dpkg -i of the boot loader, grub-install, no "Linux Mint" entry) stops
# this script; /var/log/installer gets a note for live-installer.log and no
# choices.log; the LUKS mapping is closed at the end.

set -euo pipefail
umask 022    # the installer's: the files written below get its modes
USAGE="usage: mint27-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_SHA256=fe25a1fd43be35ca11634d9c4f351900d5dabc31599d89924eada674b9b8ff25
ISO_NAME=linuxmint-27-xfce-64bit.iso
LI_VERSION=2026.12.14.1
LUKS_NAME=cryptroot
EFI_ID=ubuntu                 # 50_linuxmint.cfg's GRUB_DISTRIBUTOR, lower-cased
# What a person picks (or leaves) in the installer's pages.
LANGUAGE=en_US
TZONE=Europe/Paris
KB_MODEL=pc105
KB_LAYOUT=us
KB_VARIANT=
USERNAME=tester
# setup_user's groups (adduser USER GROUP each; the image lacks some).
USER_GROUPS="adm audio bluetooth cdrom dialout dip fax floppy fuse lpadmin netdev plugdev powerdev sambashare scanner sudo tape users vboxusers video"
LUKS_MODULES="aes-i586 aes_x86_64 dm-crypt dm-mod xts"
GRUB_DEBS="grub-efi-amd64-bin grub-efi-amd64-unsigned grub-efi-amd64-signed shim-signed"
SSH_PACKAGES="openssh-server"
W=/run/bko-mint27

die() { echo "mint27-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# --- The installer's rules, as functions (the unit tests run them) -----------------------

# check_passphrase FILE: its shape, never its bytes: 8 to 512 of them,
# printable ASCII (typed in the initramfs), no newline.
check_passphrase() {
    local n
    n=$(wc -c <"$1" | tr -d ' ')
    (( n >= 8 && n <= 512 )) || die "$1 is $n bytes: 8 to 512, please"
    [[ $(tail -c 1 "$1" | od -An -tx1 | tr -d ' ') != 0a ]] || die "$1 ends with a newline: it must be printf '%s' PASSPHRASE"
    [[ $(tr -dc '\r\n' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a newline or CR in it"
    [[ $(LC_ALL=C tr -d ' -~' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a character that isn't printable ASCII: it must be typeable at the boot prompt"
}

# is_laptop SYS: partitioning.is_laptop on the sysfs at SYS: yes for a
# power supply of type Battery whose scope isn't Device (a wireless mouse's),
# else for a portable DMI chassis type; no otherwise.
is_laptop() {
    local t s
    for t in "$1"/class/power_supply/*/type; do
        [[ -f $t ]] || continue
        [[ $(tr -d ' \t\r\n' <"$t" 2>/dev/null) == Battery ]] || continue
        s=${t%/type}/scope
        if [[ -f $s && $(tr -d ' \t\r\n' <"$s" 2>/dev/null) == Device ]]; then continue; fi
        echo yes; return 0
    done
    case $(tr -d ' \t\r\n' <"$1/class/dmi/id/chassis_type" 2>/dev/null) in
        8|9|10|11|14|30|31|32) echo yes ;;
        *) echo no ;;
    esac
}

# swapfile_mb RAM_KB DISK_BYTES LAPTOP: "SIZE RECOMMENDED", in MB (MiB).
# RECOMMENDED is the UI's (main.py's update_swapfile_options): the root file
# system estimated from the disk ((disk MB - 1500) x 0.93), then
# get_swapfile_recommended_mb: RAM x 1.1 for a laptop if that's at most a
# tenth of it, else min(sqrt(RAM GB) GB, a tenth), rounded down to 100,
# at least 256.  SIZE is RECOMMENDED unless that is at least the RAM (the
# installer would then set up hibernation): then the non-laptop
# recommendation as the UI's hint shows it ("%.1f GB") and a person types it
# into the spin button, whose value assign_swapfile_size rounds to MB.
swapfile_mb() {
    awk -v kb="$1" -v bytes="$2" -v laptop="$3" '
        function rec(ram, total, lap,    max, s) {
            max = 0.10 * total
            if (lap && ram * 1.1 <= max) s = ram * 1.1
            else { s = sqrt(ram / 1024) * 1024; if (s > max) s = max }
            s = int(s / 100) * 100
            return s < 256 ? 256 : s
        }
        BEGIN {
            ram = kb / 1024; root = (bytes / 1048576 - 1500) * 0.93; if (root < 0) root = 0
            r = rec(ram, root, laptop == "yes"); size = r
            if (size >= ram) size = int(sprintf("%.1f", rec(ram, root, 0) / 1024) * 1024 + 0.5)
            printf "%d %d\n", size, r
        }'
}

# resume_sized SIZE_MB RAM_KB: true if the installer would set up
# hibernation for a swapfile of SIZE_MB (size >= get_ram_mb()).
resume_sized() { awk -v s="$1" -v kb="$2" 'BEGIN { exit !(s >= kb / 1024) }'; }

# part_prefix DISK: get_device_naming_scheme_prefix ("p" after a digit).
part_prefix() { case $1 in *[0-9]) echo p ;; *) echo "" ;; esac; }

# fstab_text ROOT_UUID BOOT_DEV BOOT_UUID ESP_DEV ESP_UUID: write_fstab's
# automated layout with the swapfile.
fstab_text() {
    printf '#### Static Filesystem Table File\n'
    printf '# /dev/mapper/%s\nUUID=%s /  ext4 errors=remount-ro 0 1\n' "$LUKS_NAME" "$1"
    printf '# %s\nUUID=%s /boot  ext4 errors=remount-ro 0 1\n' "$2" "$3"
    printf '# %s\nUUID=%s /boot/efi  vfat umask=0077 0 1\n' "$4" "$5"
    printf '# /swapfile\n/swapfile none   swap sw 0 0\n'
}

# crypttab_line LUKS_UUID: write_crypttab's echo, appended to the image's file.
crypttab_line() { printf '%s   UUID=%s   none   luks,discard,tries=3\n' "$LUKS_NAME" "$1"; }

# hosts_text HOSTNAME: setup_hostname's /etc/hosts.
hosts_text() {
    printf '127.0.0.1\tlocalhost\n127.0.1.1\t%s\n' "$1"
    printf '# The following lines are desirable for IPv6 capable hosts\n'
    printf '::1     localhost ip6-localhost ip6-loopback\nfe00::0 ip6-localnet\nff00::0 ip6-mcastprefix\n'
    printf 'ff02::1 ip6-allnodes\nff02::2 ip6-allrouters\nff02::3 ip6-allhosts\n'
}

# keyboard_rewrite FILE MODEL LAYOUT VARIANT OPTIONS: setup_keyboard's
# rewrite of FILE (each line's trailing CR/LF stripped): XKBMODEL= and
# XKBLAYOUT= set, XKBVARIANT= only for a variant; with OPTIONS yes
# (default/keyboard, not console-setup) XKBOPTIONS= becomes
# grp:win_space_toggle, written without its newline (so the next line joins
# it), as the installer writes it.
keyboard_rewrite() {
    awk -v model="$2" -v layout="$3" -v variant="$4" -v opts="$5" '
        { sub(/[\r\n]+$/, "") }
        /^XKBMODEL=/ { printf "XKBMODEL=\"%s\"\n", model; next }
        /^XKBLAYOUT=/ { printf "XKBLAYOUT=\"%s\"\n", layout; next }
        /^XKBVARIANT=/ && variant != "" { printf "XKBVARIANT=\"%s\"\n", variant; next }
        /^XKBOPTIONS=/ && opts == "yes" { printf "XKBOPTIONS=grp:win_space_toggle"; next }
        { print }' "$1"
}

# add_initramfs_module FILE MODULE: add_initramfs_module: MODULE appended
# unless a line's first word is MODULE, after a newline if FILE doesn't end
# with one (FILE made if missing).
add_initramfs_module() {
    if [[ -f $1 ]] && awk -v m="$2" '$1 == m { f = 1 } END { exit !f }' "$1"; then return 0; fi
    if [[ -s $1 && $(tail -c 1 "$1" | od -An -tx1 | tr -d ' ') != 0a ]]; then printf '\n' >>"$1"; fi
    printf '%s\n' "$2" >>"$1"
}

# gpu_modules SYS: get_gpu_modules: the drivers' modules of SYS's DRM cards
# (not nouveau or nvidia*), sorted, once each.
gpu_modules() {
    local c m n
    for c in "$1"/class/drm/card*; do
        m=$c/device/driver/module
        [[ -e $m ]] || continue
        n=$(basename "$(realpath "$m")")
        [[ $n == nouveau || $n == nvidia* ]] || printf '%s\n' "$n"
    done | LC_ALL=C sort -u
}

# grub_61_text LUKS_UUID: 61_live-installer.cfg.
grub_61_text() {
    printf '#! /bin/sh\nset -e\n\nGRUB_CMDLINE_LINUX="cryptdevice=UUID=%s:%s root=/dev/mapper/%s"\n' "$1" "$LUKS_NAME" "$LUKS_NAME"
}

# deb_for POOL PACKAGE: the pool's PACKAGE_*.deb, the greatest path (the
# installer's max() of its glob), or nothing.
deb_for() { find "$1" -name "${2}_*.deb" -type f 2>/dev/null | LC_ALL=C sort | tail -n 1; }

# grub_has_entry FILE: do_check_grub: a menuentry line naming Linux Mint.
grub_has_entry() { grep -qE 'menuentry.*(class linuxmint|Linux Mint|LMDE)' "$1"; }

# --- Arguments --------------------------------------------------------------------------
[[ $# -eq 4 ]] || die "$USAGE"
SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
[[ $EUID -eq 0 ]] || die "run it as root"
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
[[ $(cat /sys/firmware/efi/fw_platform_size 2>/dev/null || echo 64) == 64 ]] || die "the firmware isn't 64-bit"
[[ -s $ISO ]] || die "no $ISO"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
KEY=$KEYS/disk-passphrase
check_passphrase "$KEY"
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot losetup cryptsetup find realpath cmp od awk swapon swapoff mountpoint; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true
[[ ! -e /dev/mapper/$LUKS_NAME ]] || die "/dev/mapper/$LUKS_NAME is open already (an earlier run's? cryptsetup close $LUKS_NAME)"
DEBS=${ISO%.iso}.debs

step "checking $(basename "$ISO")"
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256 ($ISO_NAME)"

# The disk, by serial and nothing else: not USB, nor the one holding the ISO
# or the keys (the backup drive), nor the stick's.
holder() { lsblk -snlpo NAME,TYPE "$1" 2>/dev/null | awk '$2 == "disk" { print $1 }'; }
disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$SERIAL" '$2 == "disk" && $3 == s { print $1 }')
[[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] || die "not exactly one disk has serial $SERIAL (found: $(paste -sd ' ' - <<<"${disks:-none}"))"
DISK=$disks
[[ $(lsblk -dno TRAN "$DISK" | tr -d ' ') != usb ]] || die "$DISK (serial $SERIAL) is a USB disk"
for p in "$ISO" "$KEYS"; do
    [[ $(holder "$(findmnt -nro SOURCE --target "$p")") != "$DISK" ]] || die "$p is on $DISK"
done
if src=$(findmnt -nro SOURCE /cdrom 2>/dev/null) && [[ -n $src ]]; then
    [[ $(holder "$src") != "$DISK" ]] || die "the stick is on $DISK"
fi
if lsblk -nro MOUNTPOINTS "$DISK" | grep -q .; then die "something on $DISK is mounted"; fi
PFX=$(part_prefix "$DISK")
ESP=$DISK${PFX}1 BOOTP=$DISK${PFX}2 ROOTP=$DISK${PFX}3

# --- The live system: the ISO's squashfs under a tmpfs, chrooted into -----------------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.  The target is mounted at the live root's /target, the
# squashfs at its /source and the ISO at its /cdrom, where the installer has
# them.
HOST_SWAPS=() PROC_SWAPS=/proc/swaps OPENED=no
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
# swap_unit DEV: the active systemd swap unit that has DEV on (the rescue's
# zram0 is systemd-zram-generator's dev-zram0.swap), or nothing.
swap_unit() {
    local u
    command -v systemctl >/dev/null && command -v systemd-escape >/dev/null || return 1
    u=$(systemd-escape -p --suffix=swap "$1" 2>/dev/null) || return 1
    [[ $(systemctl show --property=ActiveState --value "$u" 2>/dev/null) == active ]] || return 1
    printf '%s\n' "$u"
}
# host_swaps_off SWAPS: every swap in SWAPS (/proc/swaps) off until the end,
# each recorded in HOST_SWAPS as "DEV PRIORITY UNIT" (UNIT - for none).  A
# swap a systemd unit holds goes off through systemctl (zram-generator's
# setup service is BindsTo= its swap unit: a bare swapoff resets the device).
host_swaps_off() {
    local s prio u
    while read -r s _ _ _ prio; do
        [[ $s == /* ]] || continue
        if u=$(swap_unit "$s"); then
            systemctl stop "$u" || die "couldn't stop the rescue's swap $s ($u)"
        else
            u=-
            swapoff "$s" || die "couldn't turn the rescue's swap $s off"
        fi
        HOST_SWAPS+=("$s $prio $u")
        echo "the rescue's swap $s is off until the end (priority $prio$([[ $u == - ]] || echo ", $u"))"
    done < <(tail -n +2 "$1")
}
# swap_unit_start UNIT: systemctl start UNIT.  If that fails (once, on a
# rehearsal: "A dependency job for dev-zram0.swap failed"), a few lines on
# why to stderr (systemctl status of UNIT and the services it Requires= or
# BindsTo=, such as systemd-zram-setup@zram0.service, and the journal's last
# lines on zram or UNIT), then up to 3 more tries, each after udevadm settle
# and reset-failed of UNIT and those services.
swap_unit_start() {
    local u=$1 deps try
    systemctl start "$u" && return 0
    deps=$(systemctl show --property=Requires --property=BindsTo --value "$u" 2>/dev/null |
        tr ' ' '\n' | grep -E '^[^[:space:]]+\.service$' | sort -u | tr '\n' ' ') || deps=
    {
        echo "couldn't start $u; what systemd says:"
        # shellcheck disable=SC2086
        systemctl status --no-pager --full --lines=4 "$u" $deps 2>&1 | head -n 30
        echo "the journal's last lines on zram or $u:"
        journalctl -b --no-pager -n 300 2>/dev/null | grep -iF -e zram -e "$u" | tail -n 8
    } | sed 's/^/    /' >&2 || true
    for try in 2 3 4; do
        if command -v udevadm >/dev/null; then udevadm settle --timeout=10 || true; fi
        # shellcheck disable=SC2086
        systemctl reset-failed "$u" $deps 2>/dev/null || true
        sleep 2
        if systemctl start "$u"; then echo "started $u on try $try" >&2; return 0; fi
    done
    return 1
}
# host_swaps_back: the rescue's own swaps on again, as they were.  Only
# warns: the install itself is done.
host_swaps_back() {
    local r s prio u now
    for r in ${HOST_SWAPS[@]+"${HOST_SWAPS[@]}"}; do
        read -r s prio u <<<"$r"
        if [[ $u != - ]]; then swap_unit_start "$u" || echo "couldn't start $u ($s) again" >&2
        elif (( prio >= 0 )); then swapon -p "$prio" "$s" || echo "couldn't turn $s on again" >&2
        else swapon "$s" || echo "couldn't turn $s on again" >&2
        fi
        now=$(awk -v d="$s" '$1 == d { print $5 }' "$PROC_SWAPS")
        if [[ -z $now ]]; then echo "the rescue's swap $s isn't on again" >&2
        elif (( prio >= 0 && now != prio )); then echo "the rescue's swap $s is on again with priority $now, not $prio" >&2
        fi
    done
    HOST_SWAPS=()
}
cleanup() {
    set +e
    teardown
    if [[ $OPENED == yes && -e /dev/mapper/$LUKS_NAME ]]; then cryptsetup close "$LUKS_NAME"; fi
    host_swaps_back
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "mint27-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-mint27 "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
SQFS=$W/iso/casper/filesystem.squashfs
for f in casper/filesystem.squashfs casper/vmlinuz casper/filesystem.manifest-remove .disk/info; do
    [[ -f $W/iso/$f ]] || die "$ISO has no $f"
done
CASPER_INITRD=""
for f in initrd.img initrd.lz; do [[ -f $W/iso/casper/$f ]] && { CASPER_INITRD=$W/iso/casper/$f; break; }; done
[[ -n $CASPER_INITRD ]] || die "$ISO has no casper/initrd.img or initrd.lz"
mount -t squashfs -o loop,ro "$SQFS" "$W/lower"
SQ=$W/lower L=$W/live
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
grep -qx 'PRETTY_NAME="Linux Mint 27"' "$L/usr/lib/os-release" && grep -qx 'VERSION_ID="27"' "$L/usr/lib/os-release" ||
    die "the ISO's live root isn't Linux Mint 27"
echo "image: $(. "$L/usr/lib/os-release" && echo "$PRETTY_NAME ($VERSION, Ubuntu $UBUNTU_CODENAME)"), $(cat "$W/iso/.disk/info")"
LI=$L/usr/lib/live-installer
[[ -f $LI/installer.py && -f $LI/partitioning.py && -f $LI/main.py ]] || die "the live root has no /usr/lib/live-installer"
# The installer this replays, by the lines whose commands and texts are
# copied here: any other version stops before the disk is touched.
for want in 'LUKS_NAME = "cryptroot"' \
    'cryptsetup luksFormat -c aes-xts-plain64 -h sha256 -s 512 --key-file - %s' \
    'cryptsetup luksOpen --key-file - %s %s' \
    "luks,discard,tries=3" \
    '%s /  ext4 errors=remount-ro 0 1\n' '%s /boot  ext4 errors=remount-ro 0 1\n' '%s /boot/efi  vfat umask=0077 0 1\n' \
    '/swapfile none   swap sw 0 0\n' \
    'GRUB_CMDLINE_LINUX="cryptdevice=%s:%s root=%s"' \
    "w /sys/power/disk - - - - shutdown" \
    '"grub-efi-amd64-bin", "grub-efi-amd64-unsigned", "grub-efi-amd64-signed", "shim-signed"' \
    'grub-install --force --target=x86_64-efi %s' \
    'elif size >= partitioning.get_ram_mb():' \
    'XKBOPTIONS=grp:win_space_toggle' \
    'rsync --verbose --archive --no-D --acls'; do
    grep -qF -- "$want" "$LI/installer.py" || die "live-installer's installer.py has no \"$want\": not the installer ($LI_VERSION) this replays"
done
for want in "(True, EFI_MOUNT_POINT, 'vfat', 'mkfs.vfat {} -F 32 ', 513)," "(create_boot, '/boot', 'ext4', 'mkfs.ext4 -F {}', 2048)," \
    "(True, '/', 'ext4', 'mkfs.ext4 -F {}', 0)," 'part_name = "EFI System Partition"' \
    "run_parted = lambda cmd: os.system('parted --script --align optimal {} {} ; sync'.format(device.path, cmd))" \
    'return_code = os.system("parted -s %s mklabel gpt" % device.path)'; do
    grep -qF -- "$want" "$LI/partitioning.py" || die "live-installer's partitioning.py has no \"$want\": not the installer ($LI_VERSION) this replays"
done
grep -qF 'return True, max(0, (disk_mb - 1500) * 0.93)' "$LI/main.py" || die "live-installer's main.py estimates the root file system otherwise"
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
mkdir -p "$L/cdrom"; mount --bind "$W/iso" "$L/cdrom"
# The live root's /etc/resolv.conf is its link into /run: the stick's
# resolver there (for the debs, below).
mkdir -p "$L/run/systemd/resolve"
cp -L /etc/resolv.conf "$L/run/systemd/resolve/stub-resolv.conf" 2>/dev/null || true
live() { chroot "$L" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
# lsh CMD: CMD as the installer's os.system runs it in the live session.
lsh() { live /bin/sh -c "$1"; }
for t in parted mkfs.vfat mkfs.ext4 cryptsetup fallocate mkswap rsync blkid findmnt python3 dpkg-query apt-get mint-drivers; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done
li_ver=$(live dpkg-query -W -f '${Version}' live-installer 2>/dev/null || true)
[[ $li_ver == "$LI_VERSION" ]] || die "the live root's live-installer is \"$li_ver\", not $LI_VERSION"
[[ -e $L/usr/share/zoneinfo/$TZONE ]] || die "the live root has no zoneinfo for $TZONE"
[[ -f $L/usr/share/ubuntu-system-adjustments/systemd/adjust-grub-title ]] || die "the live root has no adjust-grub-title"
kimgs=("$SQ"/boot/vmlinuz-*)
[[ ${#kimgs[@]} -eq 1 && -f ${kimgs[0]} && ! -L ${kimgs[0]} ]] || die "the image's /boot has ${#kimgs[@]} vmlinuz-*; Mint 27's has one"
kver=${kimgs[0]##*/vmlinuz-}
[[ -d $SQ/usr/lib/modules/$kver ]] || die "the image has no /usr/lib/modules/$kver"
echo "kernel: $kver (casper/vmlinuz $(cmp -s "$W/iso/casper/vmlinuz" "${kimgs[0]}" && echo "is" || echo "isn't") the image's /boot/vmlinuz-$kver)"
for p in $GRUB_DEBS; do
    [[ -n $(deb_for "$W/iso/pool/main" "$p") ]] || die "the ISO's pool has no ${p}_*.deb (the installer stops: \"Missing packages on the ISO\")"
done

# --- Before the erase: the drivers, the packages to purge, the swapfile, the debs --------
step "the installer's choices, read before anything is erased"
drivers=$(live mint-drivers 2>/dev/null || true)
! grep -q broadcom-sta-dkms <<<"$drivers" || die "mint-drivers wants broadcom-sta-dkms here: the installer's Broadcom step isn't replayed"
nvidia=no
[[ ! -e $L/usr/share/live-installer/nvidia-driver.tar.gz ]] || nvidia=yes
# start_installation's list: the manifest's remove list less the en_US
# language packs and what they need (keep_language_packages and
# get_language_packages, run from installer.py's own text, in the live root,
# as in the live session: its dpkg-query and its mintlocale table).
remove=$(live python3 -I - "$LANGUAGE" /cdrom/casper/filesystem.manifest-remove <<'PY' | sed -n 's/^BKO-REMOVE: //p'
import ast, re, subprocess, sys, types
tree = ast.parse(open("/usr/lib/live-installer/installer.py").read())
cls = [n for n in tree.body if isinstance(n, ast.ClassDef) and n.name == "InstallerEngine"][0]
fns = [n for n in cls.body if isinstance(n, ast.FunctionDef) and n.name in ("get_language_packages", "keep_language_packages")]
assert len(fns) == 2, "installer.py lacks get_language_packages or keep_language_packages"
ns = {"re": re, "subprocess": subprocess}
exec(compile(ast.Module(body=fns, type_ignores=[]), "installer.py", "exec"), ns)
class O:
    pass
me = O()
me.setup = O()
me.setup.language = sys.argv[1]
me.get_language_packages = types.MethodType(ns["get_language_packages"], me)
print("BKO-REMOVE: " + " ".join(ns["keep_language_packages"](me, open(sys.argv[2]).read().split())))
PY
) || die "the installer's keep_language_packages couldn't be run"
[[ -n $remove ]] || die "the live packages' list came out empty"
nman=$(wc -w <"$W/iso/casper/filesystem.manifest-remove")
echo "live packages to purge: $(wc -w <<<"$remove") of the manifest's $nman (the rest: $LANGUAGE's language packs and what they need)"
for p in casper live-installer mint-live-session; do
    grep -qw -- "$p" <<<"$remove" || die "the purge list has no $p"
done
# The swapfile (header): the UI's recommendation from this machine's RAM,
# laptop test and disk; this script's, checked against the installer's own
# functions (partitioning.py's is_laptop and get_swapfile_recommended_mb,
# run in the live root on this machine's sysfs).
ram_kb=$(awk '$1 == "MemTotal:" { print $2 }' /proc/meminfo)
disk_bytes=$(blockdev --getsize64 "$DISK")
laptop=$(is_laptop /sys)
read -r SWAP_MB rec_mb < <(swapfile_mb "$ram_kb" "$disk_bytes" "$laptop")
theirs=$(live python3 -I - "$ram_kb" "$disk_bytes" <<'PY'
import ast, glob, math, os, sys
tree = ast.parse(open("/usr/lib/live-installer/partitioning.py").read())
keep = [n for n in tree.body if (isinstance(n, ast.FunctionDef) and n.name in ("is_laptop", "get_swapfile_recommended_mb"))
        or (isinstance(n, ast.Assign) and any(getattr(t, "id", "") == "SWAPFILE_MAX_SHARE" for t in n.targets))]
assert len(keep) == 3, "partitioning.py lacks is_laptop, get_swapfile_recommended_mb or SWAPFILE_MAX_SHARE"
ns = {"glob": glob, "math": math, "os": os}
exec(compile(ast.Module(body=keep, type_ignores=[]), "partitioning.py", "exec"), ns)
ram_mb = int(sys.argv[1]) / 1024
root_mb = max(0, (int(sys.argv[2]) / (1024 * 1024) - 1500) * 0.93)
lap = ns["is_laptop"]()
print("yes" if lap else "no", ns["get_swapfile_recommended_mb"](ram_mb, root_mb, lap))
PY
) || die "the installer's is_laptop and get_swapfile_recommended_mb couldn't be run"
[[ $theirs == "$laptop $rec_mb" ]] || die "the installer's own functions say \"$theirs\" (laptop, MB), this script \"$laptop $rec_mb\""
! resume_sized "$SWAP_MB" "$ram_kb" || die "a $SWAP_MB MB swapfile isn't smaller than the RAM ($((ram_kb / 1024)) MB)"
if [[ $SWAP_MB == "$rec_mb" ]]; then
    echo "swapfile: $SWAP_MB MB, the UI's recommendation (laptop: $laptop; RAM $((ram_kb / 1024)) MB): no hibernation"
else
    echo "swapfile: $SWAP_MB MB, typed in place of the UI's $rec_mb MB (laptop: $laptop; RAM $((ram_kb / 1024)) MB), so that it's smaller than the RAM: no hibernation"
fi

step "$SSH_PACKAGES's debs (the ISO has none)"
if [[ -s $DEBS/SHA256SUMS ]] && (cd "$DEBS" && sha256sum -c --quiet SHA256SUMS) && compgen -G "$DEBS/openssh-server_*.deb" >/dev/null; then
    echo "from $DEBS"
else
    echo "downloading with the live root's apt, from its sources (this needs the network)"
    mkdir -p "$L/run/bko-apt/lists/partial" "$L/run/bko-apt/archives/partial"
    apt_o=(-o Dir::State::Lists=/run/bko-apt/lists -o Dir::Cache::Archives=/run/bko-apt/archives
           -o Dir::Cache::pkgcache= -o Dir::Cache::srcpkgcache=)
    live apt-get "${apt_o[@]}" -q update >/dev/null || die "the live root's apt-get update failed (no network?)"
    # shellcheck disable=SC2086
    live apt-get "${apt_o[@]}" -q -y --no-install-recommends install --download-only $SSH_PACKAGES >/dev/null ||
        die "apt couldn't download $SSH_PACKAGES"
    compgen -G "$L/run/bko-apt/archives/openssh-server_*.deb" >/dev/null || die "apt downloaded no openssh-server deb"
    rm -rf "$DEBS.part"
    mkdir -p "$DEBS.part"
    cp "$L"/run/bko-apt/archives/*.deb "$DEBS.part/"
    (cd "$DEBS.part" && sha256sum -- *.deb >SHA256SUMS)
    rm -rf "$DEBS"
    mv "$DEBS.part" "$DEBS"
    sync
fi
sed 's/^/  /' "$DEBS/SHA256SUMS"

# --- partitioning.full_disk_format and create_partitions --------------------------------
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
# The installer's swapoff -a: the rescue's own swaps off until the end.  With
# one on, cryptsetup-initramfs's hook would take it for the resume device.
host_swaps_off "$PROC_SWAPS"
for n in $(lsblk -lnpo NAME "$DISK"); do swapoff "$n" 2>/dev/null || true; done
for _ in 1 2; do
    if command -v pvs >/dev/null; then
        # shellcheck disable=SC2046
        for vg in $(pvs --noheadings -o vg_name $(lsblk -lnpo NAME "$DISK") 2>/dev/null | sort -u); do vgchange -an "$vg" || true; done
    fi
    for m in $(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 == "crypt" { print $1 }' | sort -u); do cryptsetup close "$m" || true; done
done
stacked=$(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 != "disk" && $2 != "part" { print $1 }')
[[ -z $stacked ]] || die "$DISK still has $(paste -sd ' ' - <<<"$stacked") on it: take it apart by hand"
lsblk -lnpo NAME "$DISK" | sort -r | xargs wipefs -aq
# Zero the first 4 MiB and the last 1 MiB (old GPT backup header, signatures).
sectors=$(blockdev --getsz "$DISK")
dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none
blockdev --rereadpt "$DISK" 2>/dev/null || true
udevadm settle

step "partitioning, as full_disk_format does (the live system's parted and mkfs)"
lsh "parted -s $DISK mklabel gpt" || die "parted mklabel gpt failed"
# mkpart NUMBER NAME START END MKFS: one partition, then its file system,
# with the installer's command lines; waits for the node as it does.
mkpart() {
    local dev=$DISK$PFX$1 i
    lsh "parted --script --align optimal $DISK mkpart \"'$2'\" $3 $4 ; sync"
    for i in 0 1 2 3 4 5; do
        udevadm settle 2>/dev/null || true
        [[ -b $dev ]] && break
        (( i < 5 )) || die "the partition $dev could not be created"
        sync; sleep 1
    done
    lsh "${5//%s/$dev}" >/dev/null || die "\"${5//%s/$dev}\" failed"
}
mkpart 1 "EFI System Partition" 1MiB 514MiB 'mkfs.vfat %s -F 32 '
mkpart 2 "" 514MiB 2562MiB 'mkfs.ext4 -F %s'
mkpart 3 "" 2562MiB 100% 'mkfs.ext4 -F %s'
lsh "parted --script --align optimal $DISK set 1 boot on ; sync"
udevadm settle

step "LUKS2 on $ROOTP, opened as $LUKS_NAME (create_partitions)"
# The passphrase on cryptsetup's stdin (--key-file -), as subprocess.run's
# input gives it; no --batch-mode (stdin isn't a terminal: no question).
live cryptsetup luksFormat -c aes-xts-plain64 -h sha256 -s 512 --key-file - "$ROOTP" <"$KEY" || die "luksFormat failed"
live cryptsetup luksOpen --key-file - "$ROOTP" "$LUKS_NAME" <"$KEY" || die "luksOpen failed"
OPENED=yes
udevadm settle
lsh "mkfs.ext4 -F /dev/mapper/$LUKS_NAME" >/dev/null || die "mkfs.ext4 on /dev/mapper/$LUKS_NAME failed"
LUKS_UUID=$(live cryptsetup luksUUID "$ROOTP")
[[ $LUKS_UUID =~ ^[0-9a-f-]{36}$ ]] || die "$ROOTP's LUKS UUID is \"$LUKS_UUID\""
live cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID):|^\s+(cipher|PBKDF|Hash|Key):' | sort -u | sed 's/^/  /'

step "mounting the target at /target"
TL=/target T=$L/target
mkdir -p "$T" "$L/source"
mount -t ext4 "/dev/mapper/$LUKS_NAME" "$T"
mkdir -p "$T/boot"; mount -t ext4 "$BOOTP" "$T/boot"
mkdir -p "$T/boot/efi"; mount -t vfat "$ESP" "$T/boot/efi"

# --- create_swapfile --------------------------------------------------------------------
step "create_swapfile: $SWAP_MB MB"
lsh "fallocate -l ${SWAP_MB}M $TL/swapfile" && lsh "chmod 600 $TL/swapfile" && lsh "mkswap $TL/swapfile" >/dev/null ||
    die "the swapfile could not be made (the installer would go on without one)"

# --- the copy ---------------------------------------------------------------------------
step "rsync of casper/filesystem.squashfs to /target"
mount --bind "$SQ" "$L/source"
excl=""
for d in 'home/*' 'dev/*' 'proc/*' 'sys/*' 'tmp/*' 'run/*' 'mnt/*' 'media/*' lost+found source target; do excl+="--exclude=/source/$d "; done
t0=$(date +%s)
set +e
lsh "rsync --verbose --archive --no-D --acls --hard-links --xattrs $excl/source/* $TL/" >"$W/rsync.log" 2>&1
rc=$?
set -e
# 23 and 24: partial transfers, which the installer lets pass.
[[ $rc -eq 0 || $rc -eq 23 || $rc -eq 24 ]] || { tail -n 20 "$W/rsync.log" >&2; die "rsync failed with $rc"; }
echo "copy took $(( $(date +%s) - t0 )) s (rsync $rc, $(wc -l <"$W/rsync.log") lines), $(du -sh -x "$T" | cut -f1) in /"
# Files written or read below from outside the target: none may be a link
# out of it (an absolute link would land on the stick's own file).
for f in etc/fstab etc/crypttab etc/hostname etc/hosts etc/locale.gen etc/default/locale etc/timezone etc/default/keyboard \
    etc/default/console-setup etc/initramfs-tools/modules etc/default/grub.d/61_live-installer.cfg \
    etc/default/grub.d/zz-bko-build-no-os-prober.cfg usr/sbin/policy-rc.d root/tester-password etc/shadow \
    etc/lightdm/lightdm.conf etc/ssh/sshd_config.d/10-backshot1.conf var/log/installer; do
    [[ ! -L $T/$f || $(readlink "$T/$f") != /* ]] || die "the image's /$f is a link to $(readlink "$T/$f")"
done
[[ ! -e $T/etc/resolv.conf || -L $T/etc/resolv.conf ]] || die "the image's /etc/resolv.conf isn't a link"
in_root() { chroot "$T" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root LANG=C.UTF-8 DEBIAN_FRONTEND=noninteractive "$@"; }
# in_sh CMD: do_run_in_chroot (its double quotes already made single).
in_sh() { in_root /bin/sh -c "$1"; }

# --- chroot -----------------------------------------------------------------------------
step "the chroot's mounts, efivarfs, the kernel"
mount --bind /dev "$T/dev"
mount --bind /dev/shm "$T/dev/shm"
mount --bind /dev/pts "$T/dev/pts"
mount --bind /sys "$T/sys"
mount --bind /proc "$T/proc"
mount -t tmpfs -o mode=0755 run "$T/run"
if [[ -d /run/udev ]]; then mkdir -p "$T/run/udev"; mount --bind /run/udev "$T/run/udev"; fi
mv "$T/etc/resolv.conf" "$T/etc/resolv.conf.bk"
cp -fL /etc/resolv.conf "$T/etc/resolv.conf" 2>/dev/null || : >"$T/etc/resolv.conf"
mkdir -p "$T/sys/firmware/efi/efivars"
mount --bind /sys/firmware/efi/efivars "$T/sys/firmware/efi/efivars"
cp "$W/iso/casper/vmlinuz" "$T/boot/vmlinuz-$kver"
cp "$CASPER_INITRD" "$T/boot/initrd.img-$kver"
# No os-prober while building (grub-mkconfig would list the stick and the
# backup drive); a grub.d drop-in after 50_linuxmint.cfg, gone again below.
# No services started by maintainer scripts while building.
no_prober=$T/etc/default/grub.d/zz-bko-build-no-os-prober.cfg
[[ -f $T/etc/default/grub.d/50_linuxmint.cfg ]] || die "the image has no /etc/default/grub.d/50_linuxmint.cfg"
grep -qx 'GRUB_DISTRIBUTOR="Ubuntu"' "$T/etc/default/grub.d/50_linuxmint.cfg" || die "50_linuxmint.cfg's GRUB_DISTRIBUTOR isn't \"Ubuntu\""
echo 'GRUB_DISABLE_OS_PROBER=true' >"$no_prober"
printf '#!/bin/sh\nexit 101\n' >"$T/usr/sbin/policy-rc.d"
chmod 755 "$T/usr/sbin/policy-rc.d"

step "removing the live packages"
# shellcheck disable=SC2086
in_sh "apt-get remove --purge --yes --force-yes $remove" >"$W/purge.log" 2>&1 || echo "apt-get remove exited $? (the installer goes on)"
echo "  dpkg steps: $(grep -cE '^(Removing|Purging) ' "$W/purge.log" || true)"
for d in /etc/live /lib/live '/etc/casper*' /lib/casper /usr/lib/casper /usr/share/casper; do in_sh "rm -rf $d"; done
left=$(in_root dpkg-query -W -f '${db:Status-Status} ${Package}\n' casper live-installer mint-live-session 2>/dev/null | awk '$1 == "installed" { print $2 }' || true)
[[ -z $left ]] || { tail -n 20 "$W/purge.log" >&2; die "the live packages are still installed: $left"; }

step "the user $USERNAME, root locked, LightDM"
in_root adduser --disabled-password --gecos "$USERNAME" "$USERNAME" >/dev/null 2>&1 || die "adduser $USERNAME failed"
for g in $USER_GROUPS; do in_sh "adduser $USERNAME $g" >/dev/null 2>&1 || true; done
umask 077
pw=$(head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20)
printf '%s\n' "$pw" >"$T/root/tester-password"
umask 022
chmod 600 "$T/root/tester-password"
printf '%s:%s\n' "$USERNAME" "$pw" | in_sh "chpasswd" || die "chpasswd failed"
unset pw
hash=$(awk -F: -v u="$USERNAME" '$1 == u { print $2 }' "$T/etc/shadow")
[[ $hash == '$y$'* ]] || die "$USERNAME's password in /etc/shadow isn't a yescrypt hash"
unset hash
in_sh "passwd -dl root" >/dev/null 2>&1 || echo "passwd -dl root exited $? (the installer goes on)"
in_sh "sed -i -r 's/^#?(greeter-hide-users)\s*=.*/\1=false/' /etc/lightdm/lightdm.conf" || die "LightDM's greeter-hide-users couldn't be set"

step "fstab and crypttab"
uuid() { blkid -s UUID -o value "$1"; }
ROOT_FS_UUID=$(uuid "/dev/mapper/$LUKS_NAME") BOOT_UUID=$(uuid "$BOOTP") ESP_UUID=$(uuid "$ESP")
[[ -n $ROOT_FS_UUID && -n $BOOT_UUID && -n $ESP_UUID ]] || die "no UUID for /dev/mapper/$LUKS_NAME, $BOOTP or $ESP"
fstab_text "$ROOT_FS_UUID" "$BOOTP" "$BOOT_UUID" "$ESP" "$ESP_UUID" >"$T/etc/fstab"
crypttab_line "$LUKS_UUID" >>"$T/etc/crypttab"
sed 's/^/    /' "$T/etc/fstab" "$T/etc/crypttab"

# --- finish_installation ----------------------------------------------------------------
step "the host name ($HOST), the locale ($LANGUAGE), the time zone ($TZONE), the keyboard"
printf '%s\n' "$HOST" >"$T/etc/hostname"
hosts_text "$HOST" >"$T/etc/hosts"
echo "$LANGUAGE.UTF-8 UTF-8" >>"$T/etc/locale.gen"
in_sh locale-gen >/dev/null || die "locale-gen failed"
echo "" >"$T/etc/default/locale"
in_sh "update-locale LANG='$LANGUAGE.UTF-8'" && in_sh "update-locale LANG=$LANGUAGE.UTF-8" || die "update-locale failed"
echo "$TZONE" >"$T/etc/timezone"
rm -f "$T/etc/localtime"
ln -s "/usr/share/zoneinfo/$TZONE" "$T/etc/localtime"
# setup_localization and install_language_support: nothing for en_US.  The
# drivers: no Broadcom (checked above); NVIDIA's tarball only removed.
[[ $nvidia == no ]] || rm -f "$T/usr/share/live-installer/nvidia-driver.tar.gz"
for f in console-setup keyboard; do
    [[ -f $T/etc/default/$f ]] || die "the image has no /etc/default/$f"
    keyboard_rewrite "$T/etc/default/$f" "$KB_MODEL" "$KB_LAYOUT" "$KB_VARIANT" "$([[ $f == keyboard ]] && echo yes || echo no)" \
        >"$T/etc/default/$f.new"
    in_sh "rm /etc/default/$f" && in_sh "mv /etc/default/$f.new /etc/default/$f" || die "/etc/default/$f couldn't be replaced"
done
in_sh "setupcon --save-only" || echo "setupcon --save-only exited $? (the installer goes on)"
# copy_network_config and copy_bluetooth_config, from the live root (none:
# a fresh live session has made no connection or pairing).
for s in "$L"/etc/NetworkManager/system-connections/* "$L"/etc/netplan/90-NM-*; do
    [[ -f $s ]] || continue
    d=$T${s#"$L"}
    if [[ -d ${d%/*} && ! -e $d ]]; then cp -p "$s" "$d"; fi
done
if [[ -d $L/var/lib/bluetooth ]] && [[ -n $(ls -A "$L/var/lib/bluetooth") ]]; then cp -a "$L/var/lib/bluetooth/." "$T/var/lib/bluetooth/"; fi
[[ ! -e $T/usr/lib/linuxmint/mintSystem/mint-adjust.py ]] || in_sh /usr/lib/linuxmint/mintSystem/mint-adjust.py

step "unlocking: the initramfs modules, 61_live-installer.cfg, encrypted-swap.conf"
for m in $LUKS_MODULES $(gpu_modules /sys); do add_initramfs_module "$T/etc/initramfs-tools/modules" "$m"; done
grep -vE '^\s*(#|$)' "$T/etc/initramfs-tools/modules" | paste -sd ' ' - | sed 's/^/  modules: /'
grub_61_text "$LUKS_UUID" >"$T/etc/default/grub.d/61_live-installer.cfg"
in_sh "echo 'w /sys/power/disk - - - - shutdown' > /etc/tmpfiles.d/encrypted-swap.conf" || die "encrypted-swap.conf couldn't be written"
[[ ! -e $T/etc/default/grub.d/62_live-installer-resume.cfg ]] || die "the image has a 62_live-installer-resume.cfg"

step "the boot loader: the pool's signed GRUB and shim, grub-install, grub.cfg"
mkdir -p "$T/debs"
for p in $GRUB_DEBS; do cp "$(deb_for "$W/iso/pool/main" "$p")" "$T/debs/"; done
ls "$T/debs" | sed 's/^/  /'
in_sh "dpkg -i /debs/*" >"$W/grub-debs.log" 2>&1 || { tail -n 20 "$W/grub-debs.log" >&2; die "dpkg -i of the boot loader's debs failed"; }
rm -rf "$T/debs"
rm -rf "$T"/var/lib/shim-signed/mok/*
in_sh "grub-install --force --target=x86_64-efi $DISK" >"$W/grub-install.log" 2>&1 || { sed 's/^/    /' "$W/grub-install.log" >&2; die "grub-install failed"; }
sed 's/^/    /' "$W/grub-install.log"
in_sh "apt-get remove --purge --yes --force-yes memtest86+" >/dev/null 2>&1 || true
in_sh update-grub >/dev/null 2>&1 || echo "update-grub exited $? (the installer goes on)"
# do_configure_grub (grub-mkconfig twice, the second's output kept as the
# log), then do_check_grub (adjust-grub-title, a "Linux Mint" entry) up to
# five more times.
configure_grub() { in_sh "grub-mkconfig -o /boot/grub/grub.cfg" >/dev/null 2>&1; in_sh "grub-mkconfig -o /boot/grub/grub.cfg" >"$W/grub-output.log" 2>&1; }
check_grub() { [[ -f $T/boot/grub/grub.cfg ]] && { in_sh /usr/share/ubuntu-system-adjustments/systemd/adjust-grub-title; grub_has_entry "$T/boot/grub/grub.cfg"; }; }
configure_grub || true
tries=0
until check_grub; do
    configure_grub || true
    tries=$((tries + 1))
    (( tries < 5 )) || die "/boot/grub/grub.cfg has no Linux Mint entry after $tries more grub-mkconfig runs"
done
! grep -q '^[[:space:]]*menuentry .*(on /dev/' "$T/boot/grub/grub.cfg" || die "/boot/grub/grub.cfg lists another disk's system (os-prober ran)"
efi=$T/boot/efi/EFI/$EFI_ID
for f in shimx64.efi grubx64.efi grub.cfg; do [[ -s $efi/$f ]] || die "grub-install put no EFI/$EFI_ID/$f on the ESP"; done
partuuid=$(blkid -s PARTUUID -o value "$ESP")
nvram=$(in_root efibootmgr -v 2>&1 || true)
grep -iF "\\EFI\\$EFI_ID\\shimx64.efi" <<<"$nvram" | grep -qi "$partuuid" ||
    die "grub-install made no NVRAM entry for \\EFI\\$EFI_ID\\shimx64.efi on $ESP ($partuuid)"

step "the initramfs (update-initramfs -t -u -k all; the live hook gone; -u -k all)"
in_sh "/usr/sbin/update-initramfs -t -u -k all" || die "update-initramfs -t -u -k all failed"
in_sh "rm -f /usr/share/initramfs-tools/hooks/live"
real_ui=$(chroot "$T" /bin/sh -c 'dpkg-divert --truename /usr/sbin/update-initramfs' 2>/dev/null || true)
in_sh "${real_ui:-/usr/sbin/update-initramfs} -u -k all" || die "update-initramfs -u -k all failed"
in_sh /usr/share/ubuntu-system-adjustments/systemd/adjust-grub-title || echo "adjust-grub-title exited $? (the installer goes on)"
# installer.py runs this through os.system() and ignores what it returns; on
# Mint 27 it fails (initramfs-tools 0.151ubuntu1 has no /var/lib/initramfs-tools).
in_sh "/usr/bin/sha1sum /boot/initrd.img-$kver > /var/lib/initramfs-tools/$kver" || echo "the initrd's sha1sum exited $? (the installer goes on)"
[[ -s $T/boot/initrd.img-$kver ]] || die "no /boot/initrd.img-$kver"
initrd_tab=$(in_root sh -c 'd=$(mktemp -d /tmp/bko-initrd.XXXXXX) && unmkinitramfs "$1" "$d" &&
    find "$d" -path "*/cryptroot/crypttab" -exec cat {} +; rc=$?; rm -rf "$d"; exit $rc' sh "/boot/initrd.img-$kver")
sed 's/^/    initramfs: /' <<<"$initrd_tab"
grep -qE "^${LUKS_NAME}[[:space:]]+[^[:space:]]+[[:space:]]+none([[:space:]]|\$)" <<<"$initrd_tab" || die "the initramfs's cryptroot/crypttab has no line for $LUKS_NAME: it couldn't unlock the root"

step "clean_apt, the logs"
in_sh "dpkg --configure -a" >/dev/null || die "dpkg --configure -a failed"
in_sh "sed -i 's/^deb cdrom/#deb cdrom/' /etc/apt/sources.list" 2>/dev/null || true
in_sh "apt-get -y --force-yes autoremove" >"$W/autoremove.log" 2>&1 || echo "apt-get autoremove exited $? (the installer goes on)"
echo "  autoremove: $(grep -c '^Removing ' "$W/autoremove.log" || true) packages"
inst=$T/var/log/installer
mkdir -p "$inst"
gzip -c "$T/var/lib/dpkg/status" >"$inst/initial-status.gz"
echo "mint27-bootstrap.sh (BackOtter) installed this system from the rescue stick, replaying live-installer $LI_VERSION" >"$inst/live-installer.log"
cp "$W/grub-output.log" "$inst/grub-output.log"
cp "$W/iso/.disk/info" "$inst/media-info"
for f in live-installer.log grub-output.log media-info; do chmod 640 "$inst/$f"; in_root chgrp adm "/var/log/installer/$f" || true; done
rm -f "$T/etc/resolv.conf"
mv "$T/etc/resolv.conf.bk" "$T/etc/resolv.conf"

# --- BackShot1's SSH ---------------------------------------------------------------------
step "SSH for BackShot1: $SSH_PACKAGES, root by key only, the fixed host key, avahi"
mkdir -p "$T/run/bko-debs"
cp "$DEBS"/*.deb "$T/run/bko-debs/"
in_sh "dpkg -i /run/bko-debs/*.deb" >"$W/ssh-debs.log" 2>&1 || { tail -n 20 "$W/ssh-debs.log" >&2; die "dpkg -i of $SSH_PACKAGES's debs failed"; }
rm -rf "$T/run/bko-debs"
for p in openssh-server avahi-daemon; do
    [[ $(in_root dpkg-query -W -f '${db:Status-Status}' "$p" 2>/dev/null) == installed ]] || die "$p isn't installed in the target"
done
[[ -z $(in_root dpkg --audit 2>/dev/null) ]] || die "dpkg --audit isn't clean: $(in_root dpkg --audit | head -n 5)"
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -d -m 755 "$T/etc/ssh/sshd_config.d"
printf '# BackShot1: root by key only (mint27-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
    >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_root ssh-keygen -A >/dev/null || die "ssh-keygen -A failed"
in_root systemctl is-enabled -q ssh.socket 2>/dev/null || in_root systemctl enable ssh >/dev/null 2>&1 || true
in_root systemctl enable avahi-daemon >/dev/null 2>&1 || true

step "tidying the build's own files"
rm -f "$T/usr/sbin/policy-rc.d" "$no_prober"
[[ -L $T/etc/resolv.conf ]] || die "/etc/resolv.conf isn't the image's link again"
cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" &&
    cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
[[ ! -e $T/etc/default/grub.d/62_live-installer-resume.cfg ]] && ! grep -q resume_offset "$T/boot/grub/grub.cfg" ||
    die "hibernation is set up (62_live-installer-resume.cfg or resume_offset= in grub.cfg)"
# The passphrase in no file of the new system's /etc, /root or /boot (read
# by grep from the key file: never a command line).
leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" 2>/dev/null || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"

step "facts"
lsblk -o NAME,START,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE "$DISK"
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS -R "$T" | grep -vE " (proc|sysfs|tmpfs|efivarfs|devtmpfs|devpts) " | sed "s|^$T|/|; s|^//|/|"
ls -l "$T/swapfile" "$T/root/tester-password" "$T/boot/initrd.img-$kver"
grep -h '' "$T"/etc/default/grub.d/*.cfg | grep -E '^GRUB_' | sed 's/^/  grub.d: /'
grep -m 3 -E "^\s*(menuentry|linux|initrd)\s" "$T/boot/grub/grub.cfg"
find "$T/boot/efi" -type f | sed "s|^$T||" | sort
in_root efibootmgr -v | grep -Ev '^ +(dp|data):' || true
for u in ssh.socket ssh.service avahi-daemon lightdm NetworkManager; do echo "$u: $(in_root systemctl is-enabled "$u" 2>&1 || true)"; done
in_root id "$USERNAME"
echo "root: $(awk -F: '$1 == "root" { print substr($2, 1, 1) }' "$T/etc/shadow") (the password field's first character)"
ssh-keygen -lf "$T/etc/ssh/ssh_host_ed25519_key.pub" 2>/dev/null || cat "$T/etc/ssh/ssh_host_ed25519_key.pub"
df -h "$T" "$T/boot" "$T/boot/efi"

step "unmounting"
sync
# The EXIT trap stays until the end: if the close fails, cleanup() still
# turns the rescue's own swap on again and retries it.
teardown
cryptsetup close "$LUKS_NAME"
OPENED=no
host_swaps_back
rmdir "$W"
sync
echo BKO-MINT27-INSTALL-OK
trap - EXIT
