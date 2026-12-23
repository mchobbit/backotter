#!/usr/bin/env bash
# Build a Rocky Linux test guest for BackOtter (Rocky is a rebuild of Red Hat
# Enterprise Linux): an unattended Kickstart install from an official minimal
# ISO into a qcow2 disk image, under QEMU with KVM.
#
# Usage: ./make-rocky.sh [--lvm | --thinlvm | --raid5] VERSION WORK_DIR
#   e.g. ./make-rocky.sh 10.0 vms/rocky10
#        ./make-rocky.sh --lvm 10.0 vms/rocky10-lvm
#        ./make-rocky.sh --thinlvm 10.0 vms/rocky10-thinlvm
#        ./make-rocky.sh --raid5 10.0 vms/rocky10-raid5
#
# VERSION is a Rocky release in https://dl.rockylinux.org/vault/rocky/.
# Rocky-VERSION-x86_64-minimal.iso with the release's CHECKSUM and
# CHECKSUM.asc is downloaded into WORK_DIR unless already there, and checked
# against the release key's signature before use.  Results, in WORK_DIR (N is
# the major version):
#   rockyN.qcow2          the guest's 16 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" of the finished install
#   root-password         root's password (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root
#   install-serial.log    the installer's serial console
#
# The guest, host name rockyN: BIOS + MBR, /boot (1 GiB), swap (2 GiB),
# / (the rest), all XFS, 2 GB RAM, no desktop, its repositories pinned to the
# vault's copy of VERSION; see rocky/ks.cfg.  --lvm: rockyN-lvm instead (its
# disk rockyN-lvm.qcow2), laid out as the installer does by itself
# (autopart --type=lvm: on BIOS, GPT with a BIOS boot partition, /boot XFS,
# and volume group rl_rockyN-lvm with / XFS and swap).  --thinlvm:
# rockyN-thinlvm, the installer's thin layout (autopart --type=thinp: the
# same GPT, BIOS boot partition and /boot XFS, and volume group
# rl_rockyN-thinlvm with a thin pool holding / XFS as a thin LV, and swap
# beside it), with device-mapper-persistent-data so the initramfs can
# check the pool (rocky/storage-thinlvm.ks).  Rocky 10 needs an x86-64-v3
# CPU (AVX2 and friends).  --raid5: rockyN-raid5, on three 16 GiB disks
# (rockyN-raid5.qcow2, -b and -c, each with the snapshot; vm-run-options
# gives vm-run the other two): MBR on each, /boot (XFS) on md RAID1 across
# all three, and md RAID5 across the rest of each holding volume group
# rl_rockyN-raid5 with / (XFS) and swap (rocky/storage-raid5.ks).  The
# install writes zeros as holes and waits for the arrays' first resync.
# Run it with vm-run, and look inside it while it's off
# with vm-mount.
#
# Needs: qemu-system-x86_64 with KVM, qemu-img, xorriso, gpg, gpgv, openssl,
# python3, wget.  Runs as an ordinary user in the kvm group.

set -euo pipefail

DISK_SIZE=16G
MEMORY=2048
# Rocky's release keys, per https://rockylinux.org/resources/gpg-key-info
declare -A RELEASE_KEYS=(
    [10]=FC226859C0860BF0DDB95B085B106C736FEDFC85   # Release Engineering (Rocky Linux 10)
)
INSTALL_TIMEOUT=1800

here=$(dirname "$(realpath "$0")")
die() { echo "make-rocky: $*" >&2; exit 1; }

lvm=no thinlvm=no raid5=no
while [[ ${1:-} == --* ]]; do
    case $1 in
        --lvm) lvm=yes ;;
        --thinlvm) thinlvm=yes ;;
        --raid5) raid5=yes ;;
        *) die "unknown option $1" ;;
    esac
    shift
