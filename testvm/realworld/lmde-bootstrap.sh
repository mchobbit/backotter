#!/bin/bash
# Install LMDE 7 "Gigi" Cinnamon (Linux Mint on Debian 13) on a real machine
# from another running Linux (the BackOtter rescue stick), the way its own
# installer, live-installer 2025.10.12, does "Automated Installation" with
# "Use LVM" and "Encrypt" ticked, for BackShot1 (docs/design/lmde.md).  The
# installer's commands are replayed in its order from its code
# (/usr/lib/live-installer: installer.py, partitioning.py, main.py), and the
# tools it runs in the live session (parted, mkfs, cryptsetup, lvm, mkswap,
# rsync, blkid) are the live system's own: the ISO's live squashfs under a
# tmpfs overlay, chrooted into, as the live session is; what it runs in the
# installed system runs chrooted into the target, as its do_run_in_chroot
# does.  As root, on the rescue:
#
#   lmde-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       lmde-7-cinnamon-64bit.iso; its sha256 is checked here (the one
#             in the release's sha256sum.txt)
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the LUKS passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at the
#             installer's "Encrypt" and in the initramfs)
#
# The disk, as partitioning.full_disk_format and create_partitions make it
# (UEFI: GPT, each partition by "mkpart primary", so each has the GPT name
# "primary"; parted --align optimal; megabytes of 1000000 bytes):
#   p1  2 MB to 302 MB, boot flag (the ESP type), mkfs.vfat -F 32, /boot/efi
#   p2  303 MB to 1327 MB, mkfs.ext4 -F, /boot
#   p3  1328 MB to the end: mkfs.ext4 -F, then LUKS2 (cryptsetup luksFormat -c
#       aes-xts-plain64 -h sha256 -s 512: cryptsetup 2.7's LUKS2 with
#       argon2id), opened as lvmlmde, a PV, the VG lvmlmde:
#         root  1 GB, then lvextend -l 100%FREE; mkfs.ext4 -FF, /
#         swap  the RAM's size; mkswap, swapon
# parted warns that p3 isn't aligned (no 1 MiB boundary is near enough to
# 1328 MB) and puts it at sector 2593750; the installer goes on, and so does
# this.  "lvextend -l 100%FREE", without a +, makes root as big as what was
# free, so about 1 GB of the VG stays free.  Both are the installer's doing,
# kept.
#
# Hibernation: the installer always sets it up (resume=/dev/mapper/lvmlmde-swap
# on the command line, a swap as big as the RAM), and so does this: it's a
# swap volume, not a file, so there is no resume_offset= that a restore would
# break and nothing for bko-holt's --reformat /=btrfs (R3) to refuse.
# bs1-adopt stops the testbed from sleeping, as everywhere.
#
# In start_installation's order: the squashfs copied with rsync, the
# chroot's mounts, the live kernel and initrd into /boot; the boot loader's
# packages (grub-pc purged; the pool's grub-efi*, grub-efi-amd64-signed and
# shim* debs dpkg -i'd); the live packages (live/filesystem.packages-remove,
# live-tools among them) purged, the live leftovers removed; the user tester
# (adduser --disabled-password, its groups, chpasswd), root locked (passwd
# -dl), LightDM's greeter-hide-users=false; fstab, mtab and crypttab:
#
#   fstab     #### Static Filesystem Table File, the proc line, then for /,
#             the swap, /boot and /boot/efi a "# DEVICE" comment and a UUID=
#             line (defaults 0 1; the swap sw 0 0)
#   crypttab  the image's header line, then
#             "lvmlmde   UUID=<LUKS UUID>   none   luks,discard,tries=3"
#
# Then finish_installation's: the host name and /etc/hosts, the locale
# (en_US: no l10n debs), the time zone (Europe/Paris), the drivers
# (mint-drivers: a Broadcom card is refused here; the image has no NVIDIA
# tarball), the keyboard (pc105, us), for LUKS the initramfs modules
# (aes-i586 aes_x86_64 dm-crypt dm-mod xts), grub.d's 61_live-installer.cfg
# (GRUB_CMDLINE_LINUX: cryptdevice=UUID=<LUKS UUID>:lvmlmde
# root=/dev/mapper/lvmlmde-root resume=/dev/mapper/lvmlmde-swap) and
# sysfs.d/local.conf (power/disk = shutdown); grub-install --force DISK with
# efivarfs bound in (so it makes the NVRAM entry for \EFI\debian\shimx64.efi:
# GRUB_DISTRIBUTOR is "Debian" in 50_lmde.cfg), memtest86+ purged,
# update-grub, grub-mkconfig twice, adjust-grub-title until an "LMDE" entry
# shows; update-initramfs -t -u -k all, adjust-grub-title, the initrd's
# sha1sum (it fails: the image has no /var/lib/initramfs-tools; the
# installer ignores that, and so does this); dpkg --configure -a, autoremove.
#
# The initramfs, and live-tools: the image's /usr/sbin/update-initramfs is
# live-tools' wrapper (a dpkg diversion), which does nothing while
# /proc/cmdline says boot=live.  The installer's last update-initramfs is
# the only one that sees crypttab, so the install boots only if the purge of
# live-tools gave the real one back.  So that this replay tests that and
# doesn't hide it (the rescue's command line has no boot=live), the chroots'
# /proc/cmdline is the ISO's own live command line (a file bound over it)
# during the installer's steps.  After the purge the diversion must be gone,
# and after the last update-initramfs the initrd's cryptroot/crypttab must
# name lvmlmde.  If not, this stops and says so: a finding about LMDE's
# installer, which nothing here repairs.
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
# (packages.linuxmint.com and Debian's), into lists and caches of this run's
# own, before the disk is erased (this needs the network), and kept for the
# next run.  apt may bring a newer openssh-client along.  They are dpkg -i'd
# into the target after the installer's steps; then root by key only, the
# fixed host key, ssh-keygen -A for the rest, ssh and avahi-daemon enabled.
# bs1-adopt then finds sshd and needs no network.  The user tester's random
# password is in /root/tester-password (mode 600, printed nowhere).  The
# passphrase is read only by cryptsetup, from KEYS_DIR on its stdin: never
# printed, logged, copied or put on a command line, and checked to be in no
# file of the new system.  Prints BKO-LMDE-INSTALL-OK.
#
# Where this is not the installer: the disk is taken apart (LVM deactivated
# where the installer vgremove's it, LUKS mappings closed) and wiped first;
# the rescue's own swaps go off until the end (the initramfs hooks would see
# them) and come back after; the passphrase reaches cryptsetup from a file,
# not from "echo -n PASSPHRASE |" (the same bytes, but for a backslash, which
# dash's echo may change: noted if there is one); the kernel version is the
# image's (the installer's uname -r is the live kernel's, the same one); the
# target's /run is a tmpfs with the stick's /run/udev (the installer binds
# the live session's /run); grub-mkconfig runs with os-prober off (a
# build-time grub.d drop-in, removed after), so the stick and the backup
# drive aren't listed; a policy-rc.d keeps maintainer scripts from starting
# services while it builds; apt and dpkg run with
# DEBIAN_FRONTEND=noninteractive; a failure the installer passes over (LVM,
# dpkg -i of the boot loader, live packages left, grub-install, no "LMDE" entry)
# stops this script; the swap is turned off, the VG deactivated and the LUKS
# mapping closed at the end (the installer leaves them for the reboot).

