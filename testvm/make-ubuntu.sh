#!/usr/bin/env bash
# Build an Ubuntu Server test guest for BackOtter, with / on ZFS, or for UEFI
# laid out as Ubuntu's installer does by default: an unattended, offline
# "autoinstall" from an official live-server ISO into a qcow2 disk image,
# under QEMU with KVM.  (Linux Mint 22 is built on Ubuntu 24.04, so a 24.04
# guest covers what a Mint restore depends on, minus the desktop.)
#
# Usage: ./make-ubuntu.sh [--arch amd64|arm64] [--uefi] [--zfs-guided | --zfs-enc | --zfs-mirror | --raid | --luks] [--name NAME] VERSION WORK_DIR
#   e.g. ./make-ubuntu.sh 24.04 vms/ubuntu24
#        ./make-ubuntu.sh --zfs-mirror --name ubuntu26-zfsmirror 26.04.1 vms/ubuntu26-zfsmirror
#        ./make-ubuntu.sh --uefi --name ubuntu26-uefi 26.04.1 vms/ubuntu26-uefi
#        ./make-ubuntu.sh --uefi --zfs-guided --name ubuntu26-zfs 26.04.1 vms/ubuntu26-zfs
#        ./make-ubuntu.sh --uefi --zfs-enc --name ubuntu2610-zfsenc 26.10 vms/ubuntu2610-zfsenc
#        ./make-ubuntu.sh --uefi --raid --name ubuntu26-raid 26.04.1 vms/ubuntu26-raid
#        ./make-ubuntu.sh --uefi --luks --name ubuntu26-luks 26.04.1 vms/ubuntu26-luks
#        ./make-ubuntu.sh --uefi --name ubuntu24-uefi 24.04.5 vms/ubuntu24-uefi
#        ./make-ubuntu.sh --uefi --luks --name ubuntu24-luks 24.04.5 vms/ubuntu24-luks
#        ./make-ubuntu.sh --arch arm64 --uefi --name ubuntu26-arm64 26.04.1 vms/ubuntu26-arm64
#
# VERSION is an Ubuntu release or point release (24.04, 24.04.1, ...).
# ubuntu-VERSION-live-server-amd64.iso with its SHA256SUMS and SHA256SUMS.gpg
# is downloaded into WORK_DIR unless already there (from old-releases.ubuntu.com,
# or releases.ubuntu.com for current ones), and checked against Ubuntu's
# signature before use.  Results, in WORK_DIR (NAME is ubuntuN by default,
# N the major version):
#   NAME.qcow2            the guest's 16 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" of the finished install
#   root-password         the password of root and of the user "tester" (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root and as tester
#   install-serial.log    the installer's serial console
#   vm-run-options        with --uefi: "--uefi", how vm-run must boot it;
#                         with --zfs-mirror: "--disk NAME-b.qcow2"; with
#                         --raid: "--uefi --disk NAME-b.qcow2 ... NAME-d.qcow2"
#   NAME-b.qcow2          with --zfs-mirror: the second disk (--raid: NAME-b,
#                         -c and -d.qcow2, three more), each with the snapshot
#   zfs-passphrase        with --zfs-mirror or --zfs-enc: the keystore's
#                         passphrase (mode 600)
#   console-passphrase    with --luks: the LUKS passphrase (mode 600)
#
# The guest, host name NAME: BIOS + MBR, /boot (1 GiB ext4), swap (2 GiB),
# and / on ZFS (pool rpool, dataset rpool/ROOT/ubuntu), 2 GB RAM, no desktop,
# apt pointed at snapshot.ubuntu.com as of the ISO's build date; see
# ubuntu/user-data and ubuntu/storage-zfs.yaml.
#
# --uefi installs for UEFI instead, with the layout Ubuntu's installer picks
# by default (Subiquity's guided "direct" layout, ubuntu/storage-direct.yaml):
# GPT, an EFI system partition, ext4 for /, and a swap file.  It boots through
# shim and GRUB with Secure Boot on: vm-run --uefi.  The installer itself runs
# with Secure Boot off, as QEMU's -kernel boot has no shim to vouch for the
# kernel; the guest's NVRAM boot entries aren't kept, so each boot starts from
# EFI/BOOT/BOOTX64.EFI, as on a new machine.
#
# --zfs-guided lays the disk out as Subiquity's guided ZFS install does by
# itself (ubuntu/storage-zfs-guided.yaml): bpool for /boot, with GRUB's
# feature set (compatibility=grub2), rpool for the rest, swap, and on UEFI
# (with --uefi) an EFI system partition.  As Subiquity installs it, it has no
# /etc/zfs/zfs-list.cache, so its boot mounts /boot/efi before bpool's /boot
# hides it; the guest's first vm-update writes the cache
# (update/in-guest.sh), after which /boot/efi mounts over /boot.
#
# --zfs-enc (with --uefi) is Subiquity's guided "ZFS with encryption"
# (ubuntu/storage-zfs-enc.yaml), the layout an Ubuntu desktop install gets
# from "Erase disk and install Ubuntu" with ZFS and encryption (the
# Thinkpad's 26.10, 2026-11-19): rpool natively encrypted, its raw key in
# /run/keystore/rpool/system.key, on ext4 in the LUKS2 volume
# keystore-rpool on the zvol rpool/keystore, which the initramfs (dracut's
# zfs module, Ubuntu's patch) opens with systemd-cryptsetup, asking for the
# passphrase (zfs-passphrase) on the serial console at every boot.
#
# --zfs-mirror makes it two 16 GiB disks instead, with /boot on an mdadm
# RAID 1 across both, swap on both, and rpool a two-way mirror, encrypted as
# Subiquity's "ZFS with encryption" does it: a LUKS keystore volume in the
# pool, whose passphrase (zfs-passphrase) the guest asks for on its console
# at every boot (ubuntu/storage-zfs-mirror.yaml).
#
# --raid (with --uefi) makes it four 16 GiB disks: an EFI system partition on
# each (the first mounted, GRUB installed to all four), and md RAID10 across
# the rest of each, holding LVM with / (ext4) and swap
# (ubuntu/storage-raid.yaml).  The install writes zeros as holes and waits
# for the array's first resync.
#
# --luks (with --uefi) is Subiquity's guided "LVM with encryption", the
# layout an Ubuntu install gets when "Encrypt the LVM group with LUKS" is
# ticked (ubuntu/storage-luks.yaml): GPT, an EFI system partition, /boot
# (ext4) on a partition of its own, and the rest LUKS2 holding the volume
# group ubuntu-vg, whose logical volume ubuntu-lv (ext4) is / and is sized
# by Subiquity's default "scaled" policy, leaving the rest of the group
# free; a swap file.  At every boot the initramfs (dracut's) asks for the
# passphrase (console-passphrase) on the serial console, where vm-update,
# compare.py and HoltTest1 type it.  The group's name, ubuntu-vg, is
# ubuntu26-raid's too, which vm-mount's own names for LVs make no matter.
#
# --arch arm64 (docs/design/arm64.md A5) builds an ARM64 guest on an aarch64
# host (Bigfoot), from ubuntu-VERSION-live-server-arm64.iso (from
# cdimage.ubuntu.com, checked the same way), installed through vm-run (QEMU's
# virt machine, AAVMF without Secure Boot for the install, the ISOs as SCSI
# CDs, no network).  It is always UEFI (--uefi is implied), with --uefi's
# direct layout (the other layouts are refused for now); NAME is
# ubuntuN-arm64 by default and must end in -arm64 (the farm reads a guest's
# architecture from its name).  The consoles are on ttyAMA0 (virt's PL011).  vm-run-options "--uefi" boots it on AAVMF's
# Microsoft-keyed variables with Secure Boot on, through shim and GRUB
# (arm64.md Decision 10), from EFI/BOOT/BOOTAA64.EFI.
#
# Run it with vm-run (and vm-run-options), and look inside it while it's off
# with vm-mount.
#
# Needs: qemu-system-x86_64 with KVM (--arch arm64: qemu-system-aarch64 and
# AAVMF, through vm-run), qemu-img, xorriso, gpg, gpgv, openssl,
# python3 with yaml, wget.  Runs as an ordinary user in the kvm group.

