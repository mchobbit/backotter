#!/usr/bin/env bash
# Build a Debian 13 test guest for BackOtter whose disk carries what the
# other guests don't, from the host as make-debian-stack.sh does: names and
# labels that are hard to quote, a FAT media byte that isn't 0xf8, LUKS1
# with /boot inside and a key file in the initramfs, a home under /var; or,
# with --4kn, a plain system on a disk of 4096-byte sectors; or, with
# --luks2, the hostile disk with its root on LUKS2.  HoltTest2's family D
# (testvm/test2/classes.json); OtterGrind1 round 4's C-GUESTS.
#
# Usage: sudo ./make-debian-hostile.sh [--4kn | --luks2] WORK_DIR NAME
#   e.g. sudo ./make-debian-hostile.sh vms/debian13-hostile debian13-hostile
#        sudo ./make-debian-hostile.sh --4kn vms/debian13-4kn debian13-4kn
#        sudo ./make-debian-hostile.sh --luks2 /bkoscratch/debian13-hostile-l2-build debian13-hostile-l2
#
# debian13-hostile (default): UEFI with Secure Boot (shim-signed and
# grub-efi-amd64-signed), one GPT disk of DISK_SIZE (9 GiB), 512-byte
# sectors:
#   1  256 MiB  EFI system partition, GPT name "EFI system partition",
#               FAT32 made with mkfs.fat -M 0xf0 (media byte 0xf0, as a
#               floppy's, not the fixed disk's 0xf8), /boot/efi by UUID
#   2    6 GiB  GPT name  say "hi", ok  : LUKS1 (PBKDF2, sha256), the
#               passphrase (console-passphrase) in key slot 0 and the key
#               file /crypto_keyfile.bin (2 KiB of random bytes, mode 000)
#               in slot 1, opened as vda2_crypt: ext4 /, with /boot in it
#   3  512 MiB  GPT name  data, "x"  (ends in a double quote): ext4 /data,
#               mounted by PARTLABEL in fstab, its space as \040
#   4  320 MiB  GPT name  twin : ext4, LABEL same, /srv/a by UUID
#   5  320 MiB  GPT name  twin : XFS, LABEL same, /srv/b by UUID
#   6  512 MiB  GPT name  swap : swap by UUID
# So two partitions share a GPT name and two file systems a label, and
# fstab mounts both pairs by UUID: the source itself is well defined.
# Boot, as Manjaro's Calamares lays it out: GRUB_ENABLE_CRYPTODISK=y, so
# GRUB (its ESP grub.cfg's cryptomount -u) asks for the passphrase once on
# the console, where console-boot.py types console-passphrase ("Enter
# passphrase for hd0,gpt2 (...)"); the initramfs then opens the root with
# the key file, which cryptsetup-initramfs's KEYFILE_PATTERN put in it
# (crypttab: vda2_crypt UUID=... /crypto_keyfile.bin luks,discard), and
# asks nothing.  The keyslots' PBKDF2 iterations are what --iter-time 300
# makes on this host (GRUB's PBKDF2 is slow: a second or two at the prompt).
# The user tester's home is /var/home/tester, and /home is a link to
# var/home (as Fedora's Atomic and openSUSE's MicroOS lay it out).
#
# debian13-hostile-l2 (--luks2): the same disk, but partition 2 is LUKS2,
# its keyslots made with fixed costs so that a comparison can expect exact
# values (R10, the GRUB-read LUKS2 passphrase keyslot):
#   slot 0  the passphrase: argon2id, memory 262144 KiB, 4 threads, time
#           cost 4 (--pbkdf-force-iterations 4), as an installer's first slot
#   slot 1  /crypto_keyfile.bin: PBKDF2 sha256, 100000 iterations (cheap;
#           crypttab names it, the initramfs opens the root with it)
#   slot 2  the passphrase again: PBKDF2 sha256, 400000 iterations, the slot
#           GRUB 2.12 actually opens (it has no argon2: it skips slot 0)
# The build checks each slot with --test-passphrase --key-slot N and every
# keyslot's cost in the header's JSON; the first boot checks the costs
# again and that GRUB has no argon2.mod.  A comparison guest only: built
# under /bkoscratch/debian13-hostile-l2-build (testvm/janitor-rules.tsv),
# never vm-store published, no classes.json entry.
#
# debian13-4kn (--4kn): UEFI with Secure Boot as above, one GPT disk of
# 8 GiB with 4096-byte logical and physical sectors (losetup --sector-size
# 4096 here; vm-run --disk-block-sizes 4096, which QEMU gives the guest as
# virtio-blk-pci logical_block_size=4096,physical_block_size=4096):
#   1  512 MiB  EFI system partition, FAT32 made with mkfs.fat -S 4096,
#               /boot/efi by UUID
#   2    1 GiB  swap by UUID
#   3  the rest ext4 / by UUID
# The image is the same qcow2 as any; only the block size the VM is given
# makes it 4Kn: booted as a 512-byte disk, its GPT (at byte 4096) isn't
# found.
#
# Both: debootstrap trixie (Trust as make-debian-stack.sh's: the Release
# file against the host's debian-archive-keyring, --force-check-sig, every
# package against its checksums; apt in the chroot then against the guest's
# own keyring), the kernel, shim and GRUB on EFI/debian and on the removable
# path EFI/BOOT (what boots: vm-run gives every boot a fresh variable
# store), systemd-networkd (DHCP, IPv4), systemd-resolved, sshd, root logs
# in with a key, python3, a serial console (GRUB's too).
#
# Results, in WORK_DIR: NAME.qcow2 (sparse, with a snapshot "fresh-install"),
# vm-run-options, console-passphrase (debian13-hostile; mode 600),
# root-password, id_ed25519 and .pub, firstboot-serial.log.  The first
# boot, here, checks that it all comes up as meant (every mount, both
# keyslots, the key file in the initramfs, no prompt but GRUB's) and
# rebuilds the initramfs in the guest itself.
#
# Needs: root; debootstrap, debian-archive-keyring, sgdisk, cryptsetup,
# mkfs.ext4, mkfs.xfs, mkfs.vfat, mkswap, qemu-img, qemu-system-x86_64 with
# KVM, OVMF (/usr/share/OVMF), python3, openssl, ssh-keygen, losetup; network
# access.