done
[[ $# -eq 2 ]] || die "usage: $0 [--lvm | --thinlvm | --raid5] VERSION WORK_DIR"
[[ $lvm$thinlvm$raid5 == *yes*yes* ]] && die "--lvm, --thinlvm and --raid5 are three layouts; pick one"
version=$1
[[ $version =~ ^[0-9]+\.[0-9]+$ ]] || die "VERSION looks like 10.0, not '$version'"
major=${version%%.*}
key_fpr=${RELEASE_KEYS[$major]:-}
[[ -n $key_fpr ]] || die "no release key known for Rocky $major; add it to RELEASE_KEYS"
ISO=Rocky-$version-x86_64-minimal.iso
guest_name=rocky$major
[[ $lvm == yes ]] && guest_name=rocky$major-lvm
[[ $thinlvm == yes ]] && guest_name=rocky$major-thinlvm
[[ $raid5 == yes ]] && guest_name=rocky$major-raid5
DISK=$guest_name.qcow2
# --raid5: the two disks after the first.
more=()
[[ $raid5 == yes ]] && more=("$guest_name-b.qcow2" "$guest_name-c.qcow2")
mkdir -p "$2"
cd "$2"
[[ -e $DISK ]] && die "$2/$DISK already exists; move it away to rebuild"

# --- Fetch and verify the ISO -------------------------------------------------------
url=https://dl.rockylinux.org/vault/rocky/$version/isos/x86_64
for f in CHECKSUM CHECKSUM.asc "$ISO"; do
    [[ -f $f && ! -f $f.part ]] && continue
    echo "Downloading $url/$f"
    touch "$f.part"
    wget -c -q -O "$f" "$url/$f" || die "could not download $url/$f"
    rm "$f.part"
done
if [[ ! -s rocky-release-key.gpg ]]; then
    wget -q -O - "https://dl.rockylinux.org/pub/rocky/RPM-GPG-KEY-Rocky-$major" |
        gpg --dearmor >rocky-release-key.gpg
fi
# The key came over HTTPS from Rocky's server; it must also be the one Rocky
# publishes the fingerprint of.
got=$(gpg --show-keys --with-colons rocky-release-key.gpg 2>/dev/null | awk -F: '/^fpr/ { print $10; exit }')
[[ $got == "$key_fpr" ]] || die "release key fingerprint is $got, expected $key_fpr"
gpgv --keyring ./rocky-release-key.gpg CHECKSUM.asc CHECKSUM 2>/dev/null ||
    die "CHECKSUM is not signed by the Rocky $major release key"
grep -E "^SHA256 \($ISO\) = " CHECKSUM | sha256sum -c --quiet - || die "$ISO does not match CHECKSUM"

# --- Installer kernel, initrd and stage-2 location --------------------------------
work=$(mktemp -d)
server=""
# Files and directories extracted from the ISO are read-only.
cleanup() { [[ -n $server ]] && kill "$server" 2>/dev/null; chmod -R u+w "$work"; rm -rf "$work"; }
trap cleanup EXIT
xorriso -osirrox on -indev "$ISO" \
    -extract /images/pxeboot/vmlinuz "$work/vmlinuz" \
    -extract /images/pxeboot/initrd.img "$work/initrd.img" \
    -extract /EFI/BOOT/grub.cfg "$work/grub.cfg" 2>/dev/null ||
    die "$ISO lacks /images/pxeboot/{vmlinuz,initrd.img} or /EFI/BOOT/grub.cfg"
# The installer finds its second stage by the ISO's volume label.
stage2=$(grep -oE 'inst\.stage2=hd:LABEL=[^ ]+' "$work/grub.cfg" | head -n 1)
[[ -n $stage2 ]] || die "no inst.stage2= in the ISO's grub.cfg"

umask 077
password=$(openssl rand -base64 18)
printf '%s\n' "$password" >root-password
hash=$(printf '%s' "$password" | openssl passwd -6 -stdin)
[[ -e id_ed25519 ]] || ssh-keygen -q -t ed25519 -N '' -C "root@$guest_name test guest" -f id_ed25519
umask 022

mkdir "$work/www"
sed -e "s|@HOSTNAME@|$guest_name|" -e "s|@ROOT_PASSWORD_HASH@|$hash|" \
    -e "s|@AUTHORIZED_KEY@|$(cat id_ed25519.pub)|" -e "s|@VERSION@|$version|g" \
    "$here/rocky/ks.cfg" >"$work/www/ks.cfg"
if [[ $lvm == yes ]]; then
    awk '/^zerombr$/ { skip = 1; print; print "clearpart --all --initlabel --drives=vda"; print "autopart --type=lvm"; next }
         skip && /^# PARTITIONING-END$/ { skip = 0; next }
         !skip' "$work/www/ks.cfg" >"$work/www/ks.lvm" && mv "$work/www/ks.lvm" "$work/www/ks.cfg"
    grep -q '^autopart --type=lvm$' "$work/www/ks.cfg" && ! grep -q '^part ' "$work/www/ks.cfg" ||
        die "ks.cfg's partitioning not replaced"
fi
if [[ $thinlvm == yes ]]; then
    # The lines from zerombr to PARTITIONING-END give way to
    # storage-thinlvm.ks; thin_check and friends join the packages.
    awk -v f="$here/rocky/storage-thinlvm.ks" '/^zerombr$/ { skip = 1; while ((getline l < f) > 0) print l; next }
         skip && /^# PARTITIONING-END$/ { skip = 0; next }
         !skip
         /^@\^minimal-environment$/ { print "device-mapper-persistent-data" }' "$work/www/ks.cfg" >"$work/www/ks.thin" &&
        mv "$work/www/ks.thin" "$work/www/ks.cfg"
    grep -q '^autopart --type=thinp$' "$work/www/ks.cfg" && ! grep -q '^part ' "$work/www/ks.cfg" &&
        grep -q '^device-mapper-persistent-data$' "$work/www/ks.cfg" ||
        die "ks.cfg's partitioning not replaced"
fi
if [[ $raid5 == yes ]]; then
    # The lines from zerombr to PARTITIONING-END give way to storage-raid5.ks.
    awk -v f="$here/rocky/storage-raid5.ks" '/^zerombr$/ { skip = 1; while ((getline l < f) > 0) print l; next }
         skip && /^# PARTITIONING-END$/ { skip = 0; next }
         !skip' "$work/www/ks.cfg" >"$work/www/ks.raid5"
    sed -e "s|@HOSTNAME@|$guest_name|g" "$work/www/ks.raid5" >"$work/www/ks.cfg"
    grep -q '^raid pv.01 --level=5 ' "$work/www/ks.cfg" && ! grep -q '^part / ' "$work/www/ks.cfg" ||
        die "ks.cfg's partitioning not replaced"
fi
if grep -n '@[A-Z_]\+@' "$work/www/ks.cfg"; then die "ks.cfg placeholders left unfilled"; fi

# Serve ks.cfg to the guest only: QEMU's user-mode network maps 10.0.2.2 in
# the guest to the host's 127.0.0.1.
port=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
python3 -m http.server --bind 127.0.0.1 --directory "$work/www" "$port" >"$work/http.log" 2>&1 &
server=$!

# --- Install --------------------------------------------------------------------------
qemu-img create -q -f qcow2 "$DISK" "$DISK_SIZE"
# --raid5: md's first resync writes every member whole, so zeros as holes.
zeros=""
[[ $raid5 == yes ]] && zeros=,detect-zeroes=on
disks=(-drive "file=$DISK,if=virtio,format=qcow2$zeros")
for d in "${more[@]}"; do
    qemu-img create -q -f qcow2 "$d" "$DISK_SIZE"
    disks+=(-drive "file=$d,if=virtio,format=qcow2$zeros")
done
echo "Installing; the installer's console goes to $2/install-serial.log"
timeout "$INSTALL_TIMEOUT" qemu-system-x86_64 \
    -enable-kvm -cpu host -smp 2 -m "$MEMORY" -machine pc \
    "${disks[@]}" \
    -drive "file=$ISO,media=cdrom,readonly=on" \
    -nic user,model=virtio-net-pci \
    -kernel "$work/vmlinuz" -initrd "$work/initrd.img" \
    -append "$stage2 inst.ks=http://10.0.2.2:$port/ks.cfg inst.text console=tty0 console=ttyS0,115200n8" \
    -display none -serial file:install-serial.log -monitor none -no-reboot ||
    die "the install failed or timed out; see install-serial.log"
# Kickstart's poweroff only comes at the very end (a failed step waits for an
# answer instead, until the timeout), but check that a system was written.
[[ $(qemu-img info --output=json "$DISK" | python3 -c 'import json, sys; print(json.load(sys.stdin)["actual-size"])') -gt 500000000 ]] ||
    die "the disk is nearly empty; see install-serial.log"

if [[ $raid5 == yes ]]; then
    { printf -- '--disk %s ' "${more[@]}" | sed 's/ $//'; echo; } >vm-run-options
fi
qemu-img snapshot -c fresh-install "$DISK"
for d in "${more[@]}"; do qemu-img snapshot -c fresh-install "$d"; done
echo "Done: $2/$DISK ($(du -h "$DISK" | cut -f1) on disk), snapshot \"fresh-install\""