set -euo pipefail

DISK_SIZE=16G
MEMORY=2048
# "Ubuntu CD Image Automatic Signing Key (2012) <cdimage@ubuntu.com>"
CD_KEY=843938DF228D22F7B3742BC0D94AA3F0EFE21092
INSTALL_TIMEOUT=2400

here=$(dirname "$(realpath "$0")")
die() { echo "make-ubuntu: $*" >&2; exit 1; }

firmware=bios name="" mirror=no guided=no zfsenc=no raid=no luks=no arch=amd64
while [[ $# -gt 0 ]]; do
    case $1 in
        --arch) arch=${2:-}; shift 2 || die "--arch takes amd64 or arm64" ;;
        --uefi) firmware=uefi; shift ;;
        --zfs-mirror) mirror=yes; shift ;;
        --zfs-guided) guided=yes; shift ;;
        --zfs-enc) zfsenc=yes; shift ;;
        --raid) raid=yes; shift ;;
        --luks) luks=yes; shift ;;
        --name) name=$2; shift 2 ;;
        -*) die "unknown option $1" ;;
        *) break ;;
    esac
done
[[ $# -eq 2 ]] || die "usage: $0 [--arch amd64|arm64] [--uefi] [--zfs-guided | --zfs-enc | --zfs-mirror | --raid | --luks] [--name NAME] VERSION WORK_DIR"
case $arch in
    amd64) ;;
    arm64)
        [[ $(uname -m) == aarch64 ]] || die "--arch arm64 builds on an aarch64 host (Bigfoot), not on $(uname -m)"
        [[ $mirror == no ]] || die "--zfs-mirror is for BIOS only, and an arm64 guest is UEFI"
        [[ $guided == no && $zfsenc == no && $raid == no && $luks == no ]] || die "--arch arm64 builds the direct layout only, for now"
        firmware=uefi ;;
    *) die "--arch takes amd64 or arm64, not '$arch'" ;;
