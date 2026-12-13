#!/usr/bin/env bash
# Build a MidnightBSD test guest for BackOtter: an unattended install from
# the official disc1 ISO into a qcow2 disk image, under QEMU with KVM.
# MidnightBSD is a FreeBSD derivative (4.x is FreeBSD 13-STABLE) and its
# installer is FreeBSD 13's bsdinstall, so this is make-freebsd.sh's install
# with MidnightBSD's media; see docs/design/midnightbsd.md.
#
# Usage: ./make-midnightbsd.sh VERSION ROOT_FS WORK_DIR
#   e.g. ./make-midnightbsd.sh 4.1.0 ufs vms/midnightbsd4
#        ./make-midnightbsd.sh 4.1.0 zfs vms/midnightbsd4-zfs
#
# VERSION is a release in
# https://discovery.midnightbsd.org/ftp/releases/amd64/ISO-IMAGES/, installed
# from its disc1 ISO (MidnightBSD-VERSION--amd64-disc1.iso).  ROOT_FS is ufs
# or zfs.  MidnightBSD signs nothing: the ISO is checked against the
# CHECKSUM.SHA256 published beside it, fetched over HTTPS.  Both are
# downloaded into WORK_DIR unless already there; with ISO_DIR set, they are
# taken from that directory instead (hard-linked, or copied), e.g. a copy
# downloaded once for several guests.  (An EULA sits beside the ISOs on the
# mirror; docs/design/midnightbsd.md, "Download".)
# Results, in WORK_DIR (N is the major version, e.g. 4):
#   midnightbsdN.qcow2    the guest's 16 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" of the finished install
#   root-password         root's password (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root
#   install-serial.log    the installer's serial console
#   vm-run-options        with CPUS or MEMORY set: "--cpus N --memory MB",
#                         how vm-run must boot it
#
# The guest, host name mbsdN: BIOS + GPT with MidnightBSD's own partition
# types (mnbsd-boot, mnbsd-swap, mnbsd-ufs, mnbsd-zfs, which its installer
# makes in place of freebsd-*): the boot partition (first on zfs; on ufs the
# installer puts it second, after swap), swap (2 GB), / (ROOT_FS, the rest;
# ufs with TRIM on, or zfs: pool "zroot" with boot environments), 2 CPUs,
# 2 GB RAM, the base system with DHCP and sshd and nothing else (no mports),
# MidnightBSD's default firewall (ipfw, firewall_type DESKTOP, which lets
# ssh in) and its first-boot questions skipped; see
# midnightbsd/installerconfig.  Its console is serial and screen both.
# Its package manager is mport(8).  Run it with vm-run (and vm-run-options).
# vm-mount can't open it: Linux can't write UFS, and the ZFS pool would have
# to be imported on this host.
#
# From the environment: DISK_SIZE (16G), CPUS (2), MEMORY (MB, 2048),
# GUEST_NAME for the host name (mbsdN), and ISO_DIR (above).
#
# Needs: qemu-system-x86_64 with KVM, qemu-img, xorriso, openssl, wget,
# sha256sum.  Runs as an ordinary user in the kvm group.

set -euo pipefail

DISK_SIZE=${DISK_SIZE:-16G}
CPUS=${CPUS:-2}
MEMORY=${MEMORY:-2048}
MIRROR=https://discovery.midnightbsd.org/ftp/releases/amd64/ISO-IMAGES
INSTALL_TIMEOUT=3600

here=$(dirname "$(realpath "$0")")
die() { echo "make-midnightbsd: $*" >&2; exit 1; }

[[ $# -eq 3 ]] || die "usage: $0 VERSION ROOT_FS WORK_DIR"
version=$1 root_fs=$2
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "VERSION looks like 4.1.0, not '$version'"
case $root_fs in zfs|ufs) ;; *) die "ROOT_FS must be zfs or ufs" ;; esac
major=${version%%.*}

ISO=MidnightBSD-$version--amd64-disc1.iso
SUMS=CHECKSUM.SHA256
guest_name=${GUEST_NAME:-mbsd$major}
[[ $guest_name =~ ^[a-z0-9][a-z0-9-]*$ ]] || die "GUEST_NAME '$guest_name' isn't a host name"
DISK=midnightbsd$major.qcow2
iso_dir=
[[ -z ${ISO_DIR:-} ]] || iso_dir=$(realpath "$ISO_DIR")
mkdir -p "$3"
cd "$3"
[[ -e $DISK ]] && die "$3/$DISK already exists; move it away to rebuild"

# --- Fetch and verify the ISO -------------------------------------------------------
if [[ -n $iso_dir ]]; then
    for f in "$SUMS" "$ISO"; do
        [[ -f $iso_dir/$f ]] || die "ISO_DIR $iso_dir has no $f"
        [[ -f $f && ! -f $f.part ]] && continue
        rm -f "$f" "$f.part"
        ln "$iso_dir/$f" "$f" 2>/dev/null || cp "$iso_dir/$f" "$f"
    done
