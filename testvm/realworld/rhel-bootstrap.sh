#!/bin/bash
# Install Red Hat Enterprise Linux 10.3 on a real machine (the Thinkpad, the
# A100) for BackShot1, by Anaconda itself: the DVD's own installer, booted
# once from the internal disk, runs a kickstart that asks for Anaconda's
# automatic layout with "Encrypt my data", offline from the DVD on the backup
# drive (docs/design/rhel.md).  As root, on the rescue system:
#
#   rhel-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       rhel-10.3-x86_64-dvd.iso (developers.redhat.com); its sha256 is
#             checked here.  It stays where it is: the installer reads it
#             from this file system (inst.stage2=hd:UUID=...:PATH)
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the volume's passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at Anaconda's
#             "Encrypt my data" and at each boot until bs1-adopt).  The
#             installer reads them from this file system too
#
# The installer is started by the firmware, once, as from the DVD (not by
# kexec: the rescue system has no kexec-tools, and a firmware boot leaves
# the hardware and EFI runtime services as Anaconda expects them; see
# docs/design/rhel.md for alma-bootstrap.sh's kexec_file_load way).  This
# script erases the disk, gives it one GPT partition, an ESP named
# BKO-RHEL-INSTALL, and copies onto it the DVD's own EFI/BOOT (shim as
# BOOTX64.EFI, GRUB beside it) and its installer kernel and initrd, with a
# GRUB menu of one entry: the DVD's first ("Install"), its inst.stage2= now
# hd:UUID=<drive>:<ISO path>, plus inst.ks=file:/bko-rhel.ks, inst.text and
# inst.nosave=input_ks (never inst.sshd: the install image's root and
# "install", UID 0, have empty passwords and its sshd takes them, so nothing
# on the network may reach the installer); a second initrd, a cpio, holds
# the kickstart (and,
# when the ISO's disk reads as ISO 9660 as a whole, as mybig512 does, a udev
# rule without which dracut would skip that disk's partitions).  Then a
# firmware entry for it, BKO-RHEL-INSTALL, set as BootNext only (never in
# BootOrder: one boot).  Prints BKO-RHEL-STAGE-OK; the person (or the
# rehearsal) then reboots the rescue system (systemctl reboot, as backshot1's
# reboot step does), and the firmware boots the installer once.  A failure
# once the ESP has the installer disarms it (disarm: the entry deleted,
# BootNext cleared, the ESP's FAT zeroed), so no later boot installs.
#
# The kickstart holds no secret.  Its %pre finds the disk again in the
# installer's own system, by the same serial (exactly one, not USB, the size
# this script saw, holding neither the drive's file systems, its only
# partition the staging ESP) and by the stage id this script wrote on that
# ESP, which it then deletes (one use: a later boot of the ESP, a firmware
# fallback or a retry after a failed %pre, stops at %pre; stage again),
# takes the disk's /dev/disk/by-id name, reads the passphrase from the drive
# (mounted read-only), and writes the storage commands into an include in
# the installer's RAM:
#   ignoredisk --only-use=disk/by-id/<the disk>
#   zerombr
#   clearpart --all --initlabel --disklabel=gpt --drives=disk/by-id/<the disk>
#   autopart --type=lvm --fstype=xfs --encrypted --luks-version=luks2 --passphrase=...
#   user --name=tester --gecos=tester --groups=wheel --plaintext --password=<random>
# (the include is deleted again by the last %post; Anaconda's generated
# /root/anaconda-ks.cfg should keep neither the passphrase nor the plain
# password, unverified until the DVD is here.  Anaconda writes that file and
# copies its logs to /var/log/anaconda only after the last %post, so the
# %post can't check them there: it checks their sources, the installer's
# /tmp/*.log and journal, instead; anaconda-ks.cfg is checked only by the
# rehearsal's no_leak /root).
# Anaconda's automatic layout (rhel-10's profile: LVM, XFS, LUKS2) is what
# the custom page's "create them automatically" with "Encrypt my data" makes:
# GPT, an ESP (vfat, EFI/redhat), /boot XFS unencrypted, and a LUKS2 volume
# holding LVM with / XFS (at most 70 GiB), /home XFS (the rest) and swap.
# The boot loader is Anaconda's: shim and GRUB 2 with BLS entries, its own
# NVRAM entry.  The rest is the stock installer's choices: SELinux
# enforcing, firewalld (ssh, and mdns for BackShot1), en_US.UTF-8, the US
# keyboard, Europe/Paris, DHCP; the environment "Server with GUI" (GNOME),
# or Workstation if the DVD has no Server with GUI; firstboot off (no
# initial-setup), root locked, the user tester (wheel) with a random password
# in /root/tester-password (mode 600, printed nowhere; Anaconda may keep it
# in /root/anaconda-ks.cfg, 600, too: the rehearsal checks it is in no file
# outside /root).  For BackShot1:
# openssh-server and avahi (sshd and avahi-daemon enabled, HOSTNAME.local),
# root by key only, the fixed host key; the rest of what bs1-adopt needs
# (python3, util-linux, efibootmgr) is checked to be installed, as an
# unregistered RHEL has no package repository for bs1-adopt's dnf.  The
# kickstart's last %post checks the layout, the boot loader and that the
# passphrase is in no file of the new system's /etc, /root, /boot or
# /var/log, nor in the installer's logs and journal, removes the BKO-RHEL-INSTALL entry, writes
# /root/bko-rhel-install.log ending BKO-RHEL-INSTALL-OK, and Anaconda
# reboots into the new system, which asks for the passphrase at the screen
# (dracut, systemd-cryptsetup behind Plymouth): bs1-adopt's family S later.
# A failing %pre or %post stops the installer with its error on the screen.
#
# No Red Hat account or subscription anywhere: no rhsm, no registration; the
# DVD is the only source.

