#!/bin/bash
# Install AlmaLinux 10.3 on a real machine from the BackOtter rescue system,
# with AlmaLinux's own installer: Anaconda, kexec'd from the rescue system
# with a kickstart, for BackShot1 (docs/design/alma.md).  As root, on the
# rescue:
#
#   alma-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             rescue system's
#   ISO       AlmaLinux-10.3-x86_64-dvd.iso (its CHECKSUM's signature
#             already checked with gpgv against AlmaLinux OS 10's key, on
#             the build hosts); its sha256 is checked here
#   KEYS_DIR  BackShot1's keys/ on the backup drive, on the same file system
#             as ISO (the installer reads both from there): authorized_keys
#             (root's login), ssh_host_ed25519_key{,.pub} (the fixed host
#             key) and disk-passphrase, the volume's passphrase (printf '%s',
#             no final newline, printable ASCII: the one a person types at
#             Anaconda's "Encrypt my data" and at each boot until bs1-adopt)
#
# Why kexec: the rescue system has no kexec-tools and no dnf, but its kernel
# has kexec_file_load(2), which python3's ctypes calls; a one-time EFI entry
# would need a boot loader of the ISO's somewhere the firmware can read, and
# only the disk being erased is free.  So: the ISO's images/pxeboot kernel
# and initrd, the initrd with a cpio appended holding the kickstart, loaded
# with kexec_file_load and booted by reboot(LINUX_REBOOT_CMD_KEXEC).  Anaconda
# then runs as from the DVD: its dracut finds the ISO on the drive
# (inst.stage2=hd:UUID=<drive>:/<path to the ISO>), mounts it as
# /run/install/repo, and installs from the DVD's BaseOS and AppStream with no
# network.  The disk is erased by Anaconda, never by this script.
#
# What Anaconda makes (the kickstart, kickstart_text): what a person gets on
# Anaconda's Installation Destination page with the disk selected, "Encrypt
# my data", Custom, LVM, "Click here to create them automatically" (the same
# automatic partitioning, AlmaLinux's profile: rhel.conf's
# default_partitioning, xfs), all of the disk's old partitions deleted:
#   p1  EFI System Partition, vfat, 600 MiB, /boot/efi
#   p2  xfs, 2 GiB, /boot, not encrypted
#   p3  LUKS2 (cryptsetup's defaults through blivet: argon2id), opened as
#       luks-<UUID>, holding the LVM PV of VG almalinux_HOSTNAME (autopart
#       names it after the product and the host name): root (xfs, /, at
#       most 70 GiB), home (xfs, /home, the rest; only when the VG has 50 GiB
#       to spare) and swap (RAM-sized)
# crypttab "luks-<UUID> UUID=<UUID> none discard,x-initrd.attach,
# link-volume-key=..." (the last for kdump); GRUB2 with BLS entries, shim,
# \EFI\almalinux\shimx64.efi in NVRAM, the kernel's command line with
# rd.luks.uuid=luks-<UUID>, rd.lvm.lv= for root and swap and resume=UUID=
# (the swap's), dracut (with systemd) asking for
# the passphrase through Plymouth; Software Selection "Workstation" (GNOME,
# graphical.target); kdump as Anaconda leaves it; SELinux enforcing; the
# time zone Europe/Paris, US keyboard, en_US.UTF-8; root locked; the user
# "tester" (gecos tester), an administrator (wheel), a random password in
# /root/tester-password (mode 600, printed nowhere).
#
# For BackShot1 (%post): root's authorized_keys, PermitRootLogin
# prohibit-password in sshd_config.d/10-backshot1.conf, the fixed host key,
# sshd and avahi-daemon enabled, and firewalld's mdns service (so HOSTNAME.local
# answers before bs1-adopt, which allows it too).  The installer's logs and
# the result (BKO-ALMA-INSTALL-OK or FAILED) go to the drive, next to the
# ISO, in install-<time>/.  The kickstart (no passphrase in it) isn't
# kept on the new system (inst.nosave=input_ks: as a hand install, only
# /root/anaconda-ks.cfg, which Anaconda writes without passphrases).
#
# The installer's sshd (inst.sshd) is off: AlmaLinux's install image
# (lorax's runtime-postinstall) gives root an empty password and adds
# "install", UID 0, with an empty password too, and its sshd_config.anaconda
# has PermitEmptyPasswords yes; sshpw --sshkey locks root ("*") but not
# "install".  So nothing on the machine's network can log into the
# installer.  ALMA_INSTALLER_SSHD=1 (the QEMU rehearsal only, refused on
# bare metal: systemd-detect-virt) turns it on, root by the first authorized
# key, to fetch the installer's logs on a timeout.
#
# Text mode (inst.text, "text") would make Anaconda set multi-user.target as
# the default target (startup_utils.set_default_target: text mode and no
# target from the kickstart); "xconfig --startxonboot" sets graphical.target,
# as a graphical install of Workstation does (gdm at boot).
#
# The passphrase: read on the drive by the kickstart's %pre, which writes the
# storage lines (with it) to /tmp in the installer's RAM; never printed,
# logged, copied or put on a command line by this script.
#
# The drive's disk: dracut's anaconda module skips every partition of a disk
# that reads as ISO 9660 as a whole, as the rescue disk mybig512 does (its
# partitions 1 to 3 are the rescue image, a hybrid ISO).  So when the drive's
# disk is one, a udev rule in the appended cpio drops that disk's ID_FS_TYPE
# in the installer's initramfs (by its USB serial); nothing else changes.
#
# Prints BKO-ALMA-KEXEC, then the machine boots the installer (SSH drops);
# Anaconda reboots into the new system when it's done, whose first boot asks
# for the passphrase.  ALMA_NO_EXEC=1: everything up to the kexec load, then
# the loaded kernel unloaded again and nothing booted (BKO-ALMA-KEXEC-DRY).

