#!/usr/bin/env bash
# Build a Fedora Server test guest for BackOtter: an unattended Kickstart
# install from an official Server DVD into a qcow2 disk image, under QEMU with
# KVM.  / is btrfs, laid out the way Fedora's installer does it.
#
# Usage: ./make-fedora.sh [--arch amd64|arm64] [--uefi [--raid] | --ostree IMAGE] [--name NAME] RELEASE WORK_DIR
#   e.g. ./make-fedora.sh 44-1.7 vms/fedora44
#        ./make-fedora.sh --uefi --name fedora44-uefi 44-1.7 vms/fedora44-uefi
#        ./make-fedora.sh --uefi --raid --name fedora44-raid 44-1.7 vms/fedora44-raid
#        ./make-fedora.sh --ostree quay.io/fedora/fedora-kinoite:44 --name kinoite44 44-1.7 vms/kinoite44
#        ./make-fedora.sh --ostree quay.io/fedora/fedora-kinoite:45 --name kinoite45 45-1.4 vms/kinoite45
#        ./make-fedora.sh --arch arm64 --uefi --name fedora44-arm64 44-1.7 vms/fedora44-arm64
#
# RELEASE is a Fedora release and compose number, as in the ISO's name
# (Fedora-Server-dvd-x86_64-RELEASE.iso).  The ISO and its CHECKSUM file are
# downloaded into WORK_DIR unless already there (from dl.fedoraproject.org,
# or the archive for older releases), and checked against the release key's
# signature before use.  Results, in WORK_DIR (NAME is fedoraN by default,
# N the release number):
#   NAME.qcow2            the guest's 16 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" of the finished install
#   root-password         root's password (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root
#   install-serial.log    the installer's serial console
#   vm-run-options        with --uefi: "--uefi", how vm-run must boot it
#                         (with --raid, and "--disk NAME-b.qcow2")
#   NAME-b.qcow2          with --raid: the second disk, snapshot "fresh-install"
#   NAME.digest           with --ostree: the image installed, by digest
#   first-boot-serial.log, second-boot-serial.log
#                         with --ostree: the serial consoles of the two boots
#                         that make the second deployment
#
# The guest, host name NAME: BIOS + MBR, /boot (1 GiB ext4), swap (2 GiB),
# and btrfs for the rest (subvolumes root and home), 2 GB RAM, the Fedora
# Server package set, no desktop, update repositories turned off; see
# fedora/ks.cfg and fedora/storage-bios.ks.
#
# --uefi installs for UEFI instead, the disk laid out by Anaconda's own
# automatic partitioning with btrfs chosen: GPT with an EFI system partition,
# /boot (XFS) and a btrfs volume compressed with zstd, swap on zram only
# (fedora/storage-uefi.ks).  It boots through shim and GRUB with Secure Boot
# on: vm-run --uefi.  The installer itself runs with Secure Boot off, as
# QEMU's -kernel boot has no shim to vouch for the kernel; the guest's NVRAM
# boot entries aren't kept, so each boot starts from EFI/BOOT/BOOTX64.EFI, as
# on a new machine.
#
# --raid (with --uefi) makes it two 16 GiB disks, everything mirrored:
# /boot/efi on md RAID1 with metadata 1.0, /boot on md RAID1, and / on btrfs
# RAID1 across a partition on each disk (fedora/storage-raid.ks).  The
# install writes zeros as holes and waits for the arrays' first resync.
#
# --ostree IMAGE installs a Fedora atomic desktop instead (Kinoite,
# Silverblue): the same Anaconda from the Server DVD, whose payload is the
# bootable container IMAGE (REGISTRY/REPO:TAG), pulled inside the guest over
# QEMU's user network, so the host needs no container tools.  The tag is
# resolved to its digest first, recorded in NAME.digest, and the install
# takes IMAGE@sha256:DIGEST (fedora/ks-ostree.cfg).  The disk (32 GiB; 4 GB
# RAM) is laid out like the Thinkpad's Bazzite: GPT, ESP at /boot/efi, ext4
# /boot, btrfs subvolumes root, home and var (fedora/storage-ostree.ks).  It
# boots through shim and GRUB with Secure Boot off, as the Thinkpad does
# (vm-run-options): with it on, bootupd's bootloader-update.service fails at
# every boot, as OVMF's db lacks Microsoft's 2023 UEFI CA.  Two
# boots after the install leave two deployments, as the Thinkpad has: the
# first points the deployment's origin at IMAGE's tag in place (bootc switch
# --mutate-in-place: no new deployment, and later updates follow the tag)
# and stages a second deployment of the same commit with one more kernel
# argument, bko.rollback=1; the second boots that one (serial 1, the
# default; serial 0 is the rollback) and writes /etc/bko-deployment in it.
#
# --arch arm64 (docs/design/arm64.md A5) builds an ARM64 guest on an aarch64
# host (Bigfoot), from Fedora-Server-dvd-aarch64-RELEASE.iso (checked the
# same way), installed through vm-run (QEMU's virt machine, AAVMF without
# Secure Boot, the DVD as a SCSI CD).  It is always --uefi's layout (--uefi
# is implied; --raid and --ostree are refused for now); NAME is
# fedoraN-arm64 by default and must end in -arm64 (the farm reads a guest's
# architecture from its name).  The consoles are on ttyAMA0 (virt's PL011),
# and mcelog, x86's, is not excluded (aarch64 has none).  vm-run-options:
# "--uefi --no-secure-boot" (arm64.md Decision 10: Secure Boot on
# ubuntu26-arm64 only); it boots through shim and GRUB from
# EFI/BOOT/BOOTAA64.EFI.
#
# Run it with vm-run (and vm-run-options), and look inside it while it's off
# with vm-mount.
#
# Needs: qemu-system-x86_64 with KVM (--arch arm64: qemu-system-aarch64 and
# AAVMF, through vm-run), qemu-img, xorriso, gpg, gpgv, openssl,
# python3, wget, ssh.  Runs as an ordinary user in the kvm group.

