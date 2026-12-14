#!/bin/bash
# Install CentOS Stream 10 on a real machine from the BackOtter rescue
# system, with CentOS's own installer: Anaconda, kexec'd from the rescue
# system with a kickstart, for BackShot1 (docs/design/centos.md).  Its QEMU
# rehearsal (centos-bootstrap-qemu.sh) installs and boots it (rehearsal 2,
# 2026-12-12); not run on the A100 yet.  As root, on the rescue:
#
#   centos-bootstrap.sh [--dry-run] [--installer-sshd] [--keep-screen-on CONNECTOR[,CONNECTOR]]
#                       SERIAL ISO KEYS_DIR HOSTNAME
#
#   --dry-run         everything up to the kexec load, then the loaded kernel
#                     unloaded again and nothing booted (BKO-CENTOS-KEXEC-DRY);
#                     an argument, not an environment variable, so sudo can't
#                     drop it
#   --installer-sshd  the installer's own sshd (inst.sshd), root by the first
#                     authorized key: for the QEMU rehearsal only, whose port
#                     is on the host's loopback.  The installer's root has an
#                     EMPTY password (lorax's runtime-postinstall) and its
#                     sshd_config.anaconda lets empty passwords in, so on a
#                     real machine anyone on its network would be root with
#                     the drive mounted: never on the A100
#   --keep-screen-on CONNECTOR[,CONNECTOR]
#                     for a machine whose picture is lost for good once its
#                     monitor sleeps (g3): the kernel's display output
#                     CONNECTOR (HDMI-A-1, as in /sys/class/drm/card*-*)
#                     driven at 1920x1080 whether or not a monitor is
#                     detected, no console blanking, in the installer and on
#                     the new system, and no idle blanking or sleep in GDM
#                     and GNOME.  Name ONLY the connector the monitor is on:
#                     a forced connector counts as a monitor, so with two of
#                     them GNOME spreads over two screens, perhaps with the
#                     login on the one nobody sees
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             rescue system's
#   ISO       CentOS-Stream-10-20261207.0-x86_64-dvd1.iso (CentOS publishes
#             no signature for it: its size and sha256 are pinned here, and
#             the rehearsal checks every RPM on it against the CentOS
#             Official key)
#   KEYS_DIR  BackShot1's keys/ on the backup drive, on the same file system
#             as ISO (the installer reads both from there): authorized_keys
#             (root's login), ssh_host_ed25519_key{,.pub} (the fixed host
#             key) and disk-passphrase, the volumes' one passphrase
#             (printf '%s', no final newline, printable ASCII: the one a
#             person types at Anaconda's "Encrypt my data" and at each boot
#             until bs1-adopt)
#
# How (as alma-bootstrap.sh, whose approach this reuses): the rescue system
# has no kexec-tools and no dnf, but its kernel has kexec_file_load(2), which
# python3's ctypes calls.  So: the ISO's images/pxeboot kernel and initrd,
# the initrd with a cpio appended holding the kickstart, loaded with
# kexec_file_load and booted by reboot(LINUX_REBOOT_CMD_KEXEC).  Anaconda
# then runs as from the DVD: its dracut finds the ISO on the drive
# (inst.stage2=hd:UUID=<drive>:/<path to the ISO>), mounts the drive
# read-only at /run/install/isodir and the ISO at /run/install/repo, and
# installs from the DVD's BaseOS and AppStream with no network.  The disk is
# erased by Anaconda, never by this script.
#
# What Anaconda makes (the kickstart, kickstart_text): what a person gets on
# Anaconda's Installation Destination page with the disk selected, "Encrypt
# my data", Custom, the scheme "Standard Partition", "Click here to create
# them automatically", all of the disk's old partitions deleted: kickstart's
# autopart --type=plain --encrypted --luks-version=luks2 (pykickstart:
# --type=plain is the "Standard Partition" scheme; --encrypted is the
# "Encrypt my data" box).  Anaconda's automatic partitioning (rhel-10's
# pyanaconda/modules/storage/partitioning/automatic/utils.py and
# platform.py; CentOS's profile is rhel.conf's: xfs, "/ (min 1 GiB, max 70
# GiB)", "/home (min 500 MiB, free 50 GiB)", swap) gives, on GPT:
#   the ESP     vfat, 500 MiB growing to 600 MiB, /boot/efi, not encrypted
#   /boot       xfs, 2 GiB, not encrypted (platform partitions never are)
#   /           LUKS2 (blivet: cryptsetup's defaults, argon2id) holding xfs,
#               at most 70 GiB, opened as luks-<UUID>
#   /home       LUKS2 holding xfs, the rest (only when the disk has 50 GiB
#               to spare: MIN_DISK_GIB below)
#   swap        LUKS2 holding swap, RAM-sized
# each LUKS2 volume with the one passphrase, no LVM anywhere (schedule_
# partitions wraps each encrypted request's partition in its own LUKS
# device, "luks-" + the partition's name, and with --type=plain makes no
# implicit LVM).  Partition numbers are blivet's choice: the checks find
# each volume by its mount point.  crypttab "luks-<UUID> UUID=<UUID> none
# discard" for each, the root's with x-initrd.attach (Anaconda's storage
# module) and link-volume-key=@u::%logon:kdump-cryptsetup:vk-<UUID> (the
# kdump addon's `kdumpctl setup-crypttab`) added; blivet types /'s partition
# Linux root (x86-64) and /home's Linux /home, the Discoverable Partitions
# types, so systemd-gpt-auto-generator also opens /home's, as "home", at
# each boot, racing crypttab's unit (rehearsal 2); GRUB2 with BLS entries, shim, \EFI\centos\shimx64.efi
# in NVRAM (centos.conf: efi_dir centos), rd.luks.uuid=luks-<UUID> for the
# volumes the initramfs opens (/ and the swap, resume=), dracut with systemd
# asking for the passphrase through Plymouth.  Software Selection "Server
# with GUI" (the DVD's default environment, graphical-server-environment);
# kdump as Anaconda leaves it; SELinux enforcing; firewalld; the time zone
# Europe/Paris, US keyboard, en_US.UTF-8; root locked; the user "tester"
# (gecos tester), an administrator (wheel), a random password in
# /root/tester-password (mode 600, printed nowhere).
#
# For BackShot1 (%post): root's authorized_keys, PermitRootLogin
# prohibit-password in sshd_config.d/10-backshot1.conf, the fixed host key,
# sshd and avahi-daemon enabled, firewalld's mdns service (so HOSTNAME.local
# answers before bs1-adopt).  The installer runs no sshd unless
# --installer-sshd asks.  Its logs (any holding the passphrase left out) and
# the result go to the drive, next to the ISO, in install-<time>/: RESULT is
# BKO-CENTOS-INSTALL-OK, or FAILED, or FAILED-LEAK when an installer log
# holds the passphrase (Anaconda copies those logs into the new system's
# /var/log/anaconda after %post: do not use that system).  The kickstart (no
# passphrase in it) isn't kept on the new system (inst.nosave=input_ks: as
# a hand install, only /root/anaconda-ks.cfg, which Anaconda writes without
# the passphrase: the automatic partitioning module's setup_kickstart sets
# data.autopart.passphrase = "", "Don't generate sensitive information").
#
# The passphrase: read on the drive by the kickstart's %pre, which writes
# the storage lines (with it) to /tmp in the installer's RAM; never printed,
# logged, copied or put on a command line by this script.  The last
# --erroronfail %post fails the install if the passphrase is in any file of
# the new system's /etc, /root, /boot or /var/log (Anaconda copies its logs
# after %post; the rehearsal checks those on the installed system).
#
# The drive's disk: dracut's anaconda module skips every partition of a disk
# that reads as ISO 9660 as a whole, as the rescue disk mybig512 does (its
# partitions 1 to 3 are the rescue image, a hybrid ISO).  So when the drive's
# disk is one, a udev rule in the appended cpio drops that disk's ID_FS_TYPE
# in the installer's initramfs (by its USB serial).  UNVERIFIED: the rule
# lives in the initramfs only; stage2's udev probes the disk again with the
# stock rules, and anaconda-diskroot's comment (bug 1878784) says blivet
# fails on such a disk when one of its partitions is mounted, as the drive's
# is at /run/install/isodir.  The rehearsal's fake mybig512 copies this
# exactly; the fallbacks are in docs/design/centos.md.
#
# Graphical: "text" (and inst.text) would leave the new system on
# multi-user.target (Anaconda's initialize_default_systemd_target, "If we're
# in text mode, the resulting system should be too unless the kickstart
# specified otherwise"); xconfig --startxonboot is that otherwise, as a hand
# install from the DVD's graphical installer boots to GDM.
#
# Prints BKO-CENTOS-KEXEC, then the machine boots the installer (SSH drops);
# Anaconda reboots into the new system when it's done, whose first boot asks
# for the passphrase (once: systemd-cryptsetup tries the cached passphrase
# on the other volumes).  From the moment the installer's kernel is loaded
# until the hand-over, an exit (an error, Ctrl-C, a dropped SSH session)
# unloads it again, so a later plain reboot of the rescue (systemctl reboot
# kexecs into a loaded kernel) can't start the erase.