set -euo pipefail
USAGE="usage: alma-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_NAME=AlmaLinux-10.3-x86_64-dvd.iso
ISO_SHA256=f74ae9c4a8e7e3e70147534856ea276f71649d16c70b7d3ec80d0905a7b93982
ISO_BYTES=10824908800
ISO_VERSION=10.3
# What a person picks in the installer's pages.
TZONE=Europe/Paris
LOCALE=en_US.UTF-8
KEYMAP=us
USERNAME=tester
ENVIRONMENT=workstation-product-environment
# In the installer's initramfs (the appended cpio).
KS_FILE=bko-alma.ks
UDEV_RULE=etc/udev/rules.d/61-bko-alma-drive.rules
W=/run/bko-alma
umask 022

die() { echo "alma-bootstrap: $*" >&2; exit 1; }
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
    ! LC_ALL=C grep -q '[^ -~]' "$1" || die "$1 has a character that isn't printable ASCII: it must be typeable at the boot prompt"
}

# ssh_key FILE: the first key of an authorized_keys file, its type and
# base64 only (the installer's sshpw takes one key, in quotes).
ssh_key() {
    local k
    k=$(LC_ALL=C awk '/^(ssh-(ed25519|rsa)|ecdsa-sha2-nistp(256|384|521)|sk-(ssh-ed25519|ecdsa-sha2-nistp256)@openssh\.com) [A-Za-z0-9+\/=]+( |$)/ { print $1 " " $2; exit }' "$1")
    [[ -n $k ]] || die "$1 has no plain key line (no options before the key type)"
    printf '%s\n' "$k"
}

# treeinfo FILE SECTION KEY: KEY's value in FILE's [SECTION] (a .treeinfo).
treeinfo() { awk -F' = ' -v s="[$2]" -v k="$3" '/^\[/ { in_s = ($0 == s) } in_s && $1 == k { print $2; exit }' "$1"; }

# check_treeinfo FILE: the DVD's .treeinfo is AlmaLinux's, x86_64, of
# ISO_VERSION's major version.  AlmaLinux's treeinfo carries only the major
# ([release] version = 10, not 10.3); the point release is the pinned sha256's.
check_treeinfo() {
    local name ver arch
    name=$(treeinfo "$1" release name) ver=$(treeinfo "$1" release version) arch=$(treeinfo "$1" general arch)
    [[ $name == AlmaLinux && $ver == "${ISO_VERSION%%.*}" && $arch == x86_64 ]] ||
        die "the ISO's .treeinfo says ${name:-?} ${ver:-?} ${arch:-?}, not AlmaLinux ${ISO_VERSION%%.*} x86_64"
}