set -euo pipefail
USAGE="usage: rhel-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_NAME=rhel-10.3-x86_64-dvd.iso
ISO_SHA256=e75131f850de8baef88d3822c63abe1f66434992be168afed30506906a69ceff
RHEL_VERSION=10.3
# The staging ESP: 1 GiB at 1 MiB, its GPT name and FAT label.
STAGE_START_MIB=1
STAGE_MIB=1024
STAGE_NAME=BKO-RHEL-INSTALL
STAGE_LABEL=BKORHELINST
GUID_ESP=C12A7328-F81F-11D2-BA4B-00A0C93EC93B
# The kickstart's name in the installer's initramfs, and the include %pre writes.
KS_NAME=bko-rhel.ks
UDEV_RULE=etc/udev/rules.d/61-bko-rhel-drive.rules
KS_INCLUDE=/tmp/bko-rhel-storage.ks
KS_TESTER_PW=/tmp/bko-rhel-tester-password
# Anaconda's automatic layout wants room for /home ("free 50 GiB") beside a
# 70 GiB /: below this, no /home.
MIN_DISK_GIB=64
# The environments, in order of preference, and what is added to it.
ENVS="graphical-server-environment workstation-product-environment"
EXTRA_PKGS="openssh-server avahi"
# What must be on the DVD: the boot chain, the layout's tools, BackShot1's.
DVD_PKGS="shim-x64 grub2-efi-x64 efibootmgr cryptsetup lvm2 xfsprogs dracut openssh-server avahi python3 util-linux gnome-shell"
W=/run/bko-rhel
umask 022