esac
[[ $raid == yes && $firmware != uefi ]] && die "--raid is for UEFI only (with --uefi)"
[[ $raid == yes && ($mirror == yes || $guided == yes) ]] && die "--raid is a layout of its own"
[[ $firmware == uefi && $mirror == yes ]] && die "--zfs-mirror is for BIOS only"
[[ $guided == yes && $mirror == yes ]] && die "--zfs-guided and --zfs-mirror are two layouts"
[[ $luks == yes && $firmware != uefi ]] && die "--luks is for UEFI only (with --uefi)"
[[ $luks == yes && ($mirror == yes || $guided == yes || $raid == yes) ]] && die "--luks is a layout of its own"
[[ $zfsenc == yes && $firmware != uefi ]] && die "--zfs-enc is for UEFI only (with --uefi)"
[[ $zfsenc == yes && ($mirror == yes || $guided == yes || $raid == yes || $luks == yes) ]] && die "--zfs-enc is a layout of its own"
version=$1
[[ $version =~ ^[0-9]{2}\.[0-9]{2}(\.[0-9]+)?$ ]] || die "VERSION looks like 24.04 or 24.04.1, not '$version'"
release=$(cut -d. -f1-2 <<<"$version")
major=${version%%.*}
ISO=ubuntu-$version-live-server-amd64.iso
guest_name=${name:-ubuntu$major}
if [[ $arch == arm64 ]]; then
    ISO=ubuntu-$version-live-server-arm64.iso
    guest_name=${name:-ubuntu$major-arm64}
    [[ $guest_name == *-arm64 ]] || die "an arm64 guest's name ends in -arm64, not '$guest_name'"
fi
DISK=$guest_name.qcow2
storage=zfs
[[ $firmware == uefi ]] && storage=direct
[[ $mirror == yes ]] && storage=zfs-mirror
[[ $guided == yes ]] && storage=zfs-guided
[[ $zfsenc == yes ]] && storage=zfs-enc
[[ $raid == yes ]] && storage=raid
[[ $luks == yes ]] && storage=luks
DISK_B=$guest_name-b.qcow2
# The disks after the first: one with --zfs-mirror, three with --raid.
more=()
[[ $mirror == yes ]] && more=("$DISK_B")
[[ $raid == yes ]] && more=("$DISK_B" "$guest_name-c.qcow2" "$guest_name-d.qcow2")
mkdir -p "$2"
cd "$2"
[[ -e $DISK ]] && die "$2/$DISK already exists; move it away to rebuild"

# --- Fetch and verify the ISO -------------------------------------------------------
# Superseded point releases move to old-releases.ubuntu.com.
url=""
bases=("https://releases.ubuntu.com/$release" "https://old-releases.ubuntu.com/releases/$release")
# The arm64 ISOs are on cdimage.ubuntu.com only: a point release's own
# folder, else the release's (which has only its newest point release).
[[ $arch == arm64 ]] && bases=("https://cdimage.ubuntu.com/releases/$version/release"
    "https://cdimage.ubuntu.com/releases/$release/release")
for base in "${bases[@]}"; do
    if wget -q -O - "$base/SHA256SUMS" 2>/dev/null | grep -q " \*$ISO\$"; then url=$base; break; fi