set -euo pipefail

MEMORY=2048
SUITE=trixie
MIRROR=http://deb.debian.org/debian
SECURITY=http://security.debian.org/debian-security
KEYRING=/usr/share/keyrings/debian-archive-keyring.gpg
FIRST_BOOT_TIMEOUT=1200
ESP_TYPE=EF00 LINUX_TYPE=8300 SWAP_TYPE=8200
# The hostile names, exactly (tests read them from here: keep them one a line).
NAME_ROOT='say "hi", ok'
NAME_DATA='data, "x"'
NAME_TWIN='twin'
LABEL_TWIN='same'
# /data's fstab source: NAME_DATA with its space as \040 (fstab(5)).
FSTAB_DATA='PARTLABEL=data,\040"x"'
# --luks2: the keyslots' costs, checked against `cryptsetup luksDump
# --dump-json-metadata` (stdin) at the build and again at the first boot.
L2_COSTS='
import json, sys
ks = json.load(sys.stdin)["keyslots"]
want = {
    "0": {"type": "argon2id", "time": 4, "memory": 262144, "cpus": 4},
    "1": {"type": "pbkdf2", "hash": "sha256", "iterations": 100000},
    "2": {"type": "pbkdf2", "hash": "sha256", "iterations": 400000},
}
bad = []
if sorted(ks) != sorted(want):
    bad.append("keyslots %s, not %s" % (sorted(ks), sorted(want)))
for n, w in want.items():
    kdf = ks.get(n, {}).get("kdf", {})
    for k, v in w.items():
        if kdf.get(k) != v:
            bad.append("slot %s kdf.%s is %r, not %r" % (n, k, kdf.get(k), v))
for b in bad:
    print("bko-l2-costs: " + b, file=sys.stderr)
sys.exit(1 if bad else 0)
'

here=$(dirname "$(realpath "$0")")
die() { echo "make-debian-hostile: $*" >&2; exit 1; }

kn=no l2=no
case ${1:-} in
    --4kn) kn=yes; shift ;;
    --luks2) l2=yes; shift ;;