set -euo pipefail
USAGE="usage: centos-bootstrap.sh [--dry-run] [--installer-sshd] [--keep-screen-on CONNECTOR[,CONNECTOR]] SERIAL ISO KEYS_DIR HOSTNAME (--keep-screen-on: only the connector the monitor is on; with two, GNOME spreads over both, perhaps with the login on the unseen one)"
ISO_NAME=CentOS-Stream-10-20261207.0-x86_64-dvd1.iso
ISO_SHA256=108b8940f2dd2fb307237b74da3f27e293714c3a1147f41728fad9f6a334640c
ISO_BYTES=10988158976
ISO_VERSION=10
# Anaconda makes /home only when the disk has 50 GiB to spare beside the
# ESP, /boot and swap; a smaller disk would get no /home volume.
MIN_DISK_GIB=64
# What a person picks in the installer's pages.
TZONE=Europe/Paris
LOCALE=en_US.UTF-8
KEYMAP=us
USERNAME=tester
ENVIRONMENT=graphical-server-environment
# In the installer's initramfs (the appended cpio), and in its RAM.
KS_FILE=bko-centos.ks
KS_INCLUDE=/tmp/bko-centos-storage.ks
UDEV_RULE=etc/udev/rules.d/61-bko-centos-drive.rules
W=/run/bko-centos
umask 022