die() { echo "rhel-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# --- Rules, as functions (the unit tests run them) ---------------------------------------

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

# layout_sfdisk SECTOR_BYTES: the staging table, as sfdisk input.
layout_sfdisk() {
    local mib=$((1048576 / $1))
    echo "label: gpt"
    echo "start=$((STAGE_START_MIB * mib)), size=$((STAGE_MIB * mib)), type=$GUID_ESP, name=\"$STAGE_NAME\""
}

# fs_rel PATH TARGET FSROOT: PATH's path inside its file system, given the
# mount's TARGET and FSROOT (findmnt's); false when PATH isn't under TARGET.
fs_rel() {
    local p=$1 t=$2 r=${3%/} s
    if [[ $t == / ]]; then s=$p; else s=${p#"$t"}; fi
    [[ -z $s || $s == /* ]] || return 1
    [[ $p == "$t" || $t == / || $p == "$t"/* ]] || return 1
    printf '%s\n' "$r${s:-/}"
}

# path_ok PATH: plain enough for the kernel's command line and Anaconda's
# hd:DEVICE:PATH (no space, colon or quote), absolute, no . or .. parts.
path_ok() {
    [[ $1 =~ ^(/[A-Za-z0-9._+-]+)+$ ]] || return 1
    case /$1/ in */./*|*/../*) return 1 ;; esac
    return 0
}

# comps_env: the environment to install, from the comps XML on stdin: the
# first of ENVS it has.
comps_env() {
    local ids e
    ids=$(tr '<' '\n' | awk '/^environment[ \t>]/ { e = 1; next } e && /^id>/ { print substr($0, 4); e = 0 }')
    for e in $ENVS; do
        if grep -qx "$e" <<<"$ids"; then echo "$e"; return 0; fi
    done
    return 1
}

# iso_entry GRUB_CFG: the first menu entry's kernel and initrd lines (the
# DVD's "Install", not its media test), leading space dropped.
iso_entry() {
    awk '/^[ \t]*menuentry[ \t]/ { m = 1; l = ""; i = ""; next }
         m && l == "" && /^[ \t]*(linux|linuxefi)[ \t]/ { sub(/^[ \t]+/, ""); l = $0; next }
         m && i == "" && /^[ \t]*(initrd|initrdefi)[ \t]/ { sub(/^[ \t]+/, ""); i = $0; next }
         m && /^[ \t]*}/ { if (l != "" && i != "") { print l; print i; found = 1; exit } m = 0 }
         END { exit !found }' "$1"
}

# install_args STAGE2 KS ARG...: the installer's command line: the DVD
# entry's own, its inst.stage2= now STAGE2 (the ISO on the drive: Anaconda
# mounts it as /run/install/repo and installs from its BaseOS and AppStream,
# as from the DVD), the kickstart in the initrd, text mode, and no copy of
# the kickstart on the new system (inst.nosave=input_ks: a hand install has
# no original-ks.cfg either); no media test, source or kickstart of its
# own, and never the installer's sshd (inst.sshd, inst.sshd=*): the install
# image's root and "install" (UID 0) have empty passwords, which its sshd
# takes (PermitEmptyPasswords yes), so it stays off, even in the rehearsal.
install_args() {
    local out=("inst.stage2=$1" "inst.ks=file:$2" inst.text inst.nosave=input_ks) a
    shift 2
    for a in "$@"; do
        case $a in inst.stage2=*|inst.repo=*|inst.ks=*|rd.live.check|inst.text|inst.graphical|inst.nosave=*|inst.sshd|inst.sshd=*) continue ;; esac
        out+=("$a")
    done
    printf '%s\n' "${out[*]}"
}

# grub_cfg_text ESP_UUID SERIAL LINUX_CMD KERNEL INITRD_CMD INITRD KS_IMG ARGS...:
# the staging ESP's GRUB menu: one entry, five seconds, the DVD's commands.
grub_cfg_text() {
    local uuid=$1 serial=$2 lc=$3 k=$4 ic=$5 i=$6 ks=$7
    shift 7
    cat <<EOF
# BackOtter rhel-bootstrap.sh: the DVD's installer, once (the firmware's
# BootNext), with its kickstart.  Erases the disk with serial $serial.
set default=0
set timeout=5
search --no-floppy --set=root --fs-uuid $uuid
menuentry 'BackOtter: install Red Hat Enterprise Linux $RHEL_VERSION by kickstart (erases $serial)' {
	$lc $k $*
	$ic $i $ks
EOF
    echo "}"
}

# nvram_entries LABEL: the numbers of efibootmgr's (stdin) entries labelled
# LABEL, one a line.
nvram_entries() {
    awk -v want="$1" '/^Boot[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f]/ {
        l = substr($0, 10); sub(/^[ \t]+/, "", l); sub(/\t.*/, "", l); sub(/[ \t]+$/, "", l)
        if (l == want) print substr($0, 5, 4)
    }'
}

# ks_cpio FILE NAME [FILE NAME]...: a newc cpio of each FILE as NAME (mode
# 644, root's, with its directories), on stdout: the installer's second
# initrd, unpacked over the DVD's (alma-bootstrap.sh's initrd_append's).
ks_cpio() {
    python3 - "$@" <<'PY'
import sys
pairs = sys.argv[1:]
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
        arc += entry(name, 0o100644, fh.read())
arc += entry("TRAILER!!!", 0)
sys.stdout.buffer.write(arc + b"\0" * (-len(arc) % 512))
PY
}

# udev_rule SERIAL_SHORT: the rule that keeps dracut's anaconda module from
# skipping the partitions of the drive's disk when that disk reads as ISO
# 9660 as a whole (dev_is_on_disk_with_iso9660), as the rescue disk
# mybig512 does (its partitions 1-3 are the rescue image, a hybrid ISO).
# Found by the AlmaLinux session (docs/design/alma.md); the same anaconda.
udev_rule() {
    printf '# BackOtter rhel-bootstrap.sh: the drive holding the ISO (USB serial %s) is a\n' "$1"
    printf "# hybrid ISO as a whole (the rescue disk); its partitions aren't a CD's.\n"
    printf 'SUBSYSTEM=="block", ENV{DEVTYPE}=="disk", ENV{ID_SERIAL_SHORT}=="%s", ENV{ID_FS_TYPE}=="iso9660", ENV{ID_FS_TYPE}=""\n' "$1"
}

# treeinfo FILE SECTION KEY: .treeinfo's value.
treeinfo() { awk -F' = ' -v s="[$2]" -v k="$3" '/^\[/ { in_s = ($0 == s) } in_s && $1 == k { print $2; exit }' "$1"; }

# ks_vars NAME=VALUE...: a script section's settings, each value quoted.
ks_vars() {
    local a
    for a in "$@"; do printf '%s=%q\n' "${a%%=*}" "${a#*=}"; done
}

# ks_keys_mount: a script section's lines that mount the drive's file system
# holding the keys (read-only, by UUID) at /run/bko-keys, K its keys dir.
ks_keys_mount() {
    cat <<'EOF'
mkdir -p /run/bko-keys
if ! mountpoint -q /run/bko-keys; then
    dev=$(blkid -U "$KEYS_UUID") || die "no file system $KEYS_UUID (the backup drive) is here"
    mount -o ro "$dev" /run/bko-keys
fi
K=/run/bko-keys$KEYS_REL
EOF
}

# ks_text SERIAL SIZE STAGE_ID HOSTNAME KEYS_UUID KEYS_REL ISO_UUID ENV: the
# kickstart.
ks_text() {
    local serial=$1 size=$2 sid=$3 host=$4 kuuid=$5 krel=$6 iuuid=$7 env=$8
    cat <<EOF
# Red Hat Enterprise Linux $RHEL_VERSION for BackShot1, by rhel-bootstrap.sh
# (BackOtter, docs/design/rhel.md): Anaconda's automatic layout with
# "Encrypt my data" on the one disk with serial $serial, offline from the
# DVD.  No secret is in this file: %pre reads the passphrase from the drive
# into $KS_INCLUDE (the installer's RAM); %post copies the SSH keys.
text
# Text mode would leave the new system at multi-user.target (Anaconda's
# default when the kickstart names none); Server with GUI boots to gdm.
xconfig --startxonboot
lang en_US.UTF-8
keyboard us
timezone Europe/Paris --utc
network --bootproto=dhcp --device=link --activate --hostname=$host
firstboot --disable
selinux --enforcing
firewall --enabled --service=ssh,mdns
services --enabled=sshd,avahi-daemon
rootpw --lock
%include $KS_INCLUDE
reboot

%packages
@^$env
EOF
    printf '%s\n' $EXTRA_PKGS
    cat <<'EOF'
%end

# The disk again, in the installer's own system: by serial, not USB, the
# size rhel-bootstrap.sh saw, holding neither of the drive's file systems,
# its staging ESP holding this kickstart's stage id.  Then the storage
# commands, the passphrase read from the drive, and the user tester (wheel:
# the administrator a locked root needs) with a random password, kept in
# the installer's /tmp for %post.
%pre --interpreter=/bin/bash --erroronfail
set -euo pipefail
die() { echo "rhel-bootstrap %pre: $*" >&2; exit 1; }
EOF
    ks_vars "SERIAL=$serial" "SIZE=$size" "STAGE_ID=$sid" "KEYS_UUID=$kuuid" "KEYS_REL=$krel" "ISO_UUID=$iuuid" \
        "STAGE_NAME=$STAGE_NAME" "INC=$KS_INCLUDE" "PW=$KS_TESTER_PW"
    cat <<'EOF'
udevadm settle || true
disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$SERIAL" '$2 == "disk" && $3 == s { print $1 }')
[[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] || die "not exactly one disk has serial $SERIAL (found: ${disks:-none})"
DISK=$disks
[[ $(lsblk -dno TRAN "$DISK" | tr -d ' ') != usb ]] || die "$DISK (serial $SERIAL) is a USB disk"
[[ $(blockdev --getsize64 "$DISK") == "$SIZE" ]] || die "$DISK isn't $SIZE bytes, the size rhel-bootstrap.sh saw"
for u in "$KEYS_UUID" "$ISO_UUID"; do
    if lsblk -nro UUID "$DISK" | grep -qixF "$u"; then die "$DISK holds the file system $u, the backup drive's"; fi
done
esp=$(lsblk -lnpo NAME,PARTLABEL "$DISK" | awk -v n="$STAGE_NAME" '$2 == n { print $1 }')
[[ -n $esp && $(wc -l <<<"$esp") -eq 1 ]] || die "$DISK has no one partition named $STAGE_NAME: not the staged disk"
parts=$(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 != "disk" { print $1 }')
[[ $parts == "$esp" ]] || die "$DISK has more than $esp on it ($(paste -sd ' ' - <<<"$parts")): not as rhel-bootstrap.sh left it"
mkdir -p /run/bko-stage
mount -t vfat -o ro "$esp" /run/bko-stage
got=$(cat /run/bko-stage/bko-rhel/stage-id 2>/dev/null || true)
umount /run/bko-stage
[[ $got == "$STAGE_ID" ]] || die "$esp's stage id isn't this kickstart's: not the staged disk, or used already (stage again)"
# One use: the stage id goes, so no later boot of this ESP installs.
mount -t vfat -o rw,sync "$esp" /run/bko-stage
rm -f /run/bko-stage/bko-rhel/stage-id
umount /run/bko-stage
# The drive as the installer has it (inst.stage2=hd:): read-only too, when it can be.
mount -o remount,ro /run/install/isodir 2>/dev/null || true
echo "rhel-bootstrap %pre: /run/install/isodir: $(findmnt -no OPTIONS /run/install/isodir 2>/dev/null || echo 'not mounted')"
id=""
for l in /dev/disk/by-id/*; do
    n=${l##*/}
    case $n in *-part[0-9]*) continue ;; esac
    if [[ $n == *"$SERIAL"* && $(readlink -f "$l") == "$DISK" ]]; then id=disk/by-id/$n; break; fi
done
[[ -n $id ]] || die "$DISK has no /dev/disk/by-id name with $SERIAL in it"
EOF
    ks_keys_mount
    cat <<'EOF'
[[ -s $K/disk-passphrase ]] || die "no $KEYS_REL/disk-passphrase on $KEYS_UUID"
umask 077
# tester's password made here (the installer has no base64), kept in $PW.
python3 - "$K/disk-passphrase" "$id" "$PW" >"$INC" <<'PY'
import secrets, shlex, string, sys
key = open(sys.argv[1], "rb").read()
if not (8 <= len(key) <= 512 and all(0x20 <= b <= 0x7E for b in key)):
    sys.exit("rhel-bootstrap %pre: the passphrase isn't 8 to 512 printable ASCII bytes")
pw = "".join(secrets.choice(string.ascii_letters + string.digits) for _ in range(20))
with open(sys.argv[3], "w") as f:
    f.write(pw + "\n")
d = sys.argv[2]
print("ignoredisk --only-use=" + d)
print("zerombr")
print("clearpart --all --initlabel --disklabel=gpt --drives=" + d)
print("autopart --type=lvm --fstype=xfs --encrypted --luks-version=luks2 --passphrase=" + shlex.quote(key.decode("ascii")))
print("user --name=tester --gecos=tester --groups=wheel --plaintext --password=" + shlex.quote(pw))
PY
umount /run/bko-keys
echo "rhel-bootstrap %pre: the disk is $DISK ($id), $SIZE bytes, its stage id this kickstart's"
%end

# BackShot1's SSH: root's authorized_keys and the fixed host key, from the
# drive; root by key only (sshd-keygen makes the other host keys at boot).
# tester's password into /root/tester-password, and out of the installer.
%post --nochroot --interpreter=/bin/bash --erroronfail
set -euo pipefail
die() { echo "rhel-bootstrap %post: $*" >&2; exit 1; }
EOF
    ks_vars "KEYS_UUID=$kuuid" "KEYS_REL=$krel" "PW=$KS_TESTER_PW"
    ks_keys_mount
    cat <<'EOF'
S=/mnt/sysroot
# put FILE DEST MODE: root's (the installer's runtime has no install(1)).
umask 077
put() { cp "$1" "$2"; chown 0:0 "$2"; chmod "$3" "$2"; }
put "$PW" "$S/root/tester-password" 600
rm -f "$PW"
mkdir -p "$S/root/.ssh"
chown 0:0 "$S/root/.ssh"
chmod 700 "$S/root/.ssh"
put "$K/authorized_keys" "$S/root/.ssh/authorized_keys" 600
rm -f "$S"/etc/ssh/ssh_host_*
put "$K/ssh_host_ed25519_key" "$S/etc/ssh/ssh_host_ed25519_key" 600
put "$K/ssh_host_ed25519_key.pub" "$S/etc/ssh/ssh_host_ed25519_key.pub" 644
[[ -d $S/etc/ssh/sshd_config.d ]] || mkdir -m 755 "$S/etc/ssh/sshd_config.d"
printf '# BackShot1: root by key only (rhel-bootstrap.sh)\nPermitRootLogin prohibit-password\n' >"$S/etc/ssh/sshd_config.d/10-backshot1.conf"
chmod 600 "$S/etc/ssh/sshd_config.d/10-backshot1.conf"
umount /run/bko-keys
chroot "$S" restorecon -R /root/.ssh /etc/ssh /root/tester-password
%end

# The checks, the staging entry gone, the log; then Anaconda reboots.
%post --nochroot --interpreter=/bin/bash --erroronfail
set -euo pipefail
EOF
    ks_vars "SERIAL=$serial" "HOST=$host" "KEYS_UUID=$kuuid" "KEYS_REL=$krel" "STAGE_NAME=$STAGE_NAME" "INC=$KS_INCLUDE" "PW=$KS_TESTER_PW"
    declare -f nvram_entries
    cat <<'EOF'
S=/mnt/sysroot
LOG=$S/root/bko-rhel-install.log
rm -f "$INC" "$PW"
die() { echo "rhel-bootstrap %post: $*" >&2; echo "FAILED: $*" >>"$LOG"; exit 1; }
{ echo "rhel-bootstrap.sh (BackOtter): installed by Anaconda from the DVD, by kickstart, $(date -u +%FT%TZ)"; } >"$LOG"
in_root() { chroot "$S" "$@"; }
src() { findmnt -nro SOURCE --mountpoint "$S$1"; }
fst() { findmnt -nro FSTYPE --mountpoint "$S$1"; }
chain() { lsblk -snrpo TYPE "$1" | paste -sd ' ' -; }
disk_of() { lsblk -snrpo NAME,TYPE "$1" | awk '$2 == "disk" { print $1; exit }'; }
for m in / /home /boot /boot/efi; do
    [[ -n $(src "$m") ]] || die "nothing is mounted at $m"
    d=$(disk_of "$(src "$m")")
    [[ $(lsblk -dno SERIAL "$d" | tr -d ' ') == "$SERIAL" ]] || die "$m is on $d, not the disk with serial $SERIAL"
done
[[ $(fst /) == xfs && $(fst /home) == xfs && $(fst /boot) == xfs && $(fst /boot/efi) == vfat ]] ||
    die "/ $(fst /), /home $(fst /home), /boot $(fst /boot), /boot/efi $(fst /boot/efi): not XFS, XFS, XFS and vfat"
[[ $(chain "$(src /)") == "lvm crypt part disk" && $(chain "$(src /home)") == "lvm crypt part disk" ]] ||
    die "/ and /home aren't LVM on LUKS on a partition: $(chain "$(src /)"); $(chain "$(src /home)")"
[[ $(chain "$(src /boot)") == "part disk" && $(chain "$(src /boot/efi)") == "part disk" ]] || die "/boot or the ESP isn't a plain partition"
crypt=$(lsblk -snrpo NAME,TYPE "$(src /)" | awk '$2 == "crypt" { print $1; exit }')
luks=$(lsblk -snrpo NAME,TYPE "$(src /)" | awk '$2 == "part" { print $1; exit }')
[[ $(cryptsetup luksDump "$luks" | sed -n 's/^Version:[[:space:]]*//p') == 2 ]] || die "$luks isn't LUKS2"
uuid=$(cryptsetup luksUUID "$luks")
lsblk -nrpo NAME,FSTYPE,TYPE "$crypt" | awk '$2 == "swap" && $3 == "lvm" { f = 1 } END { exit !f }' || die "no swap volume in $crypt"
grep -v '^[[:space:]]*\(#\|$\)' "$S/etc/crypttab" | awk -v u="$uuid" 'NR == 1 && $1 == "luks-" u && $2 == "UUID=" u && $3 == "none" { f = 1 } END { exit !(f && NR == 1) }' ||
    die "/etc/crypttab isn't one line for luks-$uuid UUID=$uuid none"
compgen -G "$S/boot/loader/entries/*.conf" >/dev/null || die "no BLS entry in /boot/loader/entries"
grep -qs "rd.luks.uuid=luks-$uuid" "$S"/boot/loader/entries/*.conf "$S/etc/kernel/cmdline" "$S/boot/grub2/grubenv" ||
    die "no rd.luks.uuid=luks-$uuid in the boot entries, /etc/kernel/cmdline or grubenv"
if grep -qs 'menuentry .*(on /dev/' "$S/boot/grub2/grub.cfg"; then die "grub.cfg lists another disk's system (os-prober)"; fi
for f in shimx64.efi grubx64.efi grub.cfg; do [[ -s $S/boot/efi/EFI/redhat/$f ]] || die "no EFI/redhat/$f on the ESP"; done
partuuid=$(blkid -s PARTUUID -o value "$(src /boot/efi)")
efibootmgr -v | grep -iF '\EFI\redhat\shimx64.efi' | grep -qi "$partuuid" || die "no NVRAM entry for \\EFI\\redhat\\shimx64.efi on the ESP ($partuuid)"
grep -qx 'SELINUX=enforcing' "$S/etc/selinux/config" || die "SELinux isn't enforcing in /etc/selinux/config"
[[ $(cat "$S/etc/hostname") == "$HOST" ]] || die "/etc/hostname isn't $HOST"
[[ $(in_root systemctl get-default) == graphical.target ]] || die "the default target isn't graphical.target"
for u in sshd avahi-daemon; do in_root systemctl is-enabled -q "$u" || die "$u isn't enabled"; done
for p in openssh-server avahi python3 util-linux efibootmgr gnome-shell shim-x64 grub2-efi-x64; do
    in_root rpm -q "$p" >/dev/null || die "$p isn't installed"
done
[[ $(stat -c %a "$S/root/tester-password") == 600 ]] || die "/root/tester-password isn't mode 600"
EOF
    ks_keys_mount
    cat <<'EOF'
# same A B: the same bytes (the installer's runtime has no cmp).
same() { python3 -c 'import filecmp, sys; sys.exit(not filecmp.cmp(sys.argv[1], sys.argv[2], shallow=False))' "$1" "$2"; }
same "$K/ssh_host_ed25519_key" "$S/etc/ssh/ssh_host_ed25519_key" || die "the host key isn't the fixed one"
same "$K/authorized_keys" "$S/root/.ssh/authorized_keys" || die "root's authorized_keys isn't the drive's"
# Anaconda copies /tmp/*.log and its journal to /var/log/anaconda after this
# %post (99-copy-logs): checked here at their source.
leaks=$(grep -rlaF -f "$K/disk-passphrase" "$S/etc" "$S/root" "$S/boot" "$S/var/log" /tmp/*.log 2>/dev/null || true)
n=$(journalctl -b --no-pager 2>/dev/null | grep -cF -f "$K/disk-passphrase" || true)
[[ ${n:-0} == 0 ]] || leaks+=" the installer's journal"
umount /run/bko-keys
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"
for n in $(efibootmgr | nvram_entries "$STAGE_NAME"); do efibootmgr -q -b "$n" -B; done
[[ -z $(efibootmgr | nvram_entries "$STAGE_NAME") ]] || die "the $STAGE_NAME NVRAM entry is still there"
# The facts, for the person: none of them fails the install.
set +e +o pipefail
{
    echo "== the disk"; lsblk -o NAME,SIZE,TYPE,FSTYPE,LABEL,PARTLABEL "$(disk_of "$(src /)")"
    echo "== LUKS"; cryptsetup luksDump "$luks" | grep -E '^(Version|UUID):|^[[:space:]]+(cipher|PBKDF|Hash):' | sort -u
    echo "== mounts"; findmnt -rno TARGET,SOURCE,FSTYPE -R "$S" | grep -vE ' (proc|sysfs|tmpfs|devtmpfs|devpts|efivarfs|selinuxfs|securityfs|cgroup2?|bpf|pstore|configfs|debugfs|tracefs|mqueue|hugetlbfs|fusectl) ' | sed "s|^$S|/|; s|^//|/|"
    echo "== crypttab"; grep -v '^#' "$S/etc/crypttab"
    echo "== boot entries"; grep -h '^options' "$S"/boot/loader/entries/*.conf
    echo "== NVRAM"; efibootmgr -v | grep -Ev '^ +(dp|data):'
    echo "== $(in_root rpm -q redhat-release 2>/dev/null || echo redhat-release?), $(in_root systemctl get-default), SELinux $(sed -n 's/^SELINUX=//p' "$S/etc/selinux/config")"
    echo BKO-RHEL-INSTALL-OK
} >>"$LOG" 2>&1
chmod 600 "$LOG"
chroot "$S" restorecon /root/bko-rhel-install.log
%end
EOF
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
[[ $bits == 64 ]] || die "the firmware is ${bits}-bit: the DVD's x86_64 shim won't start"
[[ -s $ISO ]] || die "no $ISO"
[[ ${ISO##*/} == "$ISO_NAME" ]] || die "$ISO isn't $ISO_NAME"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
check_passphrase "$KEYS/disk-passphrase"
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum sfdisk mkfs.vfat efibootmgr python3 realpath cmp od mountpoint; do
    command -v $t >/dev/null || die "this system has no $t"