set -euo pipefail
umask 022    # the installer's: the files written below get its modes
USAGE="usage: lmde-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_SHA256=520b9de3e06871d69292f0e82a5979b62088ad83fdf4dce1d19100118a7033e4
ISO_NAME=lmde-7-cinnamon-64bit.iso
LI_VERSION=2025.10.12
LUKS_NAME=lvmlmde             # the LUKS mapping's name
VG=lvmlmde                    # the volume group's: the same
LVROOT=/dev/mapper/$VG-root LVSWAP=/dev/mapper/$VG-swap
EFI_ID=debian                 # 50_lmde.cfg's GRUB_DISTRIBUTOR, lower-cased
MIN_ROOT_MB=12000             # the copied system is about 7 GB
# The ISO's own live command line (boot/grub/grub.cfg's first entry).
LIVE_CMDLINE="BOOT_IMAGE=/live/vmlinuz boot=live live-config live-media-path=/live findiso= quiet splash --"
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
SSH_PACKAGES="openssh-server"
W=/run/bko-lmde

die() { echo "lmde-bootstrap: $*" >&2; exit 1; }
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

# swap_mb RAM_KB: create_partitions' swap size: int(round(MemTotal / 1024, 0)).
swap_mb() { awk -v kb="$1" 'BEGIN { printf "%.0f\n", kb / 1024 }'; }

# root_mb DISK_BYTES SWAP_MB: about how big the installer makes /, in MiB:
# the disk less p3's start (2593750 sectors), LUKS2's 16 MiB header and LVM's
# 1 MiB, the swap, and the 1 GB that lvextend -l 100%FREE leaves free.
root_mb() { awk -v b="$1" -v s="$2" 'BEGIN { printf "%d\n", b / 1048576 - 2593750 / 2048 - 17 - s - 1024 }'; }

# part_prefix DISK: get_device_naming_scheme_prefix ("p" after a digit).
part_prefix() { case $1 in *[0-9]) echo p ;; *) echo "" ;; esac; }