set -euo pipefail

DISK_SIZE=16G
MEMORY=2048
# Fedora's release keys, per https://fedoraproject.org/security/
declare -A RELEASE_KEYS=(
    [44]=36F612DCF27F7D1A48A835E4DBFCF71C6D9F90A6   # Fedora (44)
    [45]=4F50A6114CD5C6976A7F1179655A4B02F577861E   # Fedora (45)
)
INSTALL_TIMEOUT=2400
BOOT_TIMEOUT=900

here=$(dirname "$(realpath "$0")")
die() { echo "make-fedora: $*" >&2; exit 1; }

firmware=bios name="" raid=no image="" arch=amd64
while [[ $# -gt 0 ]]; do
    case $1 in
        --arch) arch=${2:-}; shift 2 || die "--arch takes amd64 or arm64" ;;
        --uefi) firmware=uefi; shift ;;
        --raid) raid=yes; shift ;;
        --ostree) image=$2; shift 2 ;;
        --name) name=$2; shift 2 ;;
        -*) die "unknown option $1" ;;
        *) break ;;
    esac
done
[[ $# -eq 2 ]] || die "usage: $0 [--arch amd64|arm64] [--uefi [--raid] | --ostree IMAGE] [--name NAME] RELEASE WORK_DIR"
case $arch in
    amd64) ;;
    arm64)
        [[ $(uname -m) == aarch64 ]] || die "--arch arm64 builds on an aarch64 host (Bigfoot), not on $(uname -m)"
        [[ $raid == no && -z $image ]] || die "--arch arm64 builds --uefi's layout only, for now (no --raid or --ostree)"
        firmware=uefi ;;
    *) die "--arch takes amd64 or arm64, not '$arch'" ;;
esac
[[ $raid == yes && $firmware != uefi ]] && die "--raid is for UEFI only (with --uefi)"
if [[ -n $image ]]; then
    [[ $raid == no ]] || die "--ostree and --raid don't go together"
    [[ $image =~ ^[a-z0-9.-]+\.[a-z]+(:[0-9]+)?/[a-z0-9._/-]+:[A-Za-z0-9._-]+$ ]] ||
        die "--ostree takes REGISTRY/REPO:TAG, e.g. quay.io/fedora/fedora-kinoite:44, not '$image'"
    firmware=uefi DISK_SIZE=32G MEMORY=4096 INSTALL_TIMEOUT=5400