done
ISO=$(realpath -e "$ISO") || die "can't resolve $ISO"
KEYS=$(realpath -e "$KEYS") || die "can't resolve $KEYS"
path_ok "$ISO" && path_ok "$KEYS" || die "$ISO or $KEYS has a character the installer's hd:DEVICE:PATH can't take (letters, digits, . _ + - and /, please)"

step "checking $(basename "$ISO") ($(du -h "$ISO" | cut -f1))"
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256 ($ISO_NAME)"

# The file systems the installer reads the ISO and the keys from: by UUID,
# one of them on this system, one the installer's kernel can mount; and the
# paths inside them.
fs_info() {     # fs_info PATH: "SOURCE UUID FSTYPE PATH_IN_FS"
    local src tgt root type uuid rel n
    read -r src tgt root type < <(findmnt -nro SOURCE,TARGET,FSROOT,FSTYPE --target "$1")
    case $type in xfs|ext4|vfat) ;; *) die "$1 is on $type ($src): the installer reads xfs, ext4 or vfat" ;; esac
    [[ -b $src ]] || die "$1's file system $src isn't a block device"
    uuid=$(blkid -s UUID -o value "$src")
    [[ $uuid =~ ^[0-9A-Fa-f-]+$ ]] || die "$src has no UUID the installer can find it by"
    n=$(blkid -o device -t "UUID=$uuid" | wc -l | tr -d ' ')
    [[ $n == 1 ]] || die "$n devices have the file system UUID $uuid: the installer couldn't tell which is $src"
    rel=$(fs_rel "$1" "$tgt" "$root") || die "can't place $1 in its file system ($tgt, $root)"
    path_ok "$rel" || die "$1's path in its file system, $rel, isn't plain"
    if [[ $type == xfs ]] && command -v xfs_info >/dev/null && xfs_info "$tgt" 2>/dev/null | grep -q 'metadir=1'; then
        die "$src's XFS has metadir=1, which RHEL $RHEL_VERSION's kernel (6.12) can't mount"
    fi
    echo "$src $uuid $type $rel"
}
info=$(fs_info "$ISO") || exit 1
read -r ISO_DEV ISO_UUID ISO_FS ISO_REL <<<"$info"
info=$(fs_info "$KEYS") || exit 1
read -r KEYS_DEV KEYS_UUID KEYS_FS KEYS_REL <<<"$info"
echo "the ISO: $ISO_REL on $ISO_DEV ($ISO_FS, UUID $ISO_UUID); the keys: $KEYS_REL on $KEYS_DEV ($KEYS_FS, UUID $KEYS_UUID)"
# The ISO's disk, if it reads as ISO 9660 as a whole (mybig512): the
# installer's udev is told to see its partitions (udev_rule).
DRIVE_DISK=$(lsblk -snlpo NAME,TYPE "$ISO_DEV" | awk '$2 == "disk" { print $1; exit }')
DRIVE_SERIAL=""
if [[ $(blkid -p -s TYPE -o value "$DRIVE_DISK" 2>/dev/null) == iso9660 ]]; then
    DRIVE_SERIAL=$(udevadm info -q property -n "$DRIVE_DISK" | sed -n 's/^ID_SERIAL_SHORT=//p')
    [[ $DRIVE_SERIAL =~ ^[A-Za-z0-9._-]+$ ]] ||
        die "$DRIVE_DISK reads as ISO 9660 as a whole (the installer would skip its partitions) and has no serial to name it by"
    echo "the ISO's disk $DRIVE_DISK reads as ISO 9660 as a whole (a hybrid image): the installer gets a udev rule for serial $DRIVE_SERIAL"