# fstab_text ROOT_UUID SWAP_UUID BOOT_DEV BOOT_UUID ESP_DEV ESP_UUID:
# write_fstab's automated layout.
fstab_text() {
    printf '#### Static Filesystem Table File\nproc\t/proc\tproc\tdefaults\t0\t0\n'
    printf '# %s\nUUID=%s /  ext4 defaults 0 1\n' "$LVROOT" "$1"
    printf '# %s\nUUID=%s none   swap sw 0 0\n' "$LVSWAP" "$2"
    printf '# %s\nUUID=%s /boot  ext4 defaults 0 1\n' "$3" "$4"
    printf '# %s\nUUID=%s /boot/efi  vfat defaults 0 1\n' "$5" "$6"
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

# grub_61_text LUKS_UUID: 61_live-installer.cfg.
grub_61_text() {
    printf '#! /bin/sh\nset -e\n\nGRUB_CMDLINE_LINUX="cryptdevice=UUID=%s:%s root=%s resume=%s"\n' "$1" "$LUKS_NAME" "$LVROOT" "$LVSWAP"
}

# grub_has_entry FILE: do_check_grub: a menuentry line naming LMDE.
grub_has_entry() { grep -qE 'menuentry.*(class linuxmint|Linux Mint|LMDE)' "$1"; }

# efi_debs POOL: the debs start_installation copies to /target/debs, by its
# three globs.
efi_debs() {
    local f
    for f in "$1"/main/g/grub2/grub-efi* "$1"/main/g/grub-efi-amd64-signed/* "$1"/main/s/shim*/*; do
        [[ ! -f $f ]] || printf '%s\n' "$f"
    done
}

# real_update_initramfs ROOT SQ: true if ROOT's /usr/sbin/update-initramfs is
# initramfs-tools' own again: a plain file, the one the image SQ keeps
# diverted (live-tools' wrapper is a link to ../bin/live-update-initramfs).
real_update_initramfs() {
    [[ -f $1/usr/sbin/update-initramfs && ! -L $1/usr/sbin/update-initramfs ]] &&
        [[ ! -e $1/usr/sbin/update-initramfs.orig.initramfs-tools ]] &&
        cmp -s "$1/usr/sbin/update-initramfs" "$2/usr/sbin/update-initramfs.orig.initramfs-tools"
}

# check_installer DIR: DIR's live-installer is the one this replays, by the
# lines whose commands and texts are copied here, word for word.
check_installer() {
    local want
    while IFS= read -r want; do
        [[ -n $want ]] || continue
        grep -qF -- "$want" "$1/installer.py" || die "live-installer's installer.py has no \"$want\": not the installer ($LI_VERSION) this replays"
    done <<'WANT'
cryptsetup luksFormat -c aes-xts-plain64 -h sha256 -s 512 %s
cryptsetup luksOpen %s lvmlmde
"pvcreate -y %s"
"vgcreate -y lvmlmde %s"
"lvcreate -y -n root -L 1GB lvmlmde"
swap_size = int(round(int(subprocess.getoutput("awk '/^MemTotal/{ print $2 }' /proc/meminfo")) / 1024, 0))
"lvcreate -y -n swap -L %dMB lvmlmde"
"lvextend -l 100\%FREE /dev/lvmlmde/root"
"mkfs.ext4 /dev/mapper/lvmlmde-root -FF"
"mkswap -f /dev/mapper/lvmlmde-swap"
"swapon /dev/mapper/lvmlmde-swap"
rsync --verbose --archive --no-D --acls
--hard-links --xattrs {rsync_filter}
home/* dev/* proc/* sys/* tmp/* run/* mnt/* media/* lost+found source target
cp {self.pool}/main/g/grub2/grub-efi* /target/debs/
cp {self.pool}/main/g/grub-efi-amd64-signed/* /target/debs/
cp {self.pool}/main/s/shim*/* /target/debs/
DEBIAN_FRONTEND=noninteractive apt-get remove --purge --yes grub-pc
self.do_run_in_chroot("dpkg -i /debs/*")
apt-get remove --purge --yes --force-yes %s
self.do_run_in_chroot("passwd -dl root")
proc\t/proc\tproc\tdefaults\t0\t0\n
%s /  ext4 defaults 0 1\n
%s none   swap sw 0 0\n
%s /boot  ext4 defaults 0 1\n
%s /boot/efi  vfat defaults 0 1\n
grep -v swap {fstab} > {mtab}
echo 'lvmlmde   {self.get_blkid(self.auto_root_physical_partition)}   none   luks,discard,tries=3' >> {path}
XKBOPTIONS=grp:win_space_toggle
echo aes-i586 >> /etc/initramfs-tools/modules
GRUB_CMDLINE_LINUX="cryptdevice=%s:lvmlmde root=/dev/mapper/lvmlmde-root resume=/dev/mapper/lvmlmde-swap"\n
echo \"power/disk = shutdown\" >> /etc/sysfs.d/local.conf
self.do_run_in_chroot("grub-install --force %s" % self.setup.grub_device)
self.do_run_in_chroot("update-grub")
self.do_run_in_chroot("/usr/sbin/update-initramfs -t -u -k all")
/usr/bin/sha1sum /boot/initrd.img-%s > /var/lib/initramfs-tools/%s
apt-get -y --force-yes autoremove
WANT
    while IFS= read -r want; do
        [[ -n $want ]] || continue
        grep -qF -- "$want" "$1/partitioning.py" || die "live-installer's partitioning.py has no \"$want\": not the installer ($LI_VERSION) this replays"
    done <<'WANT'
os.system("parted -s %s mklabel %s" % (device.path, disk_label))
(installer.setup.gptonefi, EFI_MOUNT_POINT, 'vfat', 'mkfs.vfat {} -F 32 ', 300),
(create_boot, '/boot', 'ext4', 'mkfs.ext4 -F {}', 1024),
(True, '/', 'ext4', 'mkfs.ext4 -F {}', 0),
run_parted = lambda cmd: os.system('parted --script --align optimal {} {} ; sync'.format(device.path, cmd))
start_mb = 2
mkpart_cmd = 'mkpart primary {}MB {}'.format(start_mb, end)
start_mb += size_mb + 1
run_parted('set 1 boot on')
WANT
    # The page: "Encrypt" can't stay ticked without "Use LVM".
    grep -qF '# Force LVM for LUKs' "$1/main.py" || die "live-installer's main.py doesn't force LVM for LUKS: not the installer ($LI_VERSION) this replays"
}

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
# The installer's sh is dash, whose echo -n reads backslash escapes.
if grep -qF "\\" "$KEY"; then echo "note: the passphrase has a backslash: the installer's \"echo -n\" could set another one than was typed; this sets it as typed"; fi
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot losetup cryptsetup vgchange pvs vgs find realpath cmp od awk swapon swapoff mountpoint; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true
for m in "/dev/mapper/$LUKS_NAME" "$LVROOT" "$LVSWAP"; do
    [[ ! -e $m ]] || die "$m is open already (an earlier run's? swapoff $LVSWAP; vgchange -an $VG; cryptsetup close $LUKS_NAME)"
done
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
# on_disk_vgs: the VGs with a PV on the disk (lsblk names holders that are
# no PV, for which pvs fails: that mustn't decide).
on_disk_vgs() { lsblk -lnpo NAME "$DISK" | { xargs -r pvs --noheadings -o vg_name 2>/dev/null || true; } | awk 'NF { print $1 }' | sort -u; }
if vgs --noheadings -o vg_name 2>/dev/null | awk 'NF { print $1 }' | grep -qxF "$VG" && ! on_disk_vgs | grep -qxF "$VG"; then
    die "another disk has a VG $VG: vgcreate would refuse the name"
fi
# The swap and / the installer would make here.
SWAP_MB=$(swap_mb "$(awk '$1 == "MemTotal:" { print $2 }' /proc/meminfo)")
ROOT_MB=$(root_mb "$(blockdev --getsize64 "$DISK")" "$SWAP_MB")
(( ROOT_MB >= MIN_ROOT_MB )) || die "$DISK is too small: a swap of $SWAP_MB MB (the RAM's size) would leave / $ROOT_MB MB; LMDE needs $MIN_ROOT_MB"

# --- The live system: the ISO's squashfs under a tmpfs, chrooted into -----------------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.  The target is mounted at the live root's /target, the
# squashfs at its /source and the ISO at its /run/live/medium, where the
# installer has them.
HOST_SWAPS=() PROC_SWAPS=/proc/swaps SYS_BLOCK=/sys/block OPENED=no VG_UP=no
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
# zram_set_up NAME: zram NAME (zram0) is set up (it has a size).  The kernel
# refuses a new algorithm or size then (EBUSY), and with it the start of
# zram-generator's setup service.
zram_set_up() { [[ -r $SYS_BLOCK/$1/disksize && $(<"$SYS_BLOCK/$1/disksize") != 0 ]]; }
# zram_in_use NAME: zram NAME is a swap or mounted.
zram_in_use() {
    awk -v d="/dev/$1" '$1 == d { f = 1 } END { exit !f }' "$PROC_SWAPS" || findmnt -rn -S "/dev/$1" >/dev/null
}
# zram_reset NAME: zram NAME emptied, by the kernel's own file, as
# zram-generator does it.  Not zramctl --reset: the stick's (util-linux 2.42)
# also removes the device, and systemd then waits 90 s for one that doesn't
# come back (guest build 2).
zram_reset() { echo 1 >"$SYS_BLOCK/$1/reset"; }
# zram_unset DEV: DEV, if it is a zram whose swap unit host_swaps_off stopped
# (in HOST_SWAPS with a unit) and it isn't in use, emptied for its setup
# service to set up anew.  The service's own ExecStop does that (a write to
# the zram's reset); the kernel refuses it while anything has the device
# open.  udev does, for a moment, just as the swap goes off: swapoff closes
# the device, and udev reads it again.  (On the stick with busy CPUs 65 of 100
# such resets failed, a settle before the stop didn't help, and with udev
# paused none failed.)  The service can still be stopping when systemctl stop
# of the swap unit is back, so it is waited for first.  Says so if the reset
# was still needed, with what may show why, then does it itself once udev is
# done, up to 5 times.  Fails if DEV stays set up, or is gone.
zram_unset() {
    local z=${1#/dev/} r s u ours=no try err
    [[ $z =~ ^zram[0-9]+$ ]] || return 0
    for r in ${HOST_SWAPS[@]+"${HOST_SWAPS[@]}"}; do
        read -r s _ u <<<"$r"
        [[ $s != "$1" || $u == - ]] || ours=yes
    done
    [[ $ours == yes ]] || return 0
    ! zram_in_use "$z" || return 0
    systemctl stop "systemd-zram-setup@$z.service" >/dev/null 2>&1 || true
    zram_set_up "$z" || return 0
    {
        echo "zram-reset: $1 is still set up (disksize $(<"$SYS_BLOCK/$z/disksize")) though its setup service has stopped"
        find /proc/[0-9]*/fd -lname "$1" 2>/dev/null | cut -d/ -f3 | sort -u |
            while read -r s; do echo "  has it open: $s $(cat "/proc/$s/comm" 2>/dev/null)"; done
        journalctl -b --no-pager -n 300 2>/dev/null | grep -iF zram | tail -n 6 | sed 's/^/  journal: /'
    } >&2 || true
    for try in 1 2 3 4 5; do
        if command -v udevadm >/dev/null; then udevadm settle --timeout=10 || true; fi
        if zram_in_use "$z"; then echo "zram-reset: $1 is in use again: left alone" >&2; return 0; fi
        err=$( { zram_reset "$z"; } 2>&1) || true
        if [[ ! -e $SYS_BLOCK/$z ]]; then echo "zram-reset: $1 is gone" >&2; return 1; fi
        if ! zram_set_up "$z"; then echo "zram-reset: $1 reset on try $try" >&2; return 0; fi
        sleep 1
    done
    echo "zram-reset: couldn't reset $1: ${err:-no error, but it is still set up}" >&2
    return 1
}
# host_swaps_off SWAPS: every swap in SWAPS (/proc/swaps) off until the end,
# each recorded in HOST_SWAPS as "DEV PRIORITY UNIT" (UNIT - for none).  A
# swap a systemd unit holds goes off through systemctl (zram-generator's
# setup service is BindsTo= its swap unit: a bare swapoff resets the device),
# and a zram is seen to be reset (zram_unset; only a warning here, since
# swap_unit_start tries again).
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
        zram_unset "$s" || true
        echo "the rescue's swap $s is off until the end (priority $prio$([[ $u == - ]] || echo ", $u"))"
    done < <(tail -n +2 "$1")
}
# unit_start UNIT: systemctl start UNIT, given up after START_LIMIT s (it takes
# a tenth of one; systemd itself waits 90 s for a device).  The start is
# called off then, by a stop, and the exit status is timeout's 124.
START_LIMIT=15
unit_start() {
    local rc=0
    timeout "$START_LIMIT" systemctl start "$1" || rc=$?
    if (( rc == 124 )); then
        echo "$1 didn't start in $START_LIMIT s: called off" >&2
        timeout "$START_LIMIT" systemctl stop "$1" >/dev/null 2>&1 || true
    fi
    return "$rc"
}
# swap_unit_start UNIT DEV: UNIT, whose swap is DEV, started (unit_start);
# before each try, zram_unset DEV.  A zram that is gone isn't waited for.  If
# that fails ("A dependency job for dev-zram0.swap failed"), a few lines on why
# to stderr (systemctl status of UNIT and the services it Requires= or
# BindsTo=, such as systemd-zram-setup@zram0.service, and the journal's last
# lines on zram or UNIT), then up to 3 more tries, each after udevadm settle
# and reset-failed of UNIT and those services.
swap_unit_start() {
    local u=$1 deps try
    if [[ $2 == /dev/zram* && ! -e $SYS_BLOCK/${2#/dev/} ]]; then echo "$2 is gone: $u can't start" >&2; return 1; fi
    zram_unset "$2" || true
    unit_start "$u" && return 0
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
        zram_unset "$2" || true
        if unit_start "$u"; then echo "started $u on try $try" >&2; return 0; fi
    done
    return 1
}
# host_swaps_back: the rescue's own swaps on again, as they were.  Only
# warns: the install itself is done.
host_swaps_back() {
    local r s prio u now
    for r in ${HOST_SWAPS[@]+"${HOST_SWAPS[@]}"}; do
        read -r s prio u <<<"$r"
        if [[ $u != - ]]; then swap_unit_start "$u" "$s" || echo "couldn't start $u ($s) again" >&2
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
# swap_shown: the installed system's swap volume as /proc/swaps shows it;
# fails if it isn't on.  The swapon ran chrooted into the live root, so the
# path is that of the live root's own /dev mount: $W/live/dev/dm-N from here,
# and /dm-N once that mount is gone (rehearsal run 1).  So only the last
# component counts: the volume's kernel name, or its mapper name.
swap_shown() {
    local d
    d=$(readlink -f "$LVSWAP" 2>/dev/null) || d=$LVSWAP
    awk -v d="${d##*/}" -v n="${LVSWAP##*/}" '
        NR > 1 && $2 == "partition" { b = $1; sub(/.*\//, "", b); if (b == d || b == n) { print $1; f = 1 } }
        END { exit !f }' "$PROC_SWAPS"
}
# swap_off: the installed system's swap volume off, if it is on; fails if it
# is still on after.  Before teardown: a swap in use holds the live root's
# /dev mount, and the volume itself.
swap_off() {
    local s
    s=$(swap_shown) || return 0
    swapoff "$LVSWAP" || { echo "lmde-bootstrap: swapoff $LVSWAP ($s) failed" >&2; return 1; }
    ! s=$(swap_shown) || { echo "lmde-bootstrap: $LVSWAP is still on after swapoff ($s)" >&2; return 1; }
}
# vg_down: the VG's volumes gone, so the LUKS mapping can close: with the
# rescue's lvm, or by their mappings (its lvm may keep a devices file that
# doesn't list this disk).
vg_down() {
    udevadm settle --timeout=20 2>/dev/null || true
    vgchange -an "$VG" >/dev/null 2>&1 || true
    if [[ -e $LVROOT || -e $LVSWAP ]]; then
        command -v dmsetup >/dev/null || return 1
        [[ ! -e $LVSWAP ]] || dmsetup remove "$VG-swap" || return 1
        [[ ! -e $LVROOT ]] || dmsetup remove "$VG-root" || return 1
    fi
}
cleanup() {
    set +e
    if [[ $VG_UP == yes ]]; then swap_off; fi
    teardown
    if [[ $VG_UP == yes ]]; then vg_down; fi
    if [[ $OPENED == yes && -e /dev/mapper/$LUKS_NAME ]]; then cryptsetup close "$LUKS_NAME"; fi
    host_swaps_back
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "lmde-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-lmde "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
SQFS=$W/iso/live/filesystem.squashfs
for f in live/filesystem.squashfs live/vmlinuz live/filesystem.packages-remove .disk/info; do
    [[ -f $W/iso/$f ]] || die "$ISO has no $f"
done
LIVE_INITRD=""
for f in initrd.img initrd.lz; do [[ -f $W/iso/live/$f ]] && { LIVE_INITRD=$W/iso/live/$f; break; }; done
[[ -n $LIVE_INITRD ]] || die "$ISO has no live/initrd.img or initrd.lz"
mount -t squashfs -o loop,ro "$SQFS" "$W/lower"
SQ=$W/lower L=$W/live
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
grep -qx 'PRETTY_NAME="LMDE 7 (gigi)"' "$L/usr/lib/os-release" && grep -qx 'VERSION_ID="7"' "$L/usr/lib/os-release" ||
    die "the ISO's live root isn't LMDE 7"
echo "image: $(. "$L/usr/lib/os-release" && echo "$PRETTY_NAME (Debian $DEBIAN_VERSION_FULL, $DEBIAN_CODENAME)"), $(cat "$W/iso/.disk/info")"
LI=$L/usr/lib/live-installer
[[ -f $LI/installer.py && -f $LI/partitioning.py && -f $LI/main.py ]] || die "the live root has no /usr/lib/live-installer"
# Any other version of the installer stops before the disk is touched.
check_installer "$LI"
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
mkdir -p "$L/run/lock/lvm" "$L/run/lvm" "$L/run/cryptsetup" "$L/run/live/medium"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
mount --bind "$W/iso" "$L/run/live/medium"
# The live command line, as the live session's programs see it.
printf '%s\n' "$LIVE_CMDLINE" >"$W/live-cmdline"
mount --bind "$W/live-cmdline" "$L/proc/cmdline"
# The stick's resolver (for the debs, below).
cp -L /etc/resolv.conf "$L/etc/resolv.conf" 2>/dev/null || true
live() { chroot "$L" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
# lsh CMD: CMD as the installer's os.system runs it in the live session.
lsh() { live /bin/sh -c "$1"; }
for t in parted mkfs.vfat mkfs.ext4 cryptsetup pvcreate vgcreate lvcreate lvextend mkswap swapon rsync blkid dpkg-query apt-get mint-drivers; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done
li_ver=$(live dpkg-query -W -f '${Version}' live-installer 2>/dev/null || true)
[[ $li_ver == "$LI_VERSION" ]] || die "the live root's live-installer is \"$li_ver\", not $LI_VERSION"
[[ -e $L/usr/share/zoneinfo/$TZONE ]] || die "the live root has no zoneinfo for $TZONE"
ADJUST_TITLE=/usr/share/debian-system-adjustments/systemd/adjust-grub-title
[[ -f $L$ADJUST_TITLE ]] || die "the live root has no adjust-grub-title"
[[ -f $SQ/usr/sbin/update-initramfs.orig.initramfs-tools ]] || die "the image has no diverted update-initramfs: its live-tools isn't the one this was written for"
kimgs=("$SQ"/boot/vmlinuz-*)
[[ ${#kimgs[@]} -eq 1 && -f ${kimgs[0]} && ! -L ${kimgs[0]} ]] || die "the image's /boot has ${#kimgs[@]} vmlinuz-*; LMDE 7's has one"
kver=${kimgs[0]##*/vmlinuz-}
[[ -d $SQ/usr/lib/modules/$kver ]] || die "the image has no /usr/lib/modules/$kver"
echo "kernel: $kver (live/vmlinuz $(cmp -s "$W/iso/live/vmlinuz" "${kimgs[0]}" && echo "is" || echo "isn't") the image's /boot/vmlinuz-$kver)"
debs=$(efi_debs "$W/iso/pool")
for p in grub-efi-amd64 grub-efi-amd64-bin grub-efi-amd64-signed shim-signed shim-signed-common shim-unsigned; do
    grep -q "/${p}_[^/]*\.deb\$" <<<"$debs" || die "the ISO's pool has no ${p}_*.deb"
done

# --- Before the erase: the drivers, the packages to purge, the debs ----------------------
step "the installer's choices, read before anything is erased"
drivers=$(live mint-drivers 2>/dev/null || true)
! grep -q broadcom-sta-dkms <<<"$drivers" || die "mint-drivers wants broadcom-sta-dkms here: the installer's Broadcom step isn't replayed"
[[ ! -e $L/usr/share/live-installer/nvidia-driver.tar.gz ]] || die "the image has an NVIDIA driver tarball: that step isn't replayed"
# start_installation's list: the whole file, newlines made spaces.
remove=$(tr '\n' ' ' <"$W/iso/live/filesystem.packages-remove")
echo "live packages to purge: $(wc -w <<<"$remove"): $remove"
for p in live-tools live-boot live-boot-initramfs-tools live-config live-installer mint-live-session; do
    grep -qE "(^| )$p( |\$)" <<<"$remove" || die "the purge list has no $p"
done
echo "swap: $SWAP_MB MB (the RAM's size); / about $ROOT_MB MB"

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
# The rescue's own swaps off until the end: with one on, cryptsetup's and
# initramfs-tools' hooks could take it for the resume device.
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
# mkpart NUMBER START END MKFS: one partition, then its file system, with
# the installer's command lines; waits for the node as it does.
mkpart() {
    local dev=$DISK$PFX$1 i
    lsh "parted --script --align optimal $DISK mkpart primary $2 $3 ; sync"
    for i in 0 1 2 3 4 5; do
        udevadm settle 2>/dev/null || true
        [[ -b $dev ]] && break
        (( i < 5 )) || die "the partition $dev could not be created"
        sync; sleep 1
    done
    lsh "${4//%s/$dev}" >/dev/null || die "\"${4//%s/$dev}\" failed"
}
mkpart 1 2MB 302MB 'mkfs.vfat %s -F 32 '
mkpart 2 303MB 1327MB 'mkfs.ext4 -F %s'
mkpart 3 1328MB 100% 'mkfs.ext4 -F %s'
lsh "parted --script --align optimal $DISK set 1 boot on ; sync"
udevadm settle

step "LUKS on $ROOTP, opened as $LUKS_NAME (create_partitions)"
# The passphrase on cryptsetup's stdin, as the installer's "echo -n ... |"
# gives it: no --key-file, no question (stdin isn't a terminal).
live cryptsetup luksFormat -c aes-xts-plain64 -h sha256 -s 512 "$ROOTP" <"$KEY" || die "luksFormat failed"
live cryptsetup luksOpen "$ROOTP" "$LUKS_NAME" <"$KEY" || die "luksOpen failed"
OPENED=yes
udevadm settle
LUKS_UUID=$(live cryptsetup luksUUID "$ROOTP")
[[ $LUKS_UUID =~ ^[0-9a-f-]{36}$ ]] || die "$ROOTP's LUKS UUID is \"$LUKS_UUID\""
live cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID):|^\s+(cipher|PBKDF|Hash|Key|sector):' | sort -u | sed 's/^/  /'

step "LVM: the VG $VG on it, root and swap"
lsh "pvcreate -y /dev/mapper/$LUKS_NAME" || die "pvcreate failed"
VG_UP=yes
lsh "vgcreate -y $VG /dev/mapper/$LUKS_NAME" || die "vgcreate failed"
lsh "lvcreate -y -n root -L 1GB $VG" || die "lvcreate root failed"
lsh "lvcreate -y -n swap -L ${SWAP_MB}MB $VG" || die "lvcreate swap failed"
lsh "lvextend -l 100%FREE /dev/$VG/root" || die "lvextend root failed"
udevadm settle
for _ in 1 2 3 4 5; do [[ -b $LVROOT && -b $LVSWAP ]] && break; sleep 1; done
[[ -b $LVROOT && -b $LVSWAP ]] || die "no $LVROOT or $LVSWAP after lvcreate"
lsh "mkfs.ext4 $LVROOT -FF" >/dev/null || die "mkfs.ext4 on $LVROOT failed"
lsh "mkswap -f $LVSWAP" >/dev/null || die "mkswap on $LVSWAP failed"
lsh "swapon $LVSWAP" || die "swapon $LVSWAP failed"
udevadm settle
live vgs --units m -o vg_name,vg_size,vg_free,vg_extent_size "$VG" | sed 's/^/  /'
live lvs --units m -o lv_name,lv_size "$VG" | sed 's/^/  /'

step "mounting the target at /target"
TL=/target T=$L/target
mkdir -p "$T" "$L/source"
mount -t ext4 "$LVROOT" "$T"
mkdir -p "$T/boot"; mount -t ext4 "$BOOTP" "$T/boot"
mkdir -p "$T/boot/efi"; mount -t vfat "$ESP" "$T/boot/efi"

# --- the copy ---------------------------------------------------------------------------
step "rsync of live/filesystem.squashfs to /target"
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
    etc/default/console-setup etc/default/grub.d/61_live-installer.cfg etc/default/grub.d/zz-bko-build-no-os-prober.cfg \
    usr/sbin/policy-rc.d root/tester-password etc/shadow etc/lightdm/lightdm.conf etc/resolv.conf etc/resolv.conf.bk \
    etc/ssh/sshd_config.d/10-backshot1.conf; do
    [[ ! -L $T/$f || $(readlink "$T/$f") != /* ]] || die "the image's /$f is a link to $(readlink "$T/$f")"
done
[[ -f $T/etc/resolv.conf && ! -L $T/etc/resolv.conf ]] || die "the image's /etc/resolv.conf isn't a plain file"
[[ $(readlink "$T/etc/mtab") == ../proc/self/mounts ]] || die "the image's /etc/mtab isn't a link to ../proc/self/mounts"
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
# The live root's /proc, private, so the bound command line stays in here.
mount --bind "$L/proc" "$T/proc"; mount --make-private "$T/proc"
mount --bind "$W/live-cmdline" "$T/proc/cmdline"
cmp -s "$W/live-cmdline" "$T/proc/cmdline" || die "the live command line isn't in the chroot"
! cmp -s "$W/live-cmdline" /proc/cmdline || die "the live command line is bound outside the chroot too"
mount -t tmpfs -o mode=0755 run "$T/run"
mkdir -p "$T/run/lock/lvm" "$T/run/lvm" "$T/run/cryptsetup"
if [[ -d /run/udev ]]; then mkdir -p "$T/run/udev"; mount --bind /run/udev "$T/run/udev"; fi
mv "$T/etc/resolv.conf" "$T/etc/resolv.conf.bk"
cp -fL /etc/resolv.conf "$T/etc/resolv.conf" 2>/dev/null || : >"$T/etc/resolv.conf"
mkdir -p "$T/sys/firmware/efi/efivars"
mount --bind /sys/firmware/efi/efivars "$T/sys/firmware/efi/efivars"
cp "$W/iso/live/vmlinuz" "$T/boot/vmlinuz-$kver"
cp "$LIVE_INITRD" "$T/boot/initrd.img-$kver"
# No os-prober while building (grub-mkconfig would list the stick and the
# backup drive); a grub.d drop-in after 50_lmde.cfg, gone again below.  No
# services started by maintainer scripts while building.
no_prober=$T/etc/default/grub.d/zz-bko-build-no-os-prober.cfg
[[ -f $T/etc/default/grub.d/50_lmde.cfg ]] || die "the image has no /etc/default/grub.d/50_lmde.cfg"
grep -qx 'GRUB_DISTRIBUTOR="Debian"' "$T/etc/default/grub.d/50_lmde.cfg" || die "50_lmde.cfg's GRUB_DISTRIBUTOR isn't \"Debian\""
echo 'GRUB_DISABLE_OS_PROBER=true' >"$no_prober"
printf '#!/bin/sh\nexit 101\n' >"$T/usr/sbin/policy-rc.d"
chmod 755 "$T/usr/sbin/policy-rc.d"

step "the boot loader's packages: grub-pc purged, the pool's GRUB and shim"
mkdir -p "$T/debs"
while IFS= read -r f; do cp "$f" "$T/debs/"; done <<<"$debs"
find "$T/debs" -type f -printf '  %f\n' | sort
in_sh "DEBIAN_FRONTEND=noninteractive apt-get remove --purge --yes grub-pc" >"$W/grub-pc.log" 2>&1 || { tail -n 20 "$W/grub-pc.log" >&2; die "purging grub-pc failed"; }
in_sh "dpkg -i /debs/*" >"$W/grub-debs.log" 2>&1 || { tail -n 20 "$W/grub-debs.log" >&2; die "dpkg -i of the boot loader's debs failed"; }
rm -rf "$T/debs"

step "removing the live packages"
in_sh "apt-get remove --purge --yes --force-yes $remove" >"$W/purge.log" 2>&1 || echo "apt-get remove exited $? (the installer goes on)"
echo "  dpkg steps: $(grep -cE '^(Removing|Purging) ' "$W/purge.log" || true)"
grep -E 'update-initramfs' "$W/purge.log" | sort | uniq -c | sed 's/^/  /' || true
for d in /etc/live /lib/live '/etc/casper*' /lib/casper /usr/lib/casper /usr/share/casper; do in_sh "rm -rf $d"; done
# shellcheck disable=SC2086
left=$(in_root dpkg-query -W -f '${db:Status-Status} ${Package}\n' $remove 2>/dev/null | awk '$1 == "installed" { print $2 }' || true)
[[ -z $left ]] || { tail -n 20 "$W/purge.log" >&2; die "the live packages are still installed: $left"; }
# live-tools' diversion gone, or the last update-initramfs does nothing.
real_update_initramfs "$T" "$SQ" ||
    die "/usr/sbin/update-initramfs is still live-tools' after the purge ($(in_root dpkg-divert --list '*update-initramfs*' | paste -sd ';' -)): the installed system couldn't unlock its root (a finding: docs/design/lmde.md)"
echo "  /usr/sbin/update-initramfs is initramfs-tools' own again"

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

step "fstab, mtab and crypttab"
uuid() { blkid -s UUID -o value "$1"; }
ROOT_FS_UUID=$(uuid "$LVROOT") SWAP_UUID=$(uuid "$LVSWAP") BOOT_UUID=$(uuid "$BOOTP") ESP_UUID=$(uuid "$ESP")
[[ -n $ROOT_FS_UUID && -n $SWAP_UUID && -n $BOOT_UUID && -n $ESP_UUID ]] || die "no UUID for $LVROOT, $LVSWAP, $BOOTP or $ESP"
fstab_text "$ROOT_FS_UUID" "$SWAP_UUID" "$BOOTP" "$BOOT_UUID" "$ESP" "$ESP_UUID" >"$T/etc/fstab"
# write_mtab writes through the image's link into /proc, which takes nothing.
lsh "grep -v swap $TL/etc/fstab > $TL/etc/mtab" 2>/dev/null || echo "  writing /etc/mtab failed (a link to /proc/self/mounts; the installer goes on)"
[[ $(readlink "$T/etc/mtab") == ../proc/self/mounts ]] || die "/etc/mtab isn't the image's link any more"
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
# setup_localization: nothing for en_US.  The drivers: none (checked above).
for f in console-setup keyboard; do
    [[ -f $T/etc/default/$f ]] || die "the image has no /etc/default/$f"
    keyboard_rewrite "$T/etc/default/$f" "$KB_MODEL" "$KB_LAYOUT" "$KB_VARIANT" "$([[ $f == keyboard ]] && echo yes || echo no)" \
        >"$T/etc/default/$f.new"
    in_sh "rm /etc/default/$f" && in_sh "mv /etc/default/$f.new /etc/default/$f" || die "/etc/default/$f couldn't be replaced"
done
[[ ! -e $T/usr/lib/linuxmint/mintSystem/mint-adjust.py ]] || in_sh /usr/lib/linuxmint/mintSystem/mint-adjust.py

step "unlocking: the initramfs modules, 61_live-installer.cfg, sysfs.d/local.conf"
for m in $LUKS_MODULES; do in_sh "echo $m >> /etc/initramfs-tools/modules" || die "/etc/initramfs-tools/modules couldn't be written"; done
grep -vE '^\s*(#|$)' "$T/etc/initramfs-tools/modules" | paste -sd ' ' - | sed 's/^/  modules: /'
grub_61_text "$LUKS_UUID" >"$T/etc/default/grub.d/61_live-installer.cfg"
in_sh "echo 'power/disk = shutdown' >> /etc/sysfs.d/local.conf" || die "/etc/sysfs.d/local.conf couldn't be written"

step "the boot loader: grub-install, grub.cfg"
in_sh "grub-install --force $DISK" >"$W/grub-install.log" 2>&1 || { sed 's/^/    /' "$W/grub-install.log" >&2; die "grub-install failed"; }
sed 's/^/    /' "$W/grub-install.log"
in_sh "apt-get remove --purge --yes --force-yes memtest86+" >/dev/null 2>&1 || true
in_sh update-grub >/dev/null 2>&1 || echo "update-grub exited $? (the installer goes on)"
# do_configure_grub (grub-mkconfig twice, the second's output kept as the
# log), then do_check_grub (adjust-grub-title, an "LMDE" entry) up to
# five more times.
configure_grub() { in_sh "grub-mkconfig -o /boot/grub/grub.cfg" >/dev/null 2>&1; in_sh "grub-mkconfig -o /boot/grub/grub.cfg" >"$W/grub-output.log" 2>&1; }
check_grub() { [[ -f $T/boot/grub/grub.cfg ]] && { in_sh "$ADJUST_TITLE"; grub_has_entry "$T/boot/grub/grub.cfg"; }; }
configure_grub || true
tries=0
until check_grub; do
    configure_grub || true
    tries=$((tries + 1))
    (( tries < 5 )) || die "/boot/grub/grub.cfg has no LMDE entry after $tries more grub-mkconfig runs"
done
! grep -q '^[[:space:]]*menuentry .*(on /dev/' "$T/boot/grub/grub.cfg" || die "/boot/grub/grub.cfg lists another disk's system (os-prober ran)"
efi=$T/boot/efi/EFI/$EFI_ID
for f in shimx64.efi grubx64.efi grub.cfg; do [[ -s $efi/$f ]] || die "grub-install put no EFI/$EFI_ID/$f on the ESP"; done
partuuid=$(blkid -s PARTUUID -o value "$ESP")
nvram=$(in_root efibootmgr -v 2>&1 || true)
grep -iF "\\EFI\\$EFI_ID\\shimx64.efi" <<<"$nvram" | grep -qi "$partuuid" ||
    die "grub-install made no NVRAM entry for \\EFI\\$EFI_ID\\shimx64.efi on $ESP ($partuuid)"

step "the initramfs (update-initramfs -t -u -k all)"
in_sh "/usr/sbin/update-initramfs -t -u -k all" >"$W/initramfs.log" 2>&1 || { sed 's/^/    /' "$W/initramfs.log" >&2; die "update-initramfs -t -u -k all failed"; }
sed 's/^/    /' "$W/initramfs.log"
grep -qF "Generating /boot/initrd.img-$kver" "$W/initramfs.log" || die "update-initramfs made no /boot/initrd.img-$kver (a finding: docs/design/lmde.md)"
in_sh "$ADJUST_TITLE" || echo "adjust-grub-title exited $? (the installer goes on)"
# installer.py runs this through os.system() and ignores what it returns; it
# fails: the image has no /var/lib/initramfs-tools.
in_sh "/usr/bin/sha1sum /boot/initrd.img-$kver > /var/lib/initramfs-tools/$kver" || echo "the initrd's sha1sum exited $? (the installer goes on)"
[[ -s $T/boot/initrd.img-$kver ]] || die "no /boot/initrd.img-$kver"
! cmp -s "$LIVE_INITRD" "$T/boot/initrd.img-$kver" || die "/boot/initrd.img-$kver is still the live one (a finding: docs/design/lmde.md)"
initrd_tab=$(in_root sh -c 'd=$(mktemp -d /tmp/bko-initrd.XXXXXX) && unmkinitramfs "$1" "$d" &&
    find "$d" -path "*/cryptroot/crypttab" -exec cat {} +; rc=$?; rm -rf "$d"; exit $rc' sh "/boot/initrd.img-$kver")
sed 's/^/    initramfs: /' <<<"$initrd_tab"
grep -qE "^${LUKS_NAME}[[:space:]]+[^[:space:]]+[[:space:]]+none([[:space:]]|\$)" <<<"$initrd_tab" ||
    die "the initramfs's cryptroot/crypttab has no line for $LUKS_NAME: it couldn't unlock the root (a finding: docs/design/lmde.md)"

step "clean_apt"
in_sh "dpkg --configure -a" >/dev/null || die "dpkg --configure -a failed"
in_sh "sed -i 's/^deb cdrom/#deb cdrom/' /etc/apt/sources.list" 2>/dev/null || true
in_sh "apt-get -y --force-yes autoremove" >"$W/autoremove.log" 2>&1 || echo "apt-get autoremove exited $? (the installer goes on)"
echo "  autoremove: $(grep -c '^Removing ' "$W/autoremove.log" || true) packages"
rm -f "$T/etc/resolv.conf"
mv "$T/etc/resolv.conf.bk" "$T/etc/resolv.conf"
# The installer's steps are done: the chroot's command line is the rescue's.
umount "$T/proc/cmdline"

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
printf '# BackShot1: root by key only (lmde-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
    >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_root ssh-keygen -A >/dev/null || die "ssh-keygen -A failed"
in_root systemctl is-enabled -q ssh.socket 2>/dev/null || in_root systemctl enable ssh >/dev/null 2>&1 || true
in_root systemctl enable avahi-daemon >/dev/null 2>&1 || true

step "tidying the build's own files"
rm -f "$T/usr/sbin/policy-rc.d" "$no_prober"
cmp -s "$SQ/etc/resolv.conf" "$T/etc/resolv.conf" || die "/etc/resolv.conf isn't the image's again"
cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" &&
    cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
# The passphrase in no file of the new system's /etc, /root or /boot (read
# by grep from the key file: never a command line).
leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" 2>/dev/null || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"

step "facts"
lsblk -o NAME,START,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE "$DISK"
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS -R "$T" | grep -vE " (proc|sysfs|tmpfs|efivarfs|devtmpfs|devpts) " | sed "s|^$T|/|; s|^//|/|"
ls -l "$T/root/tester-password" "$T/boot/initrd.img-$kver"
grep -h '' "$T"/etc/default/grub "$T"/etc/default/grub.d/*.cfg | grep -E '^GRUB_' | sed 's/^/  grub: /'
grep -m 3 -E "^\s*(menuentry|linux|initrd)\s" "$T/boot/grub/grub.cfg"
find "$T/boot/efi" -type f | sed "s|^$T||" | sort
in_root efibootmgr -v | grep -Ev '^ +(dp|data):' || true
for u in ssh.socket ssh.service avahi-daemon lightdm NetworkManager; do echo "$u: $(in_root systemctl is-enabled "$u" 2>&1 || true)"; done
in_root dpkg-query -W -f '${db:Status-Abbrev} ${Package} ${Version}\n' 'grub*' 'shim*' 'openssh*' | grep '^ii' | sed 's/^/  /' || true
in_root id "$USERNAME"
echo "root: $(awk -F: '$1 == "root" { print substr($2, 1, 1) }' "$T/etc/shadow") (the password field's first character)"
ssh-keygen -lf "$T/etc/ssh/ssh_host_ed25519_key.pub" 2>/dev/null || cat "$T/etc/ssh/ssh_host_ed25519_key.pub"
df -h "$T" "$T/boot" "$T/boot/efi"

step "unmounting"
sync
# The EXIT trap stays until the end: if a step fails, cleanup() still turns
# the rescue's own swap on again and retries it.
swap_off || die "couldn't turn the installed system's swap $LVSWAP off"
teardown
vg_down || die "couldn't deactivate the VG $VG"
VG_UP=no
cryptsetup close "$LUKS_NAME"
OPENED=no
host_swaps_back
rmdir "$W"
sync
echo BKO-LMDE-INSTALL-OK
trap - EXIT