esac
[[ ${1:-} != --* ]] || die "usage: $0 [--4kn | --luks2] WORK_DIR NAME"
[[ $# -eq 2 ]] || die "usage: $0 [--4kn | --luks2] WORK_DIR NAME"
name=$2
[[ $name =~ ^[a-z][a-z0-9-]*$ ]] || die "NAME is a host name: lower-case letters, digits and -"
[[ $EUID -eq 0 ]] || die "must run as root"
for t in debootstrap sgdisk cryptsetup mkfs.ext4 mkfs.xfs mkfs.vfat mkswap \
         qemu-img qemu-system-x86_64 python3 losetup openssl ssh-keygen blkid; do
    command -v "$t" >/dev/null || die "needs $t"
done
[[ -s $KEYRING ]] || die "no $KEYRING (debian-archive-keyring)"
for f in OVMF_CODE_4M.secboot.fd OVMF_VARS_4M.ms.fd; do
    [[ -s /usr/share/OVMF/$f ]] || die "no /usr/share/OVMF/$f (ovmf)"
done
if [[ $kn == yes ]]; then SECTOR=4096 DISK_SIZE=8G; else SECTOR=512 DISK_SIZE=9G; fi
if [[ $l2 == yes ]]; then luks_type=LUKS2; else luks_type=LUKS1; fi
mkdir -p "$1"
cd "$1"
work_dir=$(pwd)
disk=$work_dir/$name.qcow2
[[ -e $disk ]] && die "$disk already exists; move it away to rebuild"
owner=${SUDO_USER:-root}

# --- Disk, LUKS, file systems ------------------------------------------------------------
root=/mnt/bko-debian-hostile-$$   # the new system
raw=$work_dir/.$name.raw
dev="" crypt=""
unmount_all() { ! mountpoint -q "$root" || umount -R "$root" || umount -R -l "$root"; }
cleanup() {
    set +e
    unmount_all
    [[ -n $crypt ]] && cryptsetup close "$crypt"
    [[ -n $dev ]] && losetup -d "$dev"
    rm -f "$raw" "$work_dir/.crypto_keyfile.bin"
    rmdir "$root" 2>/dev/null
}
trap cleanup EXIT

truncate -s "$DISK_SIZE" "$raw"
dev=$(losetup --find --show --partscan --sector-size "$SECTOR" "$raw")
[[ $(blockdev --getss "$dev") == "$SECTOR" ]] || die "$dev: logical sector size $(blockdev --getss "$dev"), not $SECTOR"
sgdisk -Z "$dev" >/dev/null 2>&1 || true
if [[ $kn == yes ]]; then
    sgdisk -a 256 \
        -n "1:0:+512M" -t "1:$ESP_TYPE" -c "1:EFI system partition" \
        -n "2:0:+1G" -t "2:$SWAP_TYPE" -c "2:swap" \
        -n "3:0:0" -t "3:$LINUX_TYPE" -c "3:root" "$dev" >/dev/null
    nparts=3
else
    sgdisk \
        -n "1:0:+256M" -t "1:$ESP_TYPE" -c "1:EFI system partition" \
        -n "2:0:+6G" -t "2:$LINUX_TYPE" -c "2:$NAME_ROOT" \
        -n "3:0:+512M" -t "3:$LINUX_TYPE" -c "3:$NAME_DATA" \
        -n "4:0:+320M" -t "4:$LINUX_TYPE" -c "4:$NAME_TWIN" \
        -n "5:0:+320M" -t "5:$LINUX_TYPE" -c "5:$NAME_TWIN" \
        -n "6:0:+512M" -t "6:$SWAP_TYPE" -c "6:swap" "$dev" >/dev/null
    nparts=6
fi
partprobe "$dev" 2>/dev/null || blockdev --rereadpt "$dev" || true
udevadm settle
for _ in 1 2 3 4 5; do [[ -e ${dev}p$nparts ]] && break; sleep 1; done
[[ -e ${dev}p$nparts ]] || die "${dev}p$nparts didn't appear"
# The names as the table holds them (sgdisk -i prints 'Partition name: 'NAME'').
if [[ $kn == no ]]; then
    for want in "2:$NAME_ROOT" "3:$NAME_DATA" "4:$NAME_TWIN" "5:$NAME_TWIN"; do
        got=$(sgdisk -i "${want%%:*}" "$dev" | sed -n "s/^Partition name: '\(.*\)'\$/\1/p")
        [[ $got == "${want#*:}" ]] || die "partition ${want%%:*}'s GPT name is [$got], not [${want#*:}]"
    done
fi
uuid() { blkid -s UUID -o value "$1"; }

if [[ $kn == yes ]]; then
    mkfs.vfat -F 32 -S 4096 -n ESP "${dev}p1" >/dev/null
    mkswap -q "${dev}p2"
    mkfs.ext4 -q -F -L root "${dev}p3"
    rootdev=${dev}p3
else
    mkfs.vfat -F 32 -M 0xf0 -n ESP "${dev}p1" >/dev/null
    # mkfs.fat writes the media byte in the boot sector (offset 21) and in
    # each FAT's first entry: both must say 0xf0.
    [[ $(od -An -tx1 -j21 -N1 "${dev}p1" | tr -d ' ') == f0 ]] || die "the ESP's media byte isn't 0xf0"
    umask 077
    openssl rand -base64 24 | tr -dc 'A-Za-z0-9' >console-passphrase
    head -c 2048 /dev/urandom >"$work_dir/.crypto_keyfile.bin"
    umask 022
    if [[ $l2 == yes ]]; then
        # Fixed costs (the header comment's table), not benchmarked ones.
        cryptsetup luksFormat --batch-mode --type luks2 --key-slot 0 \
            --pbkdf argon2id --pbkdf-memory 262144 --pbkdf-parallel 4 --pbkdf-force-iterations 4 \
            --key-file console-passphrase "${dev}p2"
        cryptsetup luksAddKey --batch-mode --key-slot 1 \
            --pbkdf pbkdf2 --hash sha256 --pbkdf-force-iterations 100000 \
            --key-file console-passphrase "${dev}p2" "$work_dir/.crypto_keyfile.bin"
        cryptsetup luksAddKey --batch-mode --key-slot 2 \
            --pbkdf pbkdf2 --hash sha256 --pbkdf-force-iterations 400000 \
            --key-file console-passphrase "${dev}p2" console-passphrase
        for s in 0 2; do
            cryptsetup open --test-passphrase --key-slot $s --key-file console-passphrase "${dev}p2" ||
                die "the passphrase doesn't open slot $s"
        done
        cryptsetup luksDump --dump-json-metadata "${dev}p2" | python3 -c "$L2_COSTS" ||
            die "the LUKS2 keyslots' costs aren't the fixed ones"
    else
        cryptsetup luksFormat --batch-mode --type luks1 --pbkdf pbkdf2 --hash sha256 --iter-time 300 \
            --key-file console-passphrase "${dev}p2"
        cryptsetup luksAddKey --batch-mode --pbkdf pbkdf2 --iter-time 300 --key-slot 1 \
            --key-file console-passphrase "${dev}p2" "$work_dir/.crypto_keyfile.bin"
    fi
    cryptsetup open --test-passphrase --key-slot 1 --key-file "$work_dir/.crypto_keyfile.bin" "${dev}p2" ||
        die "the key file doesn't open slot 1"
    # Opened here under the guest's own name, so that cryptsetup-initramfs's
    # hook in the chroot finds / on crypttab's vda2_crypt (a name of its
    # own here would leave the root out of the initramfs it makes).  So one
    # build at a time on a host, and none while a guest's vda2_crypt is open.
    [[ ! -e /dev/mapper/vda2_crypt ]] || die "this host has a /dev/mapper/vda2_crypt already (another build?)"
    cryptsetup open --key-slot 0 --key-file console-passphrase "${dev}p2" vda2_crypt
    crypt=vda2_crypt
    udevadm settle
    rootdev=/dev/mapper/$crypt
    mkfs.ext4 -q -F "$rootdev"
    mkfs.ext4 -q -F "${dev}p3"
    mkfs.ext4 -q -F -L "$LABEL_TWIN" "${dev}p4"
    mkfs.xfs -q -f -L "$LABEL_TWIN" "${dev}p5"
    mkswap -q "${dev}p6"
fi
udevadm settle
mkdir -p "$root"
mount "$rootdev" "$root"
mkdir -p "$root/boot/efi"
mount "${dev}p1" "$root/boot/efi"
if [[ $kn == no ]]; then
    mkdir -p "$root/data" "$root/srv/a" "$root/srv/b"
    mount "${dev}p3" "$root/data"
    mount "${dev}p4" "$root/srv/a"
    mount "${dev}p5" "$root/srv/b"
fi

# --- Debian -------------------------------------------------------------------------
echo "debootstrap $SUITE from $MIRROR"
debootstrap --force-check-sig --keyring="$KEYRING" --components=main \
    "$SUITE" "$root" "$MIRROR" >"$work_dir/debootstrap.log" 2>&1 ||
    die "debootstrap failed; see $work_dir/debootstrap.log"
rm -f "$root/etc/apt/sources.list"
cat >"$root/etc/apt/sources.list.d/debian.sources" <<EOF
Types: deb
URIs: $MIRROR
Suites: $SUITE $SUITE-updates
Components: main non-free-firmware
Signed-By: /usr/share/keyrings/debian-archive-keyring.gpg

Types: deb
URIs: $SECURITY
Suites: $SUITE-security
Components: main non-free-firmware
Signed-By: /usr/share/keyrings/debian-archive-keyring.gpg
EOF

for d in dev dev/pts proc sys; do mount --bind "/$d" "$root/$d"; done
mount -t tmpfs -o mode=755 tmpfs "$root/run"
mkdir -p "$root/run/udev" && mount --bind /run/udev "$root/run/udev"
cp -L /etc/resolv.conf "$root/etc/resolv.conf"
printf '#!/bin/sh\nexit 101\n' >"$root/usr/sbin/policy-rc.d"
chmod 755 "$root/usr/sbin/policy-rc.d"
in_root() { chroot "$root" env DEBIAN_FRONTEND=noninteractive LC_ALL=C.UTF-8 "$@"; }

echo "$name" >"$root/etc/hostname"
printf '127.0.0.1\tlocalhost\n127.0.1.1\t%s\n::1\tlocalhost ip6-localhost ip6-loopback\n' "$name" >"$root/etc/hosts"
if [[ $kn == yes ]]; then
    cat >"$root/etc/fstab" <<EOF
# Written by BackOtter's make-debian-hostile.sh --4kn.
UUID=$(uuid "${dev}p3") / ext4 errors=remount-ro 0 1
UUID=$(uuid "${dev}p1") /boot/efi vfat umask=0077 0 1
UUID=$(uuid "${dev}p2") none swap sw 0 0
EOF
else
    cat >"$root/etc/fstab" <<EOF
# Written by BackOtter's make-debian-hostile.sh.
# / is $luks_type (vda2_crypt, crypttab); /data by its GPT name, data, "x"
# (fstab(5): the space as \\040); /srv/a and /srv/b by UUID, since both
# partitions are named twin and both file systems labelled same.
UUID=$(uuid "$rootdev") / ext4 errors=remount-ro 0 1
UUID=$(uuid "${dev}p1") /boot/efi vfat umask=0077 0 1
$FSTAB_DATA /data ext4 defaults 0 2
UUID=$(uuid "${dev}p4") /srv/a ext4 defaults 0 2
UUID=$(uuid "${dev}p5") /srv/b xfs defaults 0 2
UUID=$(uuid "${dev}p6") none swap sw 0 0
EOF
    install -m 000 "$work_dir/.crypto_keyfile.bin" "$root/crypto_keyfile.bin"
    echo "vda2_crypt UUID=$(uuid "${dev}p2") /crypto_keyfile.bin luks,discard" >"$root/etc/crypttab"
    mkdir -p "$root/etc/initramfs-tools/conf.d"
    echo "UMASK=0077" >"$root/etc/initramfs-tools/conf.d/umask"
fi
mkdir -p "$root/etc/initramfs-tools/conf.d"
echo "RESUME=none" >"$root/etc/initramfs-tools/conf.d/resume"

echo "Installing the kernel, cryptsetup, XFS, shim and GRUB, sshd"
in_root apt-get -q update >/dev/null
printf '%s\n' "grub-efi-amd64 grub2/force_efi_extra_removable boolean true" \
    "grub-efi-amd64 grub2/update_nvram boolean false" | in_root debconf-set-selections
pkgs=(zstd linux-image-amd64 dosfstools shim-signed grub-efi-amd64-signed grub-efi-amd64 efibootmgr mokutil
      openssh-server dbus python3 os-prober-)
[[ $kn == yes ]] || pkgs+=(cryptsetup cryptsetup-initramfs xfsprogs)
in_root apt-get -y -q install "${pkgs[@]}" >"$work_dir/apt.log" 2>&1 ||
    die "installing the system failed; see $work_dir/apt.log"
kver=$(ls "$root/lib/modules" | sort -V | tail -n 1)
# The root's key file goes in the initramfs, so GRUB's passphrase is the
# only one asked for (conf-hook is the package's conffile: written after it).
[[ $kn == yes ]] || printf '%s\n' '' "# make-debian-hostile.sh: the root's key file, in the initramfs." \
    'KEYFILE_PATTERN="/crypto_keyfile.bin"' >>"$root/etc/cryptsetup-initramfs/conf-hook"

cat >"$root/etc/systemd/network/20-wired.network" <<'EOF'
[Match]
Type=ether

[Network]
DHCP=ipv4
EOF
in_root systemctl enable systemd-networkd >/dev/null 2>&1

# Identity: root's password and SSH key.
umask 077
password=$(openssl rand -base64 18)
printf '%s\n' "$password" >root-password
hash=$(printf '%s' "$password" | openssl passwd -6 -stdin)
[[ -e id_ed25519 ]] || ssh-keygen -q -t ed25519 -N '' -C "root@$name test guest" -f id_ed25519
umask 022
printf 'root:%s\n' "$hash" | in_root chpasswd -e
install -d -m 700 "$root/root/.ssh"
install -m 600 id_ed25519.pub "$root/root/.ssh/authorized_keys"

if [[ $kn == no ]]; then
    # tester's home under /var/home, /home a relative link to it.
    rmdir "$root/home"
    mkdir -p "$root/var/home"
    ln -s var/home "$root/home"
    in_root useradd -m -d /var/home/tester -s /bin/bash -c 'Hostile names tester' tester
    in_root usermod -p "$(openssl passwd -6 "$(openssl rand -base64 12)")" tester
    printf 'tester lives in /var/home\n' >"$root/var/home/tester/where.txt"
    in_root chown tester:tester /var/home/tester/where.txt
    # Something on each of the other file systems, the names' own words too.
    printf '%s\n' "$NAME_DATA" >"$root/data/partition-name.txt"
    mkdir -p "$root/data/with \"quotes\", and commas"
    printf 'one\n' >"$root/data/with \"quotes\", and commas/file, \"1\".txt"
    printf 'twin a (ext4, LABEL %s)\n' "$LABEL_TWIN" >"$root/srv/a/which.txt"
    printf 'twin b (XFS, LABEL %s)\n' "$LABEL_TWIN" >"$root/srv/b/which.txt"
fi

# The first boot (in the build, below): what came up, the initramfs
# rebuilt by the guest itself, then this goes and the guest powers off.
{
    cat <<'EOF'
#!/bin/sh
# make-debian-hostile.sh's first boot: say what came up, rebuild the
# initramfs as the running system sees itself, then remove this and power off.
set -e
echo "bko-first-boot: start"
echo "bko-first-boot: secure boot: $(mokutil --sb-state 2>&1 | head -n 1)"
swapon --show --noheadings | grep -q .
EOF
    if [[ $kn == yes ]]; then
        cat <<'EOF'
echo "bko-first-boot: block size $(cat /sys/block/vda/queue/logical_block_size) $(cat /sys/block/vda/queue/physical_block_size)"
[ "$(cat /sys/block/vda/queue/logical_block_size)" = 4096 ]
findmnt -rno TARGET,SOURCE,FSTYPE | grep -E '^(/|/boot/efi) '
update-initramfs -u -k all
EOF
    else
        echo 'cryptsetup status vda2_crypt | head -n 3'
        if [[ $l2 == yes ]]; then
            # The three keyslots' fixed costs (L2_COSTS, as a file of its
            # own beside this one), and GRUB without argon2: it opens slot 2.
            cat <<'EOF'
cryptsetup luksDump --dump-json-metadata /dev/vda2 | python3 /etc/bko-l2-costs.py
echo "bko-first-boot: LUKS2 keyslot costs ok"
[ ! -e /usr/lib/grub/x86_64-efi/argon2.mod ]
echo "bko-first-boot: no argon2.mod"
EOF
        else
            cat <<'EOF'
# Both keyslots: the passphrase (slot 0) and the key file (slot 1).
cryptsetup luksDump /dev/vda2 | grep -E '^Key Slot [01]: ENABLED$' | wc -l | grep -qx 2
EOF
        fi
        cat <<'EOF'
cryptsetup open --test-passphrase --key-slot 1 --key-file /crypto_keyfile.bin /dev/vda2
findmnt -rno TARGET,SOURCE,FSTYPE | grep -E '^(/|/boot/efi|/data|/srv/a|/srv/b) '
for m in / /boot/efi /data /srv/a /srv/b; do mountpoint -q $m; done
echo "bko-first-boot: /data from $(systemctl show -P What data.mount)"
[ "$(readlink /home)" = var/home ] && [ "$(getent passwd tester | cut -d: -f6)" = /var/home/tester ]
update-initramfs -u -k all
# grep reads it all: grep -q would stop lsinitramfs's zstd with SIGPIPE.
lsinitramfs /boot/initrd.img-$(uname -r) | grep 'cryptroot/crypttab$' >/dev/null
lsinitramfs /boot/initrd.img-$(uname -r) | grep 'cryptroot/keyfiles/vda2_crypt.key$' >/dev/null
EOF
    fi
    cat <<'EOF'
rm -f /etc/systemd/system/multi-user.target.wants/bko-first-boot.service \
    /etc/systemd/system/bko-first-boot.service /etc/bko-first-boot /etc/bko-l2-costs.py
sync
echo "bko-first-boot: done"
systemctl --no-block poweroff
EOF
} >"$root/etc/bko-first-boot"
chmod 755 "$root/etc/bko-first-boot"
[[ $l2 == no ]] || printf '%s' "$L2_COSTS" >"$root/etc/bko-l2-costs.py"
cat >"$root/etc/systemd/system/bko-first-boot.service" <<'EOF'
[Unit]
Description=BackOtter build: check the boot, rebuild the initramfs, power off
After=multi-user.target
FailureAction=poweroff

[Service]
Type=oneshot
ExecStart=/etc/bko-first-boot
StandardOutput=journal+console
StandardError=journal+console

[Install]
WantedBy=multi-user.target
EOF
in_root systemctl enable bko-first-boot.service >/dev/null 2>&1

sed -i -e 's|^GRUB_CMDLINE_LINUX_DEFAULT=.*|GRUB_CMDLINE_LINUX_DEFAULT="console=tty0 console=ttyS0,115200n8"|' \
    "$root/etc/default/grub"
printf '%s\n' 'GRUB_TERMINAL="console serial"' 'GRUB_SERIAL_COMMAND="serial --unit=0 --speed=115200"' \
    >>"$root/etc/default/grub"
[[ $kn == yes ]] || echo 'GRUB_ENABLE_CRYPTODISK=y' >>"$root/etc/default/grub"
{ in_root update-initramfs -u -k all || in_root update-initramfs -c -k all; } >"$work_dir/initramfs.log" 2>&1 ||
    die "update-initramfs failed; see $work_dir/initramfs.log"
if [[ $kn == no ]]; then
    for f in 'cryptroot/crypttab' 'cryptroot/keyfiles/vda2_crypt.key'; do
        in_root lsinitramfs "/boot/initrd.img-$kver" | grep "$f\$" >/dev/null || die "the initramfs has no $f"
    done
fi
in_root grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=debian \
    --uefi-secure-boot --force-extra-removable --no-nvram >"$work_dir/grub-install.log" 2>&1 ||
    die "grub-install failed; see $work_dir/grub-install.log"
in_root update-grub 2>>"$work_dir/grub-install.log"
for f in EFI/BOOT/BOOTX64.EFI EFI/BOOT/grubx64.efi EFI/debian/shimx64.efi EFI/debian/grub.cfg; do
    [[ -s $root/boot/efi/$f ]] || die "the EFI system partition has no $f"
done
if [[ $kn == no ]]; then
    luks=$(uuid "${dev}p2")
    grep -qiE "^cryptomount -u ($luks|${luks//-/})\$" "$root/boot/efi/EFI/debian/grub.cfg" ||
        die "EFI/debian/grub.cfg doesn't open the LUKS volume (cryptomount -u $luks): $(tr '\n' ' ' <"$root/boot/efi/EFI/debian/grub.cfg")"
fi
[[ -e $root/boot/efi/EFI/BOOT/grub.cfg ]] || cp "$root/boot/efi/EFI/debian/grub.cfg" "$root/boot/efi/EFI/BOOT/grub.cfg"

in_root apt-get -y -q install systemd-resolved >/dev/null
ln -sfn ../run/systemd/resolve/stub-resolv.conf "$root/etc/resolv.conf"
rm -f "$root/usr/sbin/policy-rc.d"
in_root apt-get clean
sync
unmount_all
if [[ -n $crypt ]]; then cryptsetup close "$crypt"; crypt=""; fi
losetup -d "$dev"
dev=""
qemu-img convert -f raw -O qcow2 "$raw" "$disk"
cleanup
trap - EXIT
set -e
if [[ $kn == yes ]]; then
    echo "--uefi --disk-block-sizes 4096" >vm-run-options
    blk=",logical_block_size=4096,physical_block_size=4096"
else
    echo "--uefi" >vm-run-options
    blk=""
fi

# --- First boot -----------------------------------------------------------------------
# As vm-run --uefi boots it: OVMF with Secure Boot and Microsoft's keys, a
# fresh variable store; the passphrase typed at GRUB's prompt.
echo "First boot, with Secure Boot; the console goes to $work_dir/firstboot-serial.log"
vars=$(mktemp)
cp /usr/share/OVMF/OVMF_VARS_4M.ms.fd "$vars"
key=console-passphrase; [[ -e $key ]] || key=/dev/null
timeout "$FIRST_BOOT_TIMEOUT" python3 "$here/console-boot.py" firstboot-serial.log "$key" -- \
    qemu-system-x86_64 -enable-kvm -cpu host -smp 2 -m "$MEMORY" \
    -machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on \
    -drive "if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.secboot.fd" \
    -drive "if=pflash,format=raw,unit=1,file=$vars" \
    -drive "file=$disk,if=none,id=disk0,format=qcow2" -device "virtio-blk-pci,drive=disk0$blk" \
    -nic user,ipv6=off,model=virtio-net-pci \
    -display none -serial stdio -monitor none -no-reboot ||
    { rm -f "$vars"; die "the first boot failed or timed out; see firstboot-serial.log"; }
rm -f "$vars"
grep -q 'bko-first-boot: done' firstboot-serial.log || die "the first boot didn't finish; see firstboot-serial.log"
grep -q 'bko-first-boot: secure boot: SecureBoot enabled' firstboot-serial.log ||
    die "the first boot wasn't under Secure Boot; see firstboot-serial.log"
if [[ $kn == no ]]; then
    # GRUB asked, once; the initramfs didn't (the key file opened the root).
    [[ $(grep -c -i 'enter passphrase for' firstboot-serial.log) == 1 ]] ||
        die "GRUB didn't ask for the passphrase exactly once; see firstboot-serial.log"
    ! grep -q 'Please unlock disk' firstboot-serial.log ||
        die "the initramfs asked for a passphrase: the key file didn't open the root; see firstboot-serial.log"
fi

qemu-img snapshot -c fresh-install "$disk"
owned=("$disk" vm-run-options root-password id_ed25519 id_ed25519.pub debootstrap.log apt.log initramfs.log
       grub-install.log firstboot-serial.log)
[[ $kn == yes ]] || owned+=(console-passphrase)
chown "$owner": "${owned[@]}"
echo "Done: $disk ($(du -h "$disk" | cut -f1) on disk), snapshot \"fresh-install\""