fi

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
# Held: anything above its partitions but the LUKS mappings closed below.
held=$(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 != "disk" && $2 != "part" && $2 != "crypt" { print $1 }')
[[ -z $held ]] || die "$DISK is held by $(paste -sd ' ' - <<<"$held") (LVM, RAID or device-mapper): deactivate them first"
SIZE=$(blockdev --getsize64 "$DISK")
(( SIZE >= MIN_DISK_GIB * 1073741824 )) || die "$DISK is $((SIZE / 1073741824)) GiB: Anaconda's layout needs $MIN_DISK_GIB GiB for its /home"
part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }
ESP=$(part 1)

# --- The DVD -----------------------------------------------------------------------------
cleanup() {
    set +e
    if findmnt -rn "$W" >/dev/null; then umount -R "$W" 2>/dev/null || umount -R -l "$W"; fi
    if findmnt -rno TARGET | grep -q "^$W"; then echo "rhel-bootstrap: $W still has mounts; left in place" >&2; else rmdir "$W" 2>/dev/null; fi
    [[ $ARMED == 0 ]] || disarm
}
# disarm: after a failure once the ESP holds the installer, nothing boots
# it: its NVRAM entries gone, BootNext cleared if it was one, its FAT zeroed.
ARMED=0
disarm() {
    local n next ok=1
    next=$(efibootmgr 2>/dev/null | sed -n 's/^BootNext: //p')
    for n in $(efibootmgr 2>/dev/null | nvram_entries "$STAGE_NAME"); do
        if [[ ${n^^} == "${next^^}" ]]; then efibootmgr -q -N || ok=0; fi
        efibootmgr -q -b "$n" -B || ok=0
    done
    dd if=/dev/zero of="$ESP" bs=1M count=4 conv=fsync status=none || ok=0
    if ((ok)); then
        echo "rhel-bootstrap: disarmed: no $STAGE_NAME entry, no BootNext to it, $ESP's file system zeroed" >&2
    else
        echo "rhel-bootstrap: COULDN'T DISARM: remove the $STAGE_NAME entry (efibootmgr -N; efibootmgr -b NNNN -B) and wipe $ESP before any reboot" >&2
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=64M,mode=0700 bko-rhel "$W"
mount --make-private "$W"
mkdir -p "$W/iso" "$W/esp"
mount -o loop,ro "$ISO" "$W/iso"
I=$W/iso
for f in .treeinfo EFI/BOOT/BOOTX64.EFI EFI/BOOT/grubx64.efi EFI/BOOT/grub.cfg images/install.img; do
    [[ -s $I/$f ]] || die "the DVD has no /$f"
done
TI=$I/.treeinfo
[[ $(treeinfo "$TI" release name) == "Red Hat Enterprise Linux" && $(treeinfo "$TI" release version) == "$RHEL_VERSION" &&
   $(treeinfo "$TI" general arch) == x86_64 ]] ||
    die "the DVD's .treeinfo says $(treeinfo "$TI" release name) $(treeinfo "$TI" release version) $(treeinfo "$TI" general arch), not Red Hat Enterprise Linux $RHEL_VERSION x86_64"
[[ -d $I/BaseOS/repodata && -d $I/AppStream/repodata ]] || die "the DVD has no BaseOS and AppStream repositories"
comps=$(find "$I/AppStream/repodata" -maxdepth 1 -name '*comps*.xml*' | head -n 1)
[[ -n $comps ]] || die "the DVD's AppStream has no comps file"
case $comps in
    *.xml) cat_comps=(cat) ;;
    *.gz) cat_comps=(gzip -dc) ;;
    *.xz) cat_comps=(xz -dc) ;;
    *.zst) cat_comps=(zstd -dc) ;;
    *.bz2) cat_comps=(bzip2 -dc) ;;
    *) die "can't read $comps" ;;