# plain_path PATH: a path the installer's command line and kickstart can
# carry as it is.
plain_path() { [[ $1 =~ ^/[A-Za-z0-9._/+-]*$ && $1 != *..* ]]; }

# installer_cmdline DRIVE_UUID ISO_PATH [sshd]: the installer's kernel command line
# (ISO_PATH on the drive, from its root): the DVD's own entry's
# (inst.stage2=hd:..., quiet), the drive's file system by UUID and the ISO
# by path, and the kickstart in the initrd; text mode, no copy of the
# kickstart on the new system; the installer's sshd only with "sshd" (the
# rehearsal).  No inst.repo: the DNF source is then "the installation image
# mounted by Dracut".
installer_cmdline() {
    local sshd=""
    [[ ${3:-} == sshd ]] && sshd=" inst.sshd"
    printf 'inst.stage2=hd:UUID=%s:%s inst.ks=file:/%s inst.text%s inst.nosave=input_ks quiet\n' "$1" "$2" "$KS_FILE" "$sshd"
}

# udev_rule SERIAL_SHORT: the rule that keeps dracut's anaconda module from
# skipping the drive's partitions (dev_is_on_disk_with_iso9660), after
# 60-persistent-storage.rules has probed the disk.
udev_rule() {
    printf '# BackOtter alma-bootstrap.sh: the drive holding the ISO (USB serial %s) is a\n' "$1"
    printf "# hybrid ISO as a whole (the rescue disk); its partitions aren't a CD's.\n"
    printf 'SUBSYSTEM=="block", ENV{DEVTYPE}=="disk", ENV{ID_SERIAL_SHORT}=="%s", ENV{ID_FS_TYPE}=="iso9660", ENV{ID_FS_TYPE}=""\n' "$1"
}