fi
release=$1
[[ $release =~ ^([0-9]+)-[0-9]+\.[0-9]+$ ]] || die "RELEASE looks like 44-1.7, not '$release'"
major=${BASH_REMATCH[1]}
key_fpr=${RELEASE_KEYS[$major]:-}
[[ -n $key_fpr ]] || die "no release key known for Fedora $major; add it to RELEASE_KEYS"
fedarch=x86_64
[[ $arch == arm64 ]] && fedarch=aarch64
ISO=Fedora-Server-dvd-$fedarch-$release.iso
SUMS=Fedora-Server-$major-${release#*-}-$fedarch-CHECKSUM
guest_name=${name:-fedora$major}
if [[ $arch == arm64 ]]; then
    guest_name=${name:-fedora$major-arm64}
    [[ $guest_name == *-arm64 ]] || die "an arm64 guest's name ends in -arm64, not '$guest_name'"
fi
DISK=$guest_name.qcow2
DISK_B=$guest_name-b.qcow2
storage=$firmware
[[ $raid == yes ]] && storage=raid
[[ -n $image ]] && storage=ostree
mkdir -p "$2"
cd "$2"
[[ -e $DISK ]] && die "$2/$DISK already exists; move it away to rebuild"

# --- Fetch and verify the ISO -------------------------------------------------------
url=""
for base in "https://dl.fedoraproject.org/pub/fedora/linux/releases/$major/Server/$fedarch/iso" \
            "https://archives.fedoraproject.org/pub/archive/fedora/linux/releases/$major/Server/$fedarch/iso"; do
    if wget -q --spider "$base/$SUMS"; then url=$base; break; fi
done
[[ -n $url ]] || die "can't find $SUMS on Fedora's servers"
for f in "$SUMS" "$ISO"; do
    [[ -f $f && ! -f $f.part ]] && continue
    echo "Downloading $url/$f"
    touch "$f.part"
    wget -c -q -O "$f" "$url/$f" || die "could not download $url/$f"
    rm "$f.part"
done
if [[ ! -s fedora-release-key.gpg ]]; then
    gnupg=$(mktemp -d)
    wget -q -O "$gnupg/all.gpg" https://fedoraproject.org/fedora.gpg
    GNUPGHOME=$gnupg gpg -q --import "$gnupg/all.gpg" 2>/dev/null
    GNUPGHOME=$gnupg gpg -q --export "$key_fpr" >fedora-release-key.gpg
    rm -rf "$gnupg"
fi
got=$(gpg --show-keys --with-colons fedora-release-key.gpg 2>/dev/null | awk -F: '/^fpr/ { print $10; exit }')
[[ $got == "$key_fpr" ]] || die "release key fingerprint is '$got', expected $key_fpr"
# The CHECKSUM file is clear-signed: take the checksum only from the signed text.
gpgv --keyring ./fedora-release-key.gpg --output "$SUMS.verified" "$SUMS" 2>/dev/null ||
    die "$SUMS is not signed by the Fedora $major key"
grep -E "^SHA256 \($ISO\) = " "$SUMS.verified" | sha256sum -c --quiet - || die "$ISO does not match $SUMS"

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
stage2=$(grep -oE 'inst\.stage2=hd:LABEL=[^ ]+' "$work/grub.cfg" | head -n 1)
[[ -n $stage2 ]] || die "no inst.stage2= in the ISO's grub.cfg"

umask 077
password=$(openssl rand -base64 18)
printf '%s\n' "$password" >root-password
hash=$(printf '%s' "$password" | openssl passwd -6 -stdin)
[[ -e id_ed25519 ]] || ssh-keygen -q -t ed25519 -N '' -C "root@$guest_name test guest" -f id_ed25519
umask 022

# --- The image's digest (--ostree) -----------------------------------------------
# What IMAGE's tag points at now, from the registry's HTTP API (with an
# anonymous token where the registry wants one): the manifest list's digest,
# which the install then pulls by.
ks=ks.cfg image_url=""
if [[ -n $image ]]; then
    ks=ks-ostree.cfg
    digest=$(python3 -I - "$image" <<'PY'
import json, re, sys, urllib.error, urllib.request
reg, _, rest = sys.argv[1].partition("/")
repo, _, tag = rest.rpartition(":")
url = f"https://{reg}/v2/{repo}/manifests/{tag}"
headers = {"Accept": ", ".join([
    "application/vnd.oci.image.index.v1+json",
    "application/vnd.docker.distribution.manifest.list.v2+json",
    "application/vnd.oci.image.manifest.v1+json",
    "application/vnd.docker.distribution.manifest.v2+json"])}
def head():
    req = urllib.request.Request(url, method="HEAD", headers=headers)
    return urllib.request.urlopen(req, timeout=60)
try:
    r = head()
except urllib.error.HTTPError as e:
    auth = e.headers.get("WWW-Authenticate", "")
    if e.code != 401 or not auth.startswith("Bearer "):
        raise
    p = dict(re.findall(r'(\w+)="([^"]*)"', auth))
    q = f"{p['realm']}?service={p.get('service', '')}&scope=repository:{repo}:pull"
    token = json.load(urllib.request.urlopen(q, timeout=60))
    headers["Authorization"] = "Bearer " + (token.get("token") or token["access_token"])
    r = head()
d = r.headers.get("Docker-Content-Digest", "")
if not re.fullmatch(r"sha256:[0-9a-f]{64}", d):
    sys.exit(f"no digest for {sys.argv[1]} (got {d!r})")
print(d)
PY
    ) || die "can't resolve $image's digest"
    image_url=${image%:*}@$digest
    echo "$image_url" >"$guest_name.digest"
    echo "Installing $image as $image_url"
fi

mkdir "$work/www"
sed -e "s|@HOSTNAME@|$guest_name|" -e "s|@ROOT_PASSWORD_HASH@|$hash|" \
    -e "s|@AUTHORIZED_KEY@|$(cat id_ed25519.pub)|" -e "s|@IMAGE_URL@|$image_url|" \
    -e "/^@STORAGE@\$/{r $here/fedora/storage-$storage.ks" -e d -e '}' "$here/fedora/$ks" >"$work/www/ks.cfg"
if [[ $arch == arm64 ]]; then
    # The serial console is virt's PL011; mcelog is x86's (no package to
    # leave out on aarch64).
    sed -i.bak -e 's/console=ttyS0,115200n8/console=ttyAMA0,115200n8/g' -e '/^-mcelog$/d' "$work/www/ks.cfg"
    rm -f "$work/www/ks.cfg.bak"
    ! grep -qE 'ttyS0|mcelog$' "$work/www/ks.cfg" || die "ks.cfg still names ttyS0 or mcelog; fix the arm64 arm's sed"
fi
if grep -n '@[A-Z_]\+@' "$work/www/ks.cfg"; then die "ks.cfg placeholders left unfilled"; fi

# Serve ks.cfg to the guest only: QEMU's user-mode network maps 10.0.2.2 in
# the guest to the host's 127.0.0.1.
port=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
python3 -m http.server --bind 127.0.0.1 --directory "$work/www" "$port" >"$work/http.log" 2>&1 &
server=$!

# --- Install --------------------------------------------------------------------------
machine=(-machine pc)
if [[ $firmware == uefi && $arch == amd64 ]]; then
    # OVMF without Secure Boot, and a variable store thrown away afterwards.
    cp /usr/share/OVMF/OVMF_VARS_4M.fd "$work/vars.fd"
    machine=(-machine q35
        -drive if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd
        -drive "if=pflash,format=raw,unit=1,file=$work/vars.fd")
fi
qemu-img create -q -f qcow2 "$DISK" "$DISK_SIZE"
disks=(-drive "file=$DISK,if=virtio,format=qcow2")
if [[ $raid == yes ]]; then
    # The arrays' first resync writes every member whole: zeros as holes.
    qemu-img create -q -f qcow2 "$DISK_B" "$DISK_SIZE"
    disks=(-drive "file=$DISK,if=virtio,format=qcow2,detect-zeroes=on"
        -drive "file=$DISK_B,if=virtio,format=qcow2,detect-zeroes=on")
fi
echo "Installing; the installer's console goes to $2/install-serial.log"
if [[ $arch == arm64 ]]; then
    # Through vm-run, with the aarch64 host's machine (virt, -cpu host, AAVMF
    # without Secure Boot on a fresh variable store, the DVD a SCSI CD),
    # pinning and job_slice, and its user network (10.0.2.2 is still this
    # host's 127.0.0.1).
    ssh_port=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
    SSH_PORT=$ssh_port timeout "$INSTALL_TIMEOUT" "$here/vm-run" --uefi --no-secure-boot --memory "$MEMORY" \
        --serial-log install-serial.log --cdrom "$ISO" "$DISK" -- \
        -kernel "$work/vmlinuz" -initrd "$work/initrd.img" \
        -append "$stage2 inst.ks=http://10.0.2.2:$port/ks.cfg inst.text console=tty0 console=ttyAMA0,115200n8" \
        -no-reboot ||
        die "the install failed or timed out; see install-serial.log"
else
timeout "$INSTALL_TIMEOUT" qemu-system-x86_64 \
    -enable-kvm -cpu host -smp 2 -m "$MEMORY" "${machine[@]}" \
    "${disks[@]}" \
    -drive "file=$ISO,media=cdrom,readonly=on" \
    -nic user,model=virtio-net-pci \
    -kernel "$work/vmlinuz" -initrd "$work/initrd.img" \
    -append "$stage2 inst.ks=http://10.0.2.2:$port/ks.cfg inst.text console=tty0 console=ttyS0,115200n8" \
    -display none -serial file:install-serial.log -monitor none -no-reboot ||
    die "the install failed or timed out; see install-serial.log"
fi
[[ $(qemu-img info --output=json "$DISK" | python3 -c 'import json, sys; print(json.load(sys.stdin)["actual-size"])') -gt 500000000 ]] ||
    die "the disk is nearly empty; see install-serial.log"

[[ $firmware == uefi ]] && echo "--uefi" >vm-run-options
[[ $arch == arm64 ]] && echo "--uefi --no-secure-boot" >vm-run-options
[[ $raid == yes ]] && echo "--uefi --disk $DISK_B" >vm-run-options
[[ -n $image ]] && echo "--uefi --no-secure-boot --memory $MEMORY" >vm-run-options

# --- Two deployments (--ostree) ---------------------------------------------------------
# Booted as vm-run boots it (vm-run-options).  Each boot ends in a clean
# poweroff over SSH: ostree-finalize-staged writes a staged deployment only
# then.  fedora/ostree-boots.sh does the work in the guest.
if [[ -n $image ]]; then
    port=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
    ssh_guest() {
        # timeout: QEMU's user network accepts the connection before the
        # guest is up, so ConnectTimeout never fires.
        timeout "${SSH_TIMEOUT:-60}" ssh -i id_ed25519 -p "$port" -o StrictHostKeyChecking=no \
            -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o BatchMode=yes root@127.0.0.1 "$@"
    }
    boot() {  # boot LOG STEP: boot, run ostree-boots.sh STEP IMAGE, power off
        echo "Booting it for '$2'; the console goes to $out/$1"
        # shellcheck disable=SC2046
        SSH_PORT=$port timeout "$BOOT_TIMEOUT" "$here/vm-run" $(<vm-run-options) --serial-log "$1" "$DISK" \
            >"$1.vm-run.log" 2>&1 &
        qemu_pid=$!
        local up=no deadline=$((SECONDS + BOOT_TIMEOUT - 120))
        while (( SECONDS < deadline )); do
            if [[ $(SSH_TIMEOUT=20 ssh_guest uname -n </dev/null 2>/dev/null) == "$guest_name" ]]; then up=yes; break; fi
            kill -0 "$qemu_pid" 2>/dev/null || break
            sleep 10
        done
        [[ $up == yes ]] || die "the guest never answered on SSH; see $out/$1"
        local rc=0
        # Copied first, not run from sh's input, where the commands in it
        # could read the rest of the script.
        ssh_guest 'cat >/run/ostree-boots.sh' <"$here/fedora/ostree-boots.sh" &&
            SSH_TIMEOUT=600 ssh_guest sh /run/ostree-boots.sh "$2" "$image" </dev/null || rc=$?
        ssh_guest systemctl poweroff </dev/null || true
        wait "$qemu_pid" || die "the guest didn't power off in time; see $out/$1"
        qemu_pid=""
        [[ $rc == 0 ]] || die "ostree-boots.sh $2 failed in the guest (exit $rc)"
    }
    out=$PWD qemu_pid=""
    trap '[[ -n $qemu_pid ]] && kill "$qemu_pid" 2>/dev/null; cleanup' EXIT
    boot first-boot-serial.log switch
    boot second-boot-serial.log mark
fi
qemu-img snapshot -c fresh-install "$DISK"
[[ $raid == yes ]] && qemu-img snapshot -c fresh-install "$DISK_B"
echo "Done: $2/$DISK ($(du -h "$DISK" | cut -f1) on disk), snapshot \"fresh-install\""