esac
command -v "${cat_comps[0]}" >/dev/null || die "this system has no ${cat_comps[0]} for $comps"
ENV=$("${cat_comps[@]}" "$comps" | comps_env) || die "the DVD has none of the environments $ENVS"
for p in $DVD_PKGS; do
    [[ -n $(find "$I/BaseOS/Packages" "$I/AppStream/Packages" -name "$p-[0-9]*.rpm" 2>/dev/null | head -n 1) ]] ||
        die "the DVD has no $p package"
done
entry=$(iso_entry "$I/EFI/BOOT/grub.cfg") || die "the DVD's grub.cfg has no menu entry with a kernel and an initrd"
read -r -a LINUX <<<"$(sed -n 1p <<<"$entry")"
read -r -a INITRD <<<"$(sed -n 2p <<<"$entry")"
[[ ${#INITRD[@]} -eq 2 ]] || die "the DVD's first entry has ${#INITRD[@]} words in its initrd line"
for f in "${LINUX[1]}" "${INITRD[1]}"; do
    path_ok "$f" && [[ -s $I$f ]] || die "the DVD's first entry boots $f, which isn't a plain file on it"
done
echo "image: $(treeinfo "$TI" release name) $(treeinfo "$TI" release version) $(treeinfo "$TI" general arch), $(treeinfo "$TI" general timestamp); environment @^$ENV; the DVD's entry: ${LINUX[*]}"

# --- The kickstart and the menu ------------------------------------------------------------
step "the kickstart (environment $ENV, disk $DISK, $SIZE bytes)"
STAGE_ID=$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')
ks_text "$SERIAL" "$SIZE" "$STAGE_ID" "$HOST" "$KEYS_UUID" "$KEYS_REL" "$ISO_UUID" "$ENV" >"$W/$KS_NAME"
grep -q "^%include $KS_INCLUDE\$" "$W/$KS_NAME" || die "the kickstart has no %include"
! grep -qF -f "$KEYS/disk-passphrase" "$W/$KS_NAME" || die "the passphrase is in the kickstart"
pairs=("$W/$KS_NAME" "$KS_NAME")
if [[ -n $DRIVE_SERIAL ]]; then
    udev_rule "$DRIVE_SERIAL" >"$W/drive.rules"
    pairs+=("$W/drive.rules" "$UDEV_RULE")
fi
ks_cpio "${pairs[@]}" >"$W/ks.img"
# shellcheck disable=SC2207
args=($(install_args "hd:UUID=$ISO_UUID:$ISO_REL" "/$KS_NAME" "${LINUX[@]:2}"))
echo "the installer's command line: ${args[*]}"

# --- The disk: erased, the staging ESP ---------------------------------------------------------
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
for m in $(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 == "crypt" { print $1 }'); do cryptsetup close "$m"; done
for n in $(lsblk -lnpo NAME "$DISK"); do swapoff "$n" 2>/dev/null || true; done
lsblk -lnpo NAME "$DISK" | sort -r | xargs wipefs -aq
sectors=$(blockdev --getsz "$DISK")
dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none
blockdev --rereadpt "$DISK" 2>/dev/null || true
udevadm settle
step "the staging ESP: $STAGE_NAME, $STAGE_MIB MiB at $STAGE_START_MIB MiB"
layout_sfdisk "$(blockdev --getss "$DISK")" | sfdisk --quiet --wipe always "$DISK"
udevadm settle
for _ in $(seq 20); do [[ -b $ESP ]] && break; sleep 1; udevadm settle; done
[[ -b $ESP ]] || die "no $ESP after partitioning"
dd if=/dev/zero of="$ESP" bs=1M count=4 conv=fsync status=none
mkfs.vfat -F 32 -n "$STAGE_LABEL" "$ESP" >/dev/null
udevadm settle
ESP_UUID=$(blkid -s UUID -o value "$ESP")
[[ $ESP_UUID =~ ^[0-9A-F]{4}-[0-9A-F]{4}$ ]] || die "$ESP's FAT UUID is \"$ESP_UUID\""
mount -t vfat "$ESP" "$W/esp"
E=$W/esp
ARMED=1
mkdir -p "$E/EFI" "$E/bko-rhel"
# The DVD's own EFI/BOOT, as it boots from the DVD: shim as BOOTX64.EFI
# starts grubx64.efi beside it, which reads grub.cfg beside it.  Never a
# fallback (fb*.efi): shim would run it instead of GRUB.
cp -r "$I/EFI/BOOT" "$E/EFI/BOOT"
rm -f "$E/EFI/BOOT/grub.cfg" "$E"/EFI/BOOT/fb*.efi "$E"/EFI/BOOT/FB*.EFI
grub_cfg_text "$ESP_UUID" "$SERIAL" "${LINUX[0]}" "${LINUX[1]}" "${INITRD[0]}" "${INITRD[1]}" /bko-rhel/ks.img "${args[@]}" >"$E/EFI/BOOT/grub.cfg"
for f in "${LINUX[1]}" "${INITRD[1]}"; do mkdir -p "$E$(dirname "$f")"; cp "$I$f" "$E$f"; done
cp "$W/ks.img" "$E/bko-rhel/ks.img"
cp "$W/$KS_NAME" "$E/bko-rhel/$KS_NAME"
printf '%s\n' "$STAGE_ID" >"$E/bko-rhel/stage-id"
sync
for f in "${LINUX[1]}" "${INITRD[1]}" /EFI/BOOT/BOOTX64.EFI /EFI/BOOT/grubx64.efi; do cmp -s "$I$f" "$E$f" || die "$f didn't copy to the ESP whole"; done
cmp -s "$W/ks.img" "$E/bko-rhel/ks.img" || die "ks.img didn't copy to the ESP whole"
sed 's/^/    /' "$E/EFI/BOOT/grub.cfg" | grep -v '^    #'
df -h "$E" | tail -n 1
umount "$E"

# --- The firmware: BootNext, once ---------------------------------------------------------
step "the firmware entry $STAGE_NAME, as BootNext only"
for n in $(efibootmgr | nvram_entries "$STAGE_NAME"); do echo "removing an old $STAGE_NAME entry, Boot$n"; efibootmgr -q -b "$n" -B; done
efibootmgr -q -C -d "$DISK" -p 1 -L "$STAGE_NAME" -l '\EFI\BOOT\BOOTX64.EFI'
num=$(efibootmgr | nvram_entries "$STAGE_NAME")
[[ $num =~ ^[0-9A-Fa-f]{4}$ ]] || die "efibootmgr made no one $STAGE_NAME entry (found: ${num:-none})"
efibootmgr -q -n "$num"
efibootmgr | grep -qx "BootNext: $num" || die "BootNext isn't Boot$num"
! efibootmgr | sed -n 's/^BootOrder: //p' | tr ',' '\n' | grep -qix "$num" || die "Boot$num is in BootOrder"
partuuid=$(blkid -s PARTUUID -o value "$ESP")
efibootmgr -v | grep "^Boot$num" | grep -qi "$partuuid" || die "Boot$num isn't on $ESP ($partuuid)"
efibootmgr -v | grep -E "^(BootNext|BootOrder|Boot$num)" | sed 's/^/    /'

ARMED=0
trap - EXIT
cleanup
sync
echo "Staged.  The next boot, once (BootNext Boot$num), is the DVD's installer: its kickstart erases $DISK ($SERIAL)"
echo "again, installs Red Hat Enterprise Linux $RHEL_VERSION ($ENV) and reboots into it.  Keep the drive"
echo "with the ISO and the keys plugged in; reboot now (systemctl reboot).  The installer's screen shows its"
echo "progress; at the first boot type the disk passphrase.  /root/bko-rhel-install.log ends BKO-RHEL-INSTALL-OK."
echo BKO-RHEL-STAGE-OK