fi
download() {   # URL FILE
    [[ -f $2 && ! -f $2.part ]] && return
    echo "Downloading $1"
    touch "$2.part"
    wget -c -q -O "$2" "$1" || die "could not download $1"
    rm "$2.part"
}
download "$MIRROR/$version/$SUMS" "$SUMS"
download "$MIRROR/$version/$ISO" "$ISO"
want=$(sed -n "s/^SHA256 ($ISO) = \([0-9a-f]\{64\}\)\$/\1/p" "$SUMS")
[[ -n $want ]] || die "$SUMS lists no SHA256 for $ISO"
echo "$want  $ISO" | sha256sum -c --quiet - || die "$ISO does not match $SUMS"

# --- Install media, with the install script added ------------------------------
work=$(mktemp -d)
media=$(mktemp -p . --suffix=.iso install-media.XXXXXX)
trap 'rm -rf "$work" "$media"' EXIT

umask 077
password=$(openssl rand -base64 18)
printf '%s\n' "$password" >root-password
hash=$(printf '%s' "$password" | openssl passwd -6 -stdin)
[[ -e id_ed25519 ]] || ssh-keygen -q -t ed25519 -N '' -C "root@$guest_name test guest" -f id_ed25519
umask 022

sed -e "s|@ROOT_PASSWORD_HASH@|$hash|" -e "s|@HOSTNAME@|$guest_name|g" -e "s|@ROOT_FS@|$root_fs|g" \
    -e "s|@AUTHORIZED_KEY@|$(cat id_ed25519.pub)|" \
    "$here/midnightbsd/installerconfig" >"$work/installerconfig"
if grep -n '@[A-Z_]\+@' "$work/installerconfig"; then die "installerconfig placeholders left unfilled"; fi
xorriso -osirrox on -indev "$ISO" -extract /boot/loader.conf "$work/loader.conf" 2>/dev/null ||
    die "$ISO lacks /boot/loader.conf"
chmod u+w "$work/loader.conf"
# The installer's loader and kernel on the serial console, where QEMU logs it.
printf '%s\n' 'console="comconsole"' 'autoboot_delay="1"' >>"$work/loader.conf"
# The live system mounts its root by the ISO's volume id (its /etc/fstab
# names /dev/iso9660/VOLID; 4.1.0's is still 4_0_5__AMD64_CD), so the copy
# keeps it.
volid=$(xorriso -indev "$ISO" -pvd_info 2>/dev/null | sed -n "s/^Volume Id *: *//p")
[[ -n $volid ]] || die "can't read $ISO's volume id"
rm -f "$media"
# As on FreeBSD's media, the El Torito images are hidden outside the file
# tree, so xorriso can't carry them over; boot the copy from /boot/cdboot
# instead (BIOS only, as the guest is).
xorriso -indev "$ISO" -outdev "$media" -volid "$volid" \
    -boot_image any discard -boot_image any bin_path=/boot/cdboot \
    -boot_image any emul_type=no_emulation -boot_image any load_size=2048 \
    -map "$work/installerconfig" /etc/installerconfig \
    -map "$here/midnightbsd/rc.local" /etc/rc.local \
    -map "$work/loader.conf" /boot/loader.conf \
    -chown 0 /etc/installerconfig /etc/rc.local /boot/loader.conf -- \
    -chgrp 0 /etc/installerconfig /etc/rc.local /boot/loader.conf -- \
    -chmod 0644 /etc/installerconfig /boot/loader.conf -- \
    -chmod 0755 /etc/rc.local -- 2>"$work/xorriso.log" ||
    { cat "$work/xorriso.log" >&2; die "could not write the install media"; }

# --- Install ----------------------------------------------------------------------
qemu-img create -q -f qcow2 "$DISK" "$DISK_SIZE"
echo "Installing; the installer's console goes to $3/install-serial.log"
# The install script reboots when it's done, which -no-reboot turns into
# QEMU exiting; it powers off if the install failed.
timeout "$INSTALL_TIMEOUT" qemu-system-x86_64 \
    -enable-kvm -cpu host -smp "$CPUS" -m "$MEMORY" -machine pc \
    -drive "file=$DISK,if=virtio,format=qcow2" \
    -drive "file=$media,media=cdrom,readonly=on" -boot order=d \
    -nic user,model=virtio-net-pci \
    -display none -serial file:install-serial.log -monitor none -no-reboot ||
    die "the install failed or timed out; see install-serial.log"
grep -aq '^BACKOTTER-INSTALL: OK' install-serial.log ||
    die "the install failed; see install-serial.log"

qemu-img snapshot -c fresh-install "$DISK"
[[ $CPUS == 2 && $MEMORY == 2048 ]] || echo "--cpus $CPUS --memory $MEMORY" >vm-run-options
echo "Done: $3/$DISK ($(du -h "$DISK" | cut -f1) on disk), snapshot \"fresh-install\""