done
[[ -n $url ]] || die "can't find $ISO on ${bases[*]}"
for f in SHA256SUMS SHA256SUMS.gpg "$ISO"; do
    [[ -f $f && ! -f $f.part ]] && continue
    echo "Downloading $url/$f"
    touch "$f.part"
    wget -c -q -O "$f" "$url/$f" || die "could not download $url/$f"
    rm "$f.part"
done
if [[ ! -s ubuntu-cd-key.gpg ]]; then
    # Fetched by full fingerprint, so the keyserver can't substitute a key.
    gnupg=$(mktemp -d)
    GNUPGHOME=$gnupg gpg -q --keyserver hkps://keyserver.ubuntu.com --recv-keys "$CD_KEY"
    GNUPGHOME=$gnupg gpg -q --export "$CD_KEY" >ubuntu-cd-key.gpg
    rm -rf "$gnupg"
fi
gpgv --keyring ./ubuntu-cd-key.gpg SHA256SUMS.gpg SHA256SUMS 2>/dev/null ||
    die "SHA256SUMS is not signed by the Ubuntu CD key"
grep " \*$ISO\$" SHA256SUMS | sha256sum -c --quiet - || die "$ISO does not match SHA256SUMS"

# --- Installer kernel and initrd, and the answers on a CIDATA disc ---------------
work=$(mktemp -d)
# Files and directories extracted from the ISO are read-only.
trap 'chmod -R u+w "$work"; rm -rf "$work"' EXIT
xorriso -osirrox on -indev "$ISO" \
    -extract /casper/vmlinuz "$work/vmlinuz" \
    -extract /casper/initrd "$work/initrd" \
    -extract /.disk/info "$work/info" 2>/dev/null ||
    die "$ISO lacks /casper/vmlinuz, /casper/initrd or /.disk/info"
# The ISO's build date, e.g. "... Release amd64 (20240423)", picks the snapshot.
build_date=$(grep -oE '\([0-9]{8}(\.[0-9]+)?\)' "$work/info" | tr -d '()' | cut -d. -f1)
[[ -n $build_date ]] || die "no build date in the ISO's .disk/info"
snapshot=${build_date}T235959Z

umask 077
password=$(openssl rand -base64 18)
printf '%s\n' "$password" >root-password
hash=$(printf '%s' "$password" | openssl passwd -6 -stdin)
# Letters and digits only, so it needs no quoting anywhere.
[[ $mirror == yes || $zfsenc == yes ]] && openssl rand -base64 24 | tr -dc 'A-Za-z0-9' >zfs-passphrase
[[ $luks == yes ]] && openssl rand -base64 24 | tr -dc 'A-Za-z0-9' >console-passphrase
[[ -e id_ed25519 ]] || ssh-keygen -q -t ed25519 -N '' -C "root@$guest_name test guest" -f id_ed25519
umask 022

mkdir "$work/cidata"
late=$here/ubuntu/storage-$storage-late.yaml
[[ -f $late ]] || late=/dev/null
passphrase=$(cat zfs-passphrase console-passphrase 2>/dev/null || true)
sed -e "s|@HOSTNAME@|$guest_name|" -e "s|@PASSWORD_HASH@|$hash|g" \
    -e "s|@AUTHORIZED_KEY@|$(cat id_ed25519.pub)|g" -e "s|@SNAPSHOT@|$snapshot|g" \
    -e "/^@STORAGE@\$/{r $here/ubuntu/storage-$storage.yaml" -e d -e '}' \
    -e "/^@STORAGE_LATE@\$/{r $late" -e d -e '}' \
    "$here/ubuntu/user-data" >"$work/cidata/user-data"
# The storage files' own settings: sed's r inserts text after its edits.
# -i.bak, not a bare -i: BSD sed would take the next word as the suffix.
sed -i.bak "s|@PASSPHRASE@|$passphrase|g" "$work/cidata/user-data"
rm -f "$work/cidata/user-data.bak"
# arm64: the serial console is virt's PL011.
if [[ $arch == arm64 ]]; then
    sed -i.bak 's/console=ttyS0,115200n8/console=ttyAMA0,115200n8/g' "$work/cidata/user-data"
    rm -f "$work/cidata/user-data.bak"
    ! grep -q ttyS0 "$work/cidata/user-data" || die "user-data still names ttyS0; fix the arm64 arm's sed"