die() { echo "centos-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# --- Rules, as functions (the unit tests run them) -----------------------------------------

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

# cpu_v3 FLAGS: CentOS Stream 10 is built for x86-64-v3 (AVX2 and friends;
# /proc/cpuinfo's abm is LZCNT); prints the first flag FLAGS lacks.
cpu_v3() {
    local f
    for f in avx avx2 bmi1 bmi2 f16c fma abm movbe xsave; do
        [[ " $1 " == *" $f "* ]] || { echo "$f"; return 1; }
    done
}

# ssh_key FILE: the first key of an authorized_keys file, its type and
# base64 only (the installer's sshpw takes one key, in quotes).
ssh_key() {
    local k
    k=$(LC_ALL=C awk '/^(ssh-(ed25519|rsa)|ecdsa-sha2-nistp(256|384|521)|sk-(ssh-ed25519|ecdsa-sha2-nistp256)@openssh\.com) [A-Za-z0-9+\/=]+( |$)/ { print $1 " " $2; exit }' "$1")
    [[ -n $k ]] || die "$1 has no plain key line (no options before the key type)"
    printf '%s\n' "$k"
}

# plain_path PATH: a path the installer's command line and kickstart can
# carry as it is.
plain_path() { [[ $1 =~ ^/[A-Za-z0-9._/+-]*$ && $1 != *..* ]]; }

# check_connectors LIST: --keep-screen-on's value: the kernel's connector
# names, comma-separated, each once (they go on kernel command lines).
check_connectors() {
    local c seen=,
    [[ $1 =~ ^[A-Za-z0-9-]+(,[A-Za-z0-9-]+)*$ ]] || die "--keep-screen-on \"$1\" isn't CONNECTOR[,CONNECTOR] (HDMI-A-1)"
    for c in ${1//,/ }; do
        [[ $c =~ ^(HDMI-A|DP|eDP|DVI-D|DVI-I|VGA)-[1-9][0-9]?$ ]] || die "--keep-screen-on: \"$c\" isn't a connector's name (HDMI-A-1, DP-1: ls /sys/class/drm)"
        [[ $seen != *,$c,* ]] || die "--keep-screen-on names $c twice"
        seen+=$c,
    done
}

# screen_args LIST: the kernel arguments that keep LIST's connectors driven.
# "e" forces a connector on whatever the detection says
# (Documentation/fb/modedb.rst); "D" differs from it only on DVI-I and
# HDMI-B (drm_mode_parse_cmdline_extra in the ISO's kernel).  The mode is
# named because a connector without EDID offers none above 1024x768.
screen_args() {
    local c
    for c in ${1//,/ }; do printf 'video=%s:1920x1080@60e ' "$c"; done
    printf 'consoleblank=0\n'
}

# installer_cmdline DRIVE_UUID ISO_PATH SSHD [CONNECTORS]: the installer's kernel command
# line (ISO_PATH on the drive, from its root): the DVD's own entry's
# (inst.stage2=hd:..., quiet), the drive's file system by UUID and the ISO
# by path, and the kickstart in the initrd; text mode, and no copy of the
# kickstart on the new system; the installer's sshd only when SSHD is 1
# (--installer-sshd: anaconda-sshd.service runs only with inst.sshd on
# x86-64).  No inst.repo: the DNF source is then "the installation image
# mounted by Dracut".  No console=: Anaconda carries the installer's
# console= over to the new system (anaconda.conf's preserved_arguments), and
# the A100's has none.  CONNECTORS: --keep-screen-on's, or nothing.
installer_cmdline() {
    local sshd='' screen=''
    [[ ${3:-0} != 1 ]] || sshd=' inst.sshd'
    [[ -z ${4:-} ]] || screen=" $(screen_args "$4")"
    printf 'inst.stage2=hd:UUID=%s:%s inst.ks=file:/%s inst.text%s inst.nosave=input_ks quiet%s\n' "$1" "$2" "$KS_FILE" "$sshd" "$screen"
}

# udev_rule SERIAL_SHORT: the rule that keeps dracut's anaconda module from
# skipping the drive's partitions (dev_is_on_disk_with_iso9660), after
# 60-persistent-storage.rules has probed the disk.
udev_rule() {
    printf '# BackOtter centos-bootstrap.sh: the drive holding the ISO (USB serial %s) is a\n' "$1"
    printf "# hybrid ISO as a whole (the rescue disk); its partitions aren't a CD's.\n"
    printf 'SUBSYSTEM=="block", ENV{DEVTYPE}=="disk", ENV{ID_SERIAL_SHORT}=="%s", ENV{ID_FS_TYPE}=="iso9660", ENV{ID_FS_TYPE}=""\n' "$1"
}

# screen_post: --keep-screen-on's part of the second %post.  GDM's profile
# (/usr/share/dconf/profile/gdm, gdm's own) reads the gdm database, and
# everyone's (/etc/dconf/profile/user) the local one.  idle-delay 0 is
# never; the power plugin dims nothing on mains, but may suspend.
screen_post() {
    cat <<'KS'
# --keep-screen-on: no idle blanking or suspend, at GDM and in GNOME; and
# the arguments that keep the output driven on the new system's command line.
grep -qsx 'system-db:gdm' /etc/dconf/profile/gdm /usr/share/dconf/profile/gdm || die "GDM's dconf profile doesn't read the gdm database"
grep -qx 'system-db:local' /etc/dconf/profile/user || die "dconf's user profile doesn't read the local database"
for db in gdm local; do
    install -d -m 755 "/etc/dconf/db/$db.d"
    cat >"/etc/dconf/db/$db.d/90-backshot1-screen" <<'DCONF'
# BackShot1: the screen stays on (centos-bootstrap.sh --keep-screen-on)
[org/gnome/desktop/session]
idle-delay=uint32 0

[org/gnome/settings-daemon/plugins/power]
sleep-inactive-ac-type='nothing'
DCONF
done
dconf update
for db in gdm local; do test -s "/etc/dconf/db/$db" || die "dconf update made no /etc/dconf/db/$db"; done
restorecon -R /etc/dconf
entry=$(ls /boot/loader/entries/*"$(rpm -q --qf '%{VERSION}-%{RELEASE}.%{ARCH}\n' kernel | tail -n 1)".conf)
for a in @SCREENARGS@; do
    grep '^options[[:space:]]' "$entry" | tr -s '[:space:]' '\n' | grep -xF -- "$a" >/dev/null || die "$entry hasn't $a"
done
echo "bko-centos %post: the screen kept on: $(grep '^options' "$entry")"
KS
}

# kickstart_text SERIAL HOSTNAME KEYS_PATH OUT_PATH SSH_KEY DISK_BYTES SSHD [CONNECTORS]:
# the kickstart (KEYS_PATH and OUT_PATH on the drive, from its root;
# OUT_PATH where the logs and RESULT go; DISK_BYTES the disk's size as this
# script saw it; SSHD 1 for --installer-sshd's sshpw line; CONNECTORS
# --keep-screen-on's, or nothing: then no line of it is there).  The storage
# lines come from %pre (%include), which reads the passphrase on the drive.
kickstart_text() {
    local ks sshpw screen='' screenks='' screenpost=''
    if [[ ${7:-0} == 1 ]]; then
        sshpw='# The installer'"'"'s sshd (--installer-sshd, the rehearsal only): root'"'"'s key.
sshpw --username=root --sshkey "@SSHKEY@"'
    else
        sshpw='# No installer sshd (no inst.sshd): its root has an empty password.'
    fi
    if [[ -n ${8:-} ]]; then
        # bootloader --append: Anaconda carries only the last video= of its
        # own command line over, and no consoleblank=.  It keeps one copy of
        # an argument it gets both ways.
        screen=$(screen_args "$8")
        screenks="bootloader --append=\"$screen\""$'\n'
        screenpost=$(screen_post)$'\n'
    fi
    ks=$(cat <<'KS'
# BackOtter centos-bootstrap.sh: CentOS Stream 10 for BackShot1 (docs/design/centos.md).
# What a person picks in Anaconda: Server with GUI; the disk @SERIAL@, Custom,
# Standard Partition, "Encrypt my data", the partitions created automatically;
# root locked, the administrator @USERNAME@.
text
# Boots to GDM as a hand install does (text mode alone would make it
# multi-user.target).
xconfig --startxonboot
lang @LOCALE@
keyboard --vckeymap=@KEYMAP@ --xlayouts='@KEYMAP@'
timezone @TZONE@ --utc
network --bootproto=dhcp --device=link --onboot=on --activate --hostname=@HOST@
rootpw --lock
user --name=@USERNAME@ --gecos="@USERNAME@" --groups=wheel --lock
@SSHPW@
@SCREENKS@%include @INCLUDE@

%packages
@^@ENVIRONMENT@
# BackShot1's: in the environment already, named so they surely are.
openssh-server
avahi
%end

# The disk by its serial, again, in the installer's own kernel (NVMe names
# can change between boots): one disk, not USB, not the drive's, nothing on
# it mounted, the size this script saw.  Then the storage lines, with the
# passphrase read on the drive: in RAM only.
%pre --interpreter=/bin/bash --erroronfail
set -euo pipefail
exec </dev/null
serial='@SERIAL@'
bytes='@DISK_BYTES@'
drive=/run/install/isodir
key=$drive'@KEYS@/disk-passphrase'
out=@INCLUDE@
die() { echo "bko-centos %pre: $*" >&2; exit 1; }
mountpoint -q "$drive" || die "$drive isn't mounted: dracut found no ISO on the drive"
[[ -s $key ]] || die "no $key on the drive"
src=$(findmnt -nro SOURCE "$drive")
drive_disk=$(lsblk -nslpo NAME,TYPE "$src" | awk '$2 == "disk" { print $1 }' | tail -n 1)
disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$serial" '$2 == "disk" && $3 == s { print $1 }')
[[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] || die "not exactly one disk has serial $serial: ${disks:-none}"
disk=$disks
[[ $(lsblk -dno TRAN "$disk" | tr -d ' ') != usb ]] || die "$disk (serial $serial) is a USB disk"
[[ $disk != "$drive_disk" ]] || die "$disk (serial $serial) holds the drive ($src)"
if lsblk -nro MOUNTPOINTS "$disk" | grep -q .; then die "something on $disk is mounted"; fi
size=$(lsblk -bdno SIZE "$disk" | tr -d ' ')
[[ $size == "$bytes" ]] || die "$disk (serial $serial) is $size bytes, not the $bytes centos-bootstrap.sh saw"
name=${disk#/dev/}
pass=$(python3 -c 'import shlex, sys; print(shlex.quote(open(sys.argv[1]).read()))' "$key")
umask 077
{
    echo "ignoredisk --only-use=$name"
    echo "zerombr"
    echo "clearpart --all --initlabel --disklabel=gpt --drives=$name"
    echo "autopart --type=plain --encrypted --luks-version=luks2 --passphrase=$pass"
} >"$out"
unset pass
echo "bko-centos %pre: the disk is $disk ($serial, $(lsblk -dno SIZE,MODEL "$disk" | tr -s ' ')), the drive $src on $drive_disk"
%end

# BackShot1's files from the drive.
%post --nochroot --interpreter=/bin/bash --erroronfail
set -euo pipefail
keys=/run/install/isodir'@KEYS@'
sys=${ANA_INSTALL_PATH:-/mnt/sysroot}
install -d -m 700 "$sys/root/.ssh"
install -m 600 "$keys/authorized_keys" "$sys/root/.ssh/authorized_keys"
rm -f "$sys"/etc/ssh/ssh_host_*
install -m 600 "$keys/ssh_host_ed25519_key" "$sys/etc/ssh/ssh_host_ed25519_key"
install -m 644 "$keys/ssh_host_ed25519_key.pub" "$sys/etc/ssh/ssh_host_ed25519_key.pub"
echo "bko-centos %post: root's authorized_keys and the fixed host key in place"
%end

%post --interpreter=/bin/bash --erroronfail
set -euo pipefail
die() { echo "bko-centos %post: $*" >&2; exit 1; }
# tester's password: random, in /root/tester-password only.
umask 077
pw=$(head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20)
printf '%s\n' "$pw" >/root/tester-password
printf '%s:%s\n' '@USERNAME@' "$pw" | chpasswd
unset pw
umask 022
# The fixed host key stays 600 root:root (sshd takes that whatever the
# ssh_keys group does); sshd-keygen@ makes the other types at the first boot.
install -d -m 755 /etc/ssh/sshd_config.d
printf '# BackShot1: root by key only (centos-bootstrap.sh)\nPermitRootLogin prohibit-password\n' >/etc/ssh/sshd_config.d/10-backshot1.conf
# The files this kickstart wrote, labelled as the policy has them.
restorecon -R /root/.ssh /root/tester-password /etc/ssh
firewall-offline-cmd --add-service=mdns >/dev/null
systemctl enable sshd.service avahi-daemon.service
@SCREENPOST@# What Anaconda made, as BackShot1 needs it: three LUKS volumes (/, /home,
# swap), each in crypttab; no LVM.
grep -qx 'SELINUX=enforcing' /etc/selinux/config || die "SELinux isn't enforcing in /etc/selinux/config"
test "$(grep -cv '^#' /etc/crypttab)" = 3 || die "crypttab hasn't three lines (/, /home and swap)"
bad=$(grep -v '^#' /etc/crypttab | grep -cvE '^luks-([0-9a-f-]{36}) UUID=\1 none( |$)' || true)
test "$bad" = 0 || die "a crypttab line isn't luks-UUID UUID=UUID none"
for m in / /home swap; do
    awk -v m="$m" '$1 !~ /^#/ && ($2 == m || (m == "swap" && $3 == "swap")) { f = 1 } END { exit !f }' /etc/fstab || die "fstab has no $m"
done
! grep -E '^/dev/mapper/' /etc/fstab | grep -qv '^/dev/mapper/luks-' || die "fstab names an LVM volume: the layout isn't plain partitions"
! lsblk -nro TYPE | grep -qx lvm || die "there's an LVM volume: the layout isn't plain partitions"
# xconfig --startxonboot: Anaconda set the default target before %post.
test "$(systemctl get-default 2>/dev/null)" = graphical.target || die "the default target isn't graphical.target"
kver=$(rpm -q --qf '%{VERSION}-%{RELEASE}.%{ARCH}\n' kernel | tail -n 1)
test -s "/boot/initramfs-$kver.img" || die "no /boot/initramfs-$kver.img"
mods=$(lsinitrd -m "/boot/initramfs-$kver.img")
for m in systemd crypt; do grep -qx "$m" <<<"$mods" || die "the initramfs has no dracut module $m"; done
! grep -qx lvm <<<"$mods" || echo "bko-centos %post: (the initramfs has dracut's lvm module, with no LVM to open)"
lsinitrd -f etc/crypttab "/boot/initramfs-$kver.img" | grep -q '^luks-' || die "the initramfs has no crypttab"
ls /boot/loader/entries/*.conf >/dev/null || die "no BLS entries in /boot/loader/entries"
grep -q 'rd.luks.uuid=luks-' /boot/loader/entries/*"$kver".conf /etc/kernel/cmdline 2>/dev/null ||
    grep -q 'rd.luks.uuid=luks-' /etc/default/grub || die "no rd.luks.uuid= on the kernel's command line"
for f in /boot/efi/EFI/centos/shimx64.efi /boot/efi/EFI/centos/grubx64.efi /boot/efi/EFI/centos/grub.cfg /boot/efi/EFI/BOOT/BOOTX64.EFI; do
    test -s "$f" || die "no $f"
done
efibootmgr 2>/dev/null | grep -i 'centos' || echo "bko-centos %post: (efibootmgr shows no CentOS entry from in here)"
test ! -e /root/original-ks.cfg || die "/root/original-ks.cfg is there"
id -nG '@USERNAME@' | tr ' ' '\n' | grep -qx wheel || die "@USERNAME@ isn't in wheel"
echo "bko-centos %post: $(grep -v '^#' /etc/crypttab | wc -l) crypttab lines; kernel $kver; BKO-CENTOS-POST-OK"
%end

# The passphrase in no file of the new system (anaconda-ks.cfg is written
# before %post; Anaconda copies its logs after, so the rehearsal checks
# /var/log/anaconda on the installed system).  The include goes from RAM.
%post --nochroot --interpreter=/bin/bash --erroronfail
set -euo pipefail
key=/run/install/isodir'@KEYS@/disk-passphrase'
sys=${ANA_INSTALL_PATH:-/mnt/sysroot}
leaks=$(grep -rlaF -f "$key" "$sys/etc" "$sys/root" "$sys/boot" "$sys/var/log" "$sys/tmp" 2>/dev/null || true)
[[ -z $leaks ]] || { echo "bko-centos %post: the passphrase is in: $leaks" >&2; exit 1; }
rm -f @INCLUDE@
echo "bko-centos %post: the passphrase is in no file of /etc, /root, /boot, /var/log or /tmp; BKO-CENTOS-NOLEAK-OK"
%end

# The logs and the result to the drive (read-only until now); a log that
# holds the passphrase stays behind, and makes RESULT FAILED-LEAK: Anaconda
# copies the installer's logs into the new system's /var/log/anaconda after
# this, where the --erroronfail check above can't see them.  The %post
# scripts' logs: the installer's /tmp for --nochroot ones, the new system's
# /tmp for the other (Anaconda makes a script and its .log under its root's
# /tmp).
%post --nochroot --interpreter=/bin/bash
d=/run/install/isodir
sys=${ANA_INSTALL_PATH:-/mnt/sysroot}
out=$d'@OUT@'
key=$d'@KEYS@/disk-passphrase'
mount -o remount,rw "$d" || { echo "bko-centos: the drive won't remount read-write: no logs on it"; exit 0; }
mkdir -p "$out"
for f in /tmp/*.log /tmp/syslog "$sys"/tmp/ks-script-*.log; do
    [[ -f $f ]] || continue
    if grep -qaF -f "$key" "$f"; then echo "${f##*/}: the passphrase is in it, not copied" >>"$out/SKIPPED"; continue; fi
    cp "$f" "$out/"
done
lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,MOUNTPOINTS >"$out/lsblk.txt" 2>&1
if [[ -s $out/SKIPPED ]]; then
    echo "FAILED-LEAK: the passphrase is in an installer log (SKIPPED), which Anaconda copies to the new system's /var/log/anaconda" >"$out/RESULT"
elif cat /tmp/ks-script-*.log "$sys"/tmp/ks-script-*.log 2>/dev/null | grep -q BKO-CENTOS-POST-OK &&
   grep -q BKO-CENTOS-NOLEAK-OK /tmp/ks-script-*.log 2>/dev/null; then
    echo BKO-CENTOS-INSTALL-OK >"$out/RESULT"
else
    echo FAILED >"$out/RESULT"
fi
sync
mount -o remount,ro "$d"
%end

%onerror --interpreter=/bin/bash
d=/run/install/isodir
sys=${ANA_INSTALL_PATH:-/mnt/sysroot}
out=$d'@OUT@'
key=$d'@KEYS@/disk-passphrase'
mount -o remount,rw "$d" 2>/dev/null || exit 0
mkdir -p "$out"
for f in /tmp/*.log /tmp/syslog "$sys"/tmp/ks-script-*.log; do
    [[ -f $f ]] || continue
    if grep -qaF -f "$key" "$f"; then echo "${f##*/}: the passphrase is in it, not copied" >>"$out/SKIPPED"; continue; fi
    cp "$f" "$out/"
done
echo FAILED >"$out/RESULT"
sync
mount -o remount,ro "$d"
%end

reboot
KS
)
    ks=${ks//@SCREENKS@/"$screenks"}
    ks=${ks//@SCREENPOST@/"$screenpost"}
    ks=${ks//@SCREENARGS@/"$screen"}
    ks=${ks//@SERIAL@/$1}
    ks=${ks//@HOST@/$2}
    ks=${ks//@KEYS@/$3}
    ks=${ks//@OUT@/$4}
    ks=${ks//@DISK_BYTES@/$6}
    ks=${ks//@INCLUDE@/$KS_INCLUDE}
    ks=${ks//@USERNAME@/$USERNAME}
    ks=${ks//@LOCALE@/$LOCALE}
    ks=${ks//@KEYMAP@/$KEYMAP}
    ks=${ks//@TZONE@/$TZONE}
    ks=${ks//@ENVIRONMENT@/$ENVIRONMENT}
    ks=${ks//@SSHPW@/"$sshpw"}
    ks=${ks//@SSHKEY@/$5}
    printf '%s\n' "$ks"
}

# initrd_append INITRD FILE NAME [FILE NAME]...: a newc cpio of each FILE as
# NAME (mode 600 for the kickstart, 644 else, owned by root, with its
# directories), appended to INITRD after zeros to a 4-byte boundary: the
# kernel unpacks the archives one after the other, later files on top.
initrd_append() {
    python3 - "$@" <<'PY'
import os, sys
out, pairs = sys.argv[1], sys.argv[2:]
def entry(name, mode, data=b""):
    name = name.encode() + b"\0"
    h = b"070701" + b"".join(b"%08X" % v for v in (0, mode, 0, 0, 1, 0, len(data), 0, 0, 0, 0, len(name), 0))
    pad = lambda n: b"\0" * (-n % 4)
    return h + name + pad(110 + len(name)) + data + pad(len(data))
arc, dirs = b"", set()
for f, name in zip(pairs[::2], pairs[1::2]):
    parts = name.split("/")
    for i in range(1, len(parts)):
        d = "/".join(parts[:i])
        if d not in dirs:
            dirs.add(d)
            arc += entry(d, 0o40755)
    with open(f, "rb") as fh:
        arc += entry(name, 0o100600 if name.endswith(".ks") else 0o100644, fh.read())
arc += entry("TRAILER!!!", 0)
with open(out, "ab") as fh:
    fh.write(b"\0" * (-fh.tell() % 4) + arc + b"\0" * (-len(arc) % 512))
PY
}

# kexec ACTION [KERNEL INITRD CMDLINE]: kexec_file_load(2) (x86-64's syscall
# 320) with KERNEL, INITRD and CMDLINE (load), or with KEXEC_FILE_UNLOAD
# (unload); or reboot(2) into the loaded kernel (exec).
kexec() {
    python3 - "$@" <<'PY'
import ctypes, os, sys
libc = ctypes.CDLL(None, use_errno=True)
what = sys.argv[1]
if what == "exec":
    os.sync()
    libc.reboot(ctypes.c_int(0x45584543))     # LINUX_REBOOT_CMD_KEXEC
    sys.exit("reboot(LINUX_REBOOT_CMD_KEXEC): " + os.strerror(ctypes.get_errno()))
if what == "unload":
    r = libc.syscall(ctypes.c_long(320), ctypes.c_int(-1), ctypes.c_int(-1), ctypes.c_ulong(0), None, ctypes.c_ulong(1))
else:
    k, i = os.open(sys.argv[2], os.O_RDONLY), os.open(sys.argv[3], os.O_RDONLY)
    cmd = sys.argv[4].encode() + b"\0"
    r = libc.syscall(ctypes.c_long(320), ctypes.c_int(k), ctypes.c_int(i), ctypes.c_ulong(len(cmd)), ctypes.c_char_p(cmd), ctypes.c_ulong(0))
if r != 0:
    sys.exit("kexec_file_load (%s): %s" % (what, os.strerror(ctypes.get_errno())))
PY
}

# --- Arguments --------------------------------------------------------------------------
DRY=0 SSHD=0 SCREEN=
while [[ ${1:-} == --* ]]; do
    case $1 in
    --dry-run) DRY=1 ;;
    --installer-sshd) SSHD=1 ;;
    --keep-screen-on)
        [[ -z $SCREEN ]] || die "--keep-screen-on twice: one list, please"
        [[ $# -ge 2 ]] || die "$USAGE"
        check_connectors "$2"
        SCREEN=$2
        shift
        ;;
    *) die "$1? $USAGE" ;;
    esac
    shift
done
[[ $# -eq 4 ]] || die "$USAGE"
# The old dry-run switch: sudo's env_reset drops it silently, so it's refused.
[[ -z ${CENTOS_NO_EXEC+x} ]] || die "CENTOS_NO_EXEC is gone: --dry-run, please (sudo would drop the variable)"
SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
[[ $EUID -eq 0 ]] || die "run it as root"
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
[[ $(uname -m) == x86_64 ]] || die "this is $(uname -m): kexec_file_load is syscall 320 on x86-64 only"
if ! missing=$(cpu_v3 "$(awk -F': ' '$1 ~ /^flags/ { print $2; exit }' /proc/cpuinfo)"); then
    die "this CPU has no $missing: CentOS Stream 10 needs x86-64-v3"
fi
[[ -s $ISO ]] || die "no $ISO"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
check_passphrase "$KEYS/disk-passphrase"
SSHKEY=$(ssh_key "$KEYS/authorized_keys")
for t in lsblk findmnt blkid blockdev udevadm sha256sum python3 mount umount; do
    command -v $t >/dev/null || die "this system has no $t"
done

# --- The disk, by serial and nothing else -------------------------------------------------
holder() { lsblk -snlpo NAME,TYPE "$1" 2>/dev/null | awk '$2 == "disk" { print $1 }' | tail -n 1; }
disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$SERIAL" '$2 == "disk" && $3 == s { print $1 }')
[[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] || die "not exactly one disk has serial $SERIAL (found: $(paste -sd ' ' - <<<"${disks:-none}"))"
DISK=$disks
[[ $(lsblk -dno TRAN "$DISK" | tr -d ' ') != usb ]] || die "$DISK (serial $SERIAL) is a USB disk"
for p in "$ISO" "$KEYS"; do
    [[ $(holder "$(findmnt -nro SOURCE --target "$p")") != "$DISK" ]] || die "$p is on $DISK"
done
if src=$(findmnt -nro SOURCE /cdrom 2>/dev/null) && [[ -n $src ]]; then
    [[ $(holder "$src") != "$DISK" ]] || die "the rescue system is on $DISK"
fi
if lsblk -nro MOUNTPOINTS "$DISK" | grep -q .; then die "something on $DISK is mounted"; fi
DISK_BYTES=$(blockdev --getsize64 "$DISK")
(( DISK_BYTES >= MIN_DISK_GIB * 1073741824 )) ||
    die "$DISK is $((DISK_BYTES / 1073741824)) GiB: Anaconda would make no /home on less than $MIN_DISK_GIB GiB"

# --- The drive: the ISO and the keys, one file system the installer mounts --------------
read -r DRIVE_MNT DRIVE_SRC DRIVE_FS < <(findmnt -nro TARGET,SOURCE,FSTYPE --target "$ISO")
[[ $(findmnt -nro TARGET --target "$KEYS") == "$DRIVE_MNT" ]] || die "$ISO and $KEYS aren't on one file system (the installer reads both from the drive)"
case $DRIVE_FS in xfs | ext4 | ext3 | vfat) ;; *) die "the drive's file system is $DRIVE_FS: xfs, ext4 or vfat, please" ;; esac
DRIVE_UUID=$(blkid -s UUID -o value "$DRIVE_SRC")
[[ $DRIVE_UUID =~ ^[A-Za-z0-9-]+$ ]] || die "$DRIVE_SRC has no UUID the installer could find it by"
DRIVE_DISK=$(holder "$DRIVE_SRC")
rel() { local r; r=$(realpath "$1"); r=${r#"$DRIVE_MNT"}; [[ $DRIVE_MNT == / ]] && r=$(realpath "$1"); printf '%s\n' "$r"; }
ISO_PATH=$(rel "$ISO") KEYS_PATH=$(rel "$KEYS")
OUT_PATH=$(dirname "$ISO_PATH")/install-$(date +%Y%m%d-%H%M%S)
OUT_PATH=${OUT_PATH#/}; OUT_PATH=/$OUT_PATH
for p in "$ISO_PATH" "$KEYS_PATH" "$OUT_PATH"; do plain_path "$p" || die "\"$p\" (on the drive) has characters the installer's command line can't carry"; done
DRIVE_SERIAL=""
if [[ $(blkid -p -s TYPE -o value "$DRIVE_DISK" 2>/dev/null) == iso9660 ]]; then
    DRIVE_SERIAL=$(udevadm info -q property -n "$DRIVE_DISK" | sed -n 's/^ID_SERIAL_SHORT=//p')
    [[ $DRIVE_SERIAL =~ ^[A-Za-z0-9._-]+$ ]] ||
        die "$DRIVE_DISK reads as ISO 9660 as a whole (dracut would skip its partitions) and has no USB serial to name it by"
fi
echo "the disk: $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' ')), to be ERASED by the installer"
echo "the drive: $DRIVE_SRC ($DRIVE_FS, UUID $DRIVE_UUID) on $DRIVE_DISK${DRIVE_SERIAL:+, a hybrid ISO as a whole (serial $DRIVE_SERIAL)}"

step "checking $(basename "$ISO")"
[[ $(stat -c %s "$ISO") == "$ISO_BYTES" ]] || die "$ISO is $(stat -c %s "$ISO") bytes, not $ISO_BYTES ($ISO_NAME)"
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256 ($ISO_NAME)"

# --- The installer: its kernel and initrd, the kickstart appended ---------------------------
cleanup() {
    set +e
    if findmnt -rn "$W/iso" >/dev/null; then umount "$W/iso"; fi
    if findmnt -rn "$W" >/dev/null; then umount "$W"; fi
    rmdir "$W" 2>/dev/null
}
# undo: on any exit before the hand-over (an error, Ctrl-C, a dropped SSH
# session): the installer's kernel unloaded first (once loaded, a plain
# reboot of the rescue would boot it and erase the disk), then the drive
# read-write again, then the work dir gone.
LOADED=0 RO=0
undo() {
    set +e
    trap '' PIPE HUP INT TERM
    if ((LOADED)); then
        if kexec unload; then
            echo "centos-bootstrap: the installer's kernel unloaded again; $DISK is as it was" >&2
        else
            echo "centos-bootstrap: COULDN'T UNLOAD the installer's kernel: a reboot now would boot it and ERASE $DISK; power the machine off instead" >&2
        fi
    fi
    if ((RO)); then mount -o remount,rw "$DRIVE_MNT"; fi
    cleanup
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap undo EXIT
trap 'exit 130' INT TERM HUP
mkdir -m 700 "$W"
mount -t tmpfs -o size=1G,mode=0700 bko-centos "$W"
mkdir "$W/iso"
mount -o loop,ro "$ISO" "$W/iso"
TI=$W/iso/.treeinfo
[[ -f $TI && -s $W/iso/images/pxeboot/vmlinuz && -s $W/iso/images/pxeboot/initrd.img && -s $W/iso/images/install.img ]] ||
    die "$ISO has no .treeinfo, images/pxeboot/vmlinuz, images/pxeboot/initrd.img or images/install.img"
treeinfo() { awk -F' = ' -v s="[$1]" -v k="$2" '/^\[/ { in_s = ($0 == s) } in_s && $1 == k { print $2; exit }' "$TI"; }
[[ $(treeinfo release name) == "CentOS Stream" && $(treeinfo release version) == "$ISO_VERSION" && $(treeinfo general arch) == x86_64 ]] ||
    die "the ISO's .treeinfo says $(treeinfo release name) $(treeinfo release version) $(treeinfo general arch), not CentOS Stream $ISO_VERSION x86_64"
echo "image: $(treeinfo release name) $(treeinfo release version) $(treeinfo general arch), $(treeinfo general timestamp)"
cp "$W/iso/images/pxeboot/vmlinuz" "$W/vmlinuz"
cp "$W/iso/images/pxeboot/initrd.img" "$W/initrd.img"
umount "$W/iso"
(umask 077; kickstart_text "$SERIAL" "$HOST" "$KEYS_PATH" "$OUT_PATH" "$SSHKEY" "$DISK_BYTES" "$SSHD" "$SCREEN" >"$W/$KS_FILE")
! grep -q '@[A-Z_]*@' "$W/$KS_FILE" || die "a placeholder is left in the kickstart"
! grep -qaF -f "$KEYS/disk-passphrase" "$W/$KS_FILE" || die "the passphrase is in the kickstart"
pairs=("$W/$KS_FILE" "$KS_FILE")
if [[ -n $DRIVE_SERIAL ]]; then
    mkdir -p "$W/rule"
    udev_rule "$DRIVE_SERIAL" >"$W/rule/drive.rules"
    pairs+=("$W/rule/drive.rules" "$UDEV_RULE")
fi
initrd_append "$W/initrd.img" "${pairs[@]}"
CMDLINE=$(installer_cmdline "$DRIVE_UUID" "$ISO_PATH" "$SSHD" "$SCREEN")
echo "the installer's command line: $CMDLINE"
if [[ -n $SCREEN ]]; then
    echo "the screen: $SCREEN kept on, also on the new system ($(screen_args "$SCREEN"))"
    for c in ${SCREEN//,/ }; do
        compgen -G "/sys/class/drm/card*-$c" >/dev/null || echo "WARNING: this system has no connector $c (/sys/class/drm): the kernel would ignore it"
    done
    [[ $SCREEN != *,* ]] || echo "WARNING: more than one connector: GNOME spreads over all of them, perhaps with the login on an unseen one"
fi
echo "the kickstart's storage (from %pre): ignoredisk --only-use=<serial $SERIAL's disk>, clearpart --all, autopart --type=plain --encrypted --luks-version=luks2"

ld=/sys/kernel/security/lockdown
[[ ! -r $ld ]] || grep -q '\[none\]' "$ld" || die "the kernel is locked down ($(cat "$ld")): Secure Boot is on? kexec_file_load would take only signed kernels it trusts"
[[ $(cat /proc/sys/kernel/kexec_load_disabled 2>/dev/null || echo 0) == 0 ]] || die "kexec is disabled (kernel.kexec_load_disabled)"
# The slow part (the drive's flush) and the drive read-only (the kexec skips
# the shutdown; the installer mounts it) before the load, not after it.
step "flushing the drive"
sync
RO=1
mount -o remount,ro "$DRIVE_MNT" 2>/dev/null || { RO=0; echo "(the drive at $DRIVE_MNT stays read-write: something has a file open for writing)"; }

step "loading the installer's kernel (kexec_file_load)"
LOADED=1
kexec load "$W/vmlinuz" "$W/initrd.img" "$CMDLINE" || die "the kernel didn't take the installer's kernel"
[[ $(cat /sys/kernel/kexec_loaded 2>/dev/null) == 1 ]] || die "/sys/kernel/kexec_loaded isn't 1 after loading"
if ((DRY)); then
    kexec unload || die "couldn't unload it again"
    LOADED=0
    [[ $(cat /sys/kernel/kexec_loaded 2>/dev/null) == 0 ]] || die "/sys/kernel/kexec_loaded isn't 0 after unloading"
    echo "--dry-run: unloaded again; nothing was booted and $DISK is as it was"
    echo BKO-CENTOS-KEXEC-DRY
    exit 0      # undo: the drive read-write again, the work dir gone
fi

step "booting the installer: Anaconda installs onto $DISK and reboots into CentOS Stream (logs: the drive's ${OUT_PATH#/}/)"
echo BKO-CENTOS-KEXEC
# A moment for this output to reach the caller over SSH; if the reboot into
# it fails, the child unloads it.  From here the child owns the loaded
# kernel and the drive stays read-only.
setsid bash -c "sleep 3; $(declare -f kexec); kexec exec || kexec unload" </dev/null >/dev/null 2>&1 &
LOADED=0 RO=0
exit 0