# kickstart_text SERIAL HOSTNAME KEYS_PATH OUT_PATH [SSH_KEY]: the kickstart
# (KEYS_PATH and OUT_PATH on the drive, from its root; OUT_PATH where the
# logs and RESULT go; SSH_KEY root's for the installer's sshd, only with
# ALMA_INSTALLER_SSHD=1, else no sshpw line).  The storage lines come from
# %pre (%include), which reads the passphrase on the drive.
kickstart_text() {
    local ks
    ks=$(cat <<'KS'
# BackOtter alma-bootstrap.sh: AlmaLinux 10.3 for BackShot1 (docs/design/alma.md).
# What a person picks in Anaconda: Workstation; the disk @SERIAL@, Custom,
# LVM, "Encrypt my data", the partitions created automatically; root locked,
# the administrator @USERNAME@.
text
# Text mode would leave the new system at multi-user.target; Workstation's
# installer boots it to gdm.
xconfig --startxonboot
lang @LOCALE@
keyboard --vckeymap=@KEYMAP@ --xlayouts='@KEYMAP@'
timezone @TZONE@ --utc
network --bootproto=dhcp --device=link --onboot=on --activate --hostname=@HOST@
rootpw --lock
user --name=@USERNAME@ --gecos="@USERNAME@" --groups=wheel --lock
@SSHPW@
%include /tmp/bko-alma-storage.ks

%packages
@^@ENVIRONMENT@
# BackShot1's: already in the environment, named so they surely are.
openssh-server
avahi
%end

# The disk by its serial, again, in the installer's own kernel (NVMe names
# can change between boots): one disk, not USB, not the drive's.  Then the
# storage lines, with the passphrase read on the drive: in RAM only.
%pre --interpreter=/bin/bash --erroronfail
set -euo pipefail
exec </dev/null
serial='@SERIAL@'
drive=/run/install/isodir
key=$drive'@KEYS@/disk-passphrase'
out=/tmp/bko-alma-storage.ks
die() { echo "bko-alma %pre: $*" >&2; exit 1; }
mountpoint -q "$drive" || die "$drive isn't mounted: dracut found no ISO on the drive"
[[ -s $key ]] || die "no $key on the drive"
src=$(findmnt -nro SOURCE "$drive")
drive_disk=$(lsblk -nspo NAME,TYPE "$src" | awk '$2 == "disk" { print $1 }' | tail -n 1)
disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$serial" '$2 == "disk" && $3 == s { print $1 }')
[[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] || die "not exactly one disk has serial $serial: ${disks:-none}"
disk=$disks
[[ $(lsblk -dno TRAN "$disk" | tr -d ' ') != usb ]] || die "$disk (serial $serial) is a USB disk"
[[ $disk != "$drive_disk" ]] || die "$disk (serial $serial) holds the drive ($src)"
if lsblk -nro MOUNTPOINTS "$disk" | grep -q .; then die "something on $disk is mounted"; fi
name=${disk#/dev/}
pass=$(python3 -c 'import shlex, sys; print(shlex.quote(open(sys.argv[1]).read()))' "$key")
umask 077
{
    echo "ignoredisk --only-use=$name"
    echo "zerombr"
    echo "clearpart --all --initlabel --drives=$name"
    echo "autopart --type=lvm --encrypted --luks-version=luks2 --passphrase=$pass"
} >"$out"
unset pass
echo "bko-alma %pre: the disk is $disk ($serial, $(lsblk -dno SIZE,MODEL "$disk" | tr -s ' ')), the drive $src on $drive_disk"
%end

# BackShot1's files from the drive.
%post --nochroot --interpreter=/bin/bash --erroronfail
set -euo pipefail
keys=/run/install/isodir'@KEYS@'
sys=/mnt/sysroot
install -d -m 700 "$sys/root/.ssh"
install -m 600 "$keys/authorized_keys" "$sys/root/.ssh/authorized_keys"
rm -f "$sys"/etc/ssh/ssh_host_*
install -m 600 "$keys/ssh_host_ed25519_key" "$sys/etc/ssh/ssh_host_ed25519_key"
install -m 644 "$keys/ssh_host_ed25519_key.pub" "$sys/etc/ssh/ssh_host_ed25519_key.pub"
echo "bko-alma %post: root's authorized_keys and the fixed host key in place"
%end

%post --interpreter=/bin/bash --erroronfail
set -euo pipefail
die() { echo "bko-alma %post: $*" >&2; exit 1; }
# tester's password: random, in /root/tester-password only.
umask 077
pw=$(head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20)
printf '%s\n' "$pw" >/root/tester-password
printf '%s:%s\n' '@USERNAME@' "$pw" | chpasswd
unset pw
umask 022
# The host key as sshd-keygen makes its own (with the ssh_keys group where
# there is one); sshd-keygen@ makes the other types at the first boot.
if getent group ssh_keys >/dev/null; then
    chgrp ssh_keys /etc/ssh/ssh_host_ed25519_key
    chmod 640 /etc/ssh/ssh_host_ed25519_key
fi
install -d -m 755 /etc/ssh/sshd_config.d
printf '# BackShot1: root by key only (alma-bootstrap.sh)\nPermitRootLogin prohibit-password\n' >/etc/ssh/sshd_config.d/10-backshot1.conf
firewall-offline-cmd --add-service=mdns >/dev/null
systemctl enable sshd.service avahi-daemon.service
# What Anaconda made, as BackShot1 needs it.
grep -qx 'SELINUX=enforcing' /etc/selinux/config || die "SELinux isn't enforcing in /etc/selinux/config"
test "$(grep -cv '^#' /etc/crypttab)" = 1 || die "crypttab hasn't one line"
grep -qE '^luks-([0-9a-f-]{36}) UUID=\1 none( |$)' /etc/crypttab || die "crypttab's line isn't luks-UUID UUID=UUID none"
kver=$(rpm -q --qf '%{VERSION}-%{RELEASE}.%{ARCH}\n' kernel | tail -n 1)
test -s "/boot/initramfs-$kver.img" || die "no /boot/initramfs-$kver.img"
mods=$(lsinitrd -m "/boot/initramfs-$kver.img")
for m in systemd crypt lvm; do grep -qx "$m" <<<"$mods" || die "the initramfs has no dracut module $m"; done
lsinitrd -f etc/crypttab "/boot/initramfs-$kver.img" | grep -q '^luks-' || die "the initramfs has no crypttab"
ls /boot/loader/entries/*.conf >/dev/null || die "no BLS entries in /boot/loader/entries"
grep -q 'rd.luks.uuid=luks-' /boot/loader/entries/*"$kver".conf /etc/kernel/cmdline 2>/dev/null ||
    grep -q 'rd.luks.uuid=luks-' /etc/default/grub || die "no rd.luks.uuid= on the kernel's command line"
for f in /boot/efi/EFI/almalinux/shimx64.efi /boot/efi/EFI/almalinux/grubx64.efi /boot/efi/EFI/almalinux/grub.cfg /boot/efi/EFI/BOOT/BOOTX64.EFI; do
    test -s "$f" || die "no $f"
done
efibootmgr 2>/dev/null | grep -i 'almalinux' || echo "bko-alma %post: (efibootmgr shows no AlmaLinux entry from in here)"
test ! -e /root/original-ks.cfg || die "/root/original-ks.cfg is there"
test "$(basename "$(readlink /etc/systemd/system/default.target)")" = graphical.target || die "the default target isn't graphical.target"
id -nG '@USERNAME@' | tr ' ' '\n' | grep -qx wheel || die "@USERNAME@ isn't in wheel"
echo "bko-alma %post: $(grep -v '^#' /etc/crypttab); kernel $kver; BKO-ALMA-POST-OK"
%end

# The logs and the result to the drive (read-only until now).
%post --nochroot --interpreter=/bin/bash
d=/run/install/isodir
out=$d'@OUT@'
mount -o remount,rw "$d" || { echo "bko-alma: the drive won't remount read-write: no logs on it"; exit 0; }
mkdir -p "$out"
cp /tmp/anaconda.log /tmp/storage.log /tmp/packaging.log /tmp/program.log /tmp/dnf.librepo.log /tmp/ks-script-*.log "$out/" 2>/dev/null
lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,MOUNTPOINTS >"$out/lsblk.txt" 2>&1
if grep -q BKO-ALMA-POST-OK /tmp/ks-script-*.log 2>/dev/null; then echo BKO-ALMA-INSTALL-OK >"$out/RESULT"; else echo FAILED >"$out/RESULT"; fi
sync
mount -o remount,ro "$d"
%end

%onerror --interpreter=/bin/bash
d=/run/install/isodir
out=$d'@OUT@'
mount -o remount,rw "$d" 2>/dev/null || exit 0
mkdir -p "$out"
cp /tmp/anaconda.log /tmp/storage.log /tmp/packaging.log /tmp/program.log /tmp/ks-script-*.log "$out/" 2>/dev/null
echo FAILED >"$out/RESULT"
sync
mount -o remount,ro "$d"
%end

reboot
KS
)
    ks=${ks//@SERIAL@/$1}
    ks=${ks//@HOST@/$2}
    ks=${ks//@KEYS@/$3}
    ks=${ks//@OUT@/$4}
    ks=${ks//@USERNAME@/$USERNAME}
    ks=${ks//@LOCALE@/$LOCALE}
    ks=${ks//@KEYMAP@/$KEYMAP}
    ks=${ks//@TZONE@/$TZONE}
    ks=${ks//@ENVIRONMENT@/$ENVIRONMENT}
    if [[ -n ${5:-} ]]; then
        local pw="# The installer's own sshd (ALMA_INSTALLER_SSHD=1, the rehearsal): root by this key."
        pw+=$'\n'"sshpw --username=root --sshkey \"$5\""
        ks=${ks//@SSHPW@/"$pw"}
    else
        ks=${ks//@SSHPW@$'\n'/}
    fi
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
[[ $# -eq 4 ]] || die "$USAGE"
SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
[[ $EUID -eq 0 ]] || die "run it as root"
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
[[ $(uname -m) == x86_64 ]] || die "this is $(uname -m): kexec_file_load is syscall 320 on x86-64 only"
[[ -s $ISO ]] || die "no $ISO"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
check_passphrase "$KEYS/disk-passphrase"
SSHKEY="" SSHD=""
if [[ ${ALMA_INSTALLER_SSHD:-} == 1 ]]; then
    # Root and "install" have empty passwords in the installer: never on a
    # real network.
    v=$(systemd-detect-virt --vm 2>/dev/null || true)
    [[ -n $v && $v != none ]] || die "ALMA_INSTALLER_SSHD=1 is for the QEMU rehearsal only: the installer's sshd takes empty passwords"
    SSHKEY=$(ssh_key "$KEYS/authorized_keys") SSHD=sshd
fi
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
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=1G,mode=0700 bko-alma "$W"
mkdir "$W/iso"
mount -o loop,ro "$ISO" "$W/iso"
TI=$W/iso/.treeinfo
[[ -f $TI && -s $W/iso/images/pxeboot/vmlinuz && -s $W/iso/images/pxeboot/initrd.img && -s $W/iso/images/install.img ]] ||
    die "$ISO has no .treeinfo, images/pxeboot/vmlinuz, images/pxeboot/initrd.img or images/install.img"
check_treeinfo "$TI"
echo "image: $(treeinfo "$TI" release name) $(treeinfo "$TI" release version) $(treeinfo "$TI" general arch), $(treeinfo "$TI" general timestamp) ($ISO_NAME by its sha256)"
cp "$W/iso/images/pxeboot/vmlinuz" "$W/vmlinuz"
cp "$W/iso/images/pxeboot/initrd.img" "$W/initrd.img"
umount "$W/iso"
(umask 077; kickstart_text "$SERIAL" "$HOST" "$KEYS_PATH" "$OUT_PATH" "$SSHKEY" >"$W/$KS_FILE")
! grep -q '@[A-Z_]*@' "$W/$KS_FILE" || die "a placeholder is left in the kickstart"
! grep -qaF -f "$KEYS/disk-passphrase" "$W/$KS_FILE" || die "the passphrase is in the kickstart"
pairs=("$W/$KS_FILE" "$KS_FILE")
if [[ -n $DRIVE_SERIAL ]]; then
    mkdir -p "$W/rule"
    udev_rule "$DRIVE_SERIAL" >"$W/rule/drive.rules"
    pairs+=("$W/rule/drive.rules" "$UDEV_RULE")
fi
initrd_append "$W/initrd.img" "${pairs[@]}"
CMDLINE=$(installer_cmdline "$DRIVE_UUID" "$ISO_PATH" $SSHD)
echo "the installer's command line: $CMDLINE"
echo "the kickstart's storage (from %pre): ignoredisk --only-use=<serial $SERIAL's disk>, clearpart --all, autopart --type=lvm --encrypted --luks-version=luks2"

step "loading the installer's kernel (kexec_file_load)"
ld=/sys/kernel/security/lockdown
[[ ! -r $ld ]] || grep -q '\[none\]' "$ld" || die "the kernel is locked down ($(cat "$ld")): Secure Boot is on? kexec_file_load would take only signed kernels it trusts"
[[ $(cat /proc/sys/kernel/kexec_load_disabled 2>/dev/null || echo 0) == 0 ]] || die "kexec is disabled (kernel.kexec_load_disabled)"
kexec load "$W/vmlinuz" "$W/initrd.img" "$CMDLINE" || die "the kernel didn't take the installer's kernel"
[[ $(cat /sys/kernel/kexec_loaded 2>/dev/null) == 1 ]] || die "/sys/kernel/kexec_loaded isn't 1 after loading"
trap - EXIT
cleanup
if [[ ${ALMA_NO_EXEC:-} == 1 ]]; then
    kexec unload || die "couldn't unload it again"
    echo "ALMA_NO_EXEC=1: unloaded again; nothing was booted and $DISK is as it was"
    echo BKO-ALMA-KEXEC-DRY
    exit 0
fi

step "booting the installer: Anaconda installs onto $DISK and reboots into AlmaLinux (logs: the drive's ${OUT_PATH#/}/)"
sync
mount -o remount,ro "$DRIVE_MNT" 2>/dev/null || echo "(the drive at $DRIVE_MNT stays read-write: something has a file open for writing)"
echo BKO-ALMA-KEXEC
# A moment for this output to reach the caller over SSH; if the reboot into
# it fails, the child unloads it, or a later plain reboot of the rescue would
# boot the installer and erase the disk.
setsid bash -c "sleep 3; $(declare -f kexec); kexec exec || kexec unload" </dev/null >/dev/null 2>&1 &
exit 0