fi
if grep -n '@[A-Z_]\+@' "$work/cidata/user-data"; then die "user-data placeholders left unfilled"; fi
# cloud-init quietly ignores user-data it can't parse, and the installer then
# waits for answers until the timeout; catch that here.
python3 -c '
import sys, yaml
config = yaml.safe_load(open(sys.argv[1]))
assert isinstance(config, dict) and "autoinstall" in config, "no autoinstall: section"
' "$work/cidata/user-data" || die "ubuntu/user-data is not valid (needs python3-yaml to check)"
: >"$work/cidata/meta-data"
xorriso -as mkisofs -quiet -o "$work/cidata.iso" -V CIDATA -J -r "$work/cidata" 2>"$work/xorriso.log" ||
    { cat "$work/xorriso.log" >&2; die "could not make the CIDATA ISO"; }

# --- Install, with no network: everything comes from the ISO -----------------------
machine=(-machine pc)
if [[ $firmware == uefi && $arch == amd64 ]]; then
    # OVMF without Secure Boot, and a variable store thrown away afterwards.
    cp /usr/share/OVMF/OVMF_VARS_4M.fd "$work/vars.fd"
    machine=(-machine q35
        -drive if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd
        -drive "if=pflash,format=raw,unit=1,file=$work/vars.fd")
fi
qemu-img create -q -f qcow2 "$DISK" "$DISK_SIZE"
# --raid: md's first resync writes every member whole, so zeros as holes.
zeros=""
[[ $raid == yes ]] && zeros=,detect-zeroes=on
disks=(-drive "file=$DISK,if=virtio,format=qcow2$zeros")
for d in "${more[@]}"; do
    qemu-img create -q -f qcow2 "$d" "$DISK_SIZE"
    disks+=(-drive "file=$d,if=virtio,format=qcow2$zeros")
done
echo "Installing; the installer's console goes to $2/install-serial.log"
if [[ $arch == arm64 ]]; then
    # Through vm-run, with the aarch64 host's machine (virt, -cpu host, AAVMF
    # without Secure Boot on a fresh variable store, the ISO a SCSI CD),
    # pinning and job_slice; no network card at all (--qemu-options' -nic
    # none), and the CIDATA disc a second SCSI CD on a controller of its own.
    echo "-nic none" >"$work/qemu-options"
    timeout "$INSTALL_TIMEOUT" "$here/vm-run" --uefi --no-secure-boot --memory "$MEMORY" \
        --qemu-options "$work/qemu-options" --serial-log install-serial.log --cdrom "$ISO" \
        "$DISK" -- \
        -drive "if=none,id=cidata,file=$work/cidata.iso,media=cdrom,readonly=on" \
        -device virtio-scsi-pci,id=cidatascsi -device scsi-cd,drive=cidata,bus=cidatascsi.0 \
        -kernel "$work/vmlinuz" -initrd "$work/initrd" \
        -append "autoinstall console=tty0 console=ttyAMA0,115200n8" -no-reboot ||
        die "the install failed or timed out; see install-serial.log"
else
timeout "$INSTALL_TIMEOUT" qemu-system-x86_64 \
    -enable-kvm -cpu host -smp 2 -m "$MEMORY" "${machine[@]}" \
    "${disks[@]}" \
    -drive "file=$ISO,media=cdrom,readonly=on" \
    -drive "file=$work/cidata.iso,media=cdrom,readonly=on" \
    -nic none \
    -kernel "$work/vmlinuz" -initrd "$work/initrd" \
    -append "autoinstall console=tty0 console=ttyS0,115200n8" \
    -display none -serial file:install-serial.log -monitor none -no-reboot ||
    die "the install failed or timed out; see install-serial.log"
fi
# The installer only powers off at the very end (an error waits for an answer
# instead, until the timeout), but check that a system was written.
[[ $(qemu-img info --output=json "$DISK" | python3 -c 'import json, sys; print(json.load(sys.stdin)["actual-size"])') -gt 500000000 ]] ||
    die "the disk is nearly empty; see install-serial.log"

[[ $firmware == uefi ]] && echo "--uefi" >vm-run-options
[[ $mirror == yes ]] && echo "--disk $DISK_B" >vm-run-options
if [[ $raid == yes ]]; then
    { printf -- '--uefi'; printf -- ' --disk %s' "${more[@]}"; echo; } >vm-run-options
fi
qemu-img snapshot -c fresh-install "$DISK"
for d in "${more[@]}"; do qemu-img snapshot -c fresh-install "$d"; done
echo "Done: $2/$DISK ($(du -h "$DISK" | cut -f1) on disk), snapshot \"fresh-install\""
