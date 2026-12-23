#!/bin/bash
# Install Puppy Linux TrixiePup64 Wayland 2606 (build 261203) on a real UEFI
# machine from another running Linux (the BackOtter rescue stick), as a
# frugal install the way Puppy's own FrugalPup leaves one with its defaults,
# for BackShot1 (docs/design/puppy.md).  FrugalPup's rules are replayed from
# its scripts in the ISO's puppy sfs (/usr/local/frugalpup: dopupdir,
# dobootpart, bootentry, cfg-*.txt), and its GRUB tarballs are the ones
# written to the ESP.  As root, on the rescue:
#
#   puppy-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       TrixiePup64-Wayland-2606-261203.iso; its published SHA512 is
#             checked here (Puppy signs nothing)
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login) and ssh_host_ed25519_key{,.pub} (the fixed host key)
#
# The disk (GPT, UEFI; FrugalPup partitions nothing, so this is ours, the
# shape its docs ask for: a FAT32 boot partition first, then a Linux one):
#   p1  at 1 MiB, 512 MiB, FAT32 (mkfs.fat -F32), no label: the ESP
#   p2  the rest, ext4, no label (so FrugalPup names it by UUID), without
#       orphan_file (the initrd's e2fsck 1.46.2 refuses it at pfix=fsckp)
# p2 holds one directory, /trixiepup64w, with what dopupdir copies: vmlinuz,
# initrd.gz, ucode.cpio and every *.sfs at the ISO's root, then FrugalPup's
# default doAUTO files, AUTOSAVE and SAVESPEC (SS_ID the UUID, SS_DIR the
# directory), and the save folder dpupt64wsave/{upper,work}, made here so the
# first boot finds it: pmedia=atahd on a non-removable disk gives PUPMODE 12,
# upper written live, nothing asked at boot or shutdown.  The ESP is
# dobootpart's for a fixed disk with efibootmgr: grub2-efi-font.tar.xz at
# its root (boot/grub/grub.cfg "source /grub.cfg", the font, grubenv),
# grub2-efi-bin.tar.xz in EFI/Puppy (shim bootx64.efi, GRUB grubx64.efi
# with its memdisk config, MokManager), /grub.cfg as cfg-top-uefi.txt, the
# bootentry "fs" entry (insmod ext2; pmedia=atahd pdrv=UUID psubdir=...
# pfix=fsck,fsckp[,trim] TZ=GMT0, the live session's zone), cfg-bios.txt
# and cfg-bot.txt, and the NVRAM entry "Puppy Linux - Grub2" for
# \EFI\Puppy\bootx64.efi.  GRUB's own memdisk config sources
# $prefix/grub.cfg (prefix /boot/grub on the ESP, checked in the binary
# here), which sources /grub.cfg.
#
# Where this is not FrugalPup: the removable path EFI/boot/ also gets shim,
# GRUB and MokManager (FrugalPup writes it only on removable disks), so the
# disk boots without its NVRAM entry; TZ is the live session's GMT0, not the
# rescue's zone.  Then, for BackShot1 only, written into the save layer
# through an overlay of the target's own sfs copies (adrv:bdrv:puppy:kbuild:
# fdrv:zdrv, the initrd's order) with redirect_dir, index and metacopy off,
# chrooted into with its own /dev (never the host's): openssh-server,
# avahi-daemon (HOSTNAME.local) and fdisk (sfdisk) from Debian trixie by
# Puppy's apt, at the versions of the installed openssh-client,
# libavahi-common3 and util-linux, held as Puppy holds every package; root
# by key only, the fixed host key; "sshd: ALL" added to /etc/hosts.allow
# (Debian's sshd checks TCP wrappers); /etc/init.d/rc.firewall-backshot1,
# run by rc.services right after rc.firewall, opens tcp 22 and udp 5353 and
# starts sshd and avahi; the host name; delayedrun's first-boot flag (no
# quicksetup, no welcome).  Needs the stick's wired network (the Debian
# archive).  Prints BKO-PUPPY-INSTALL-OK.

set -euo pipefail
USAGE="usage: puppy-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_NAME=TrixiePup64-Wayland-2606-261203.iso
ISO_SHA512=491a4bc947dede7154d346c860a342e9f11a803e3bcc2735f3621ef2d225b9530b7e355f1ea9ca3b568d190b7364f94c1b32609a0a780ad34f747aac76bf9ca7
DISTRO_PREFIX=dpupt64w
DISTRO_VER=2606
KBUILD=kbuild-6.12.118.sfs
# The files at the ISO's root that dopupdir copies (vmlinuz, initrd.gz,
# ucode.cpio, every *.sfs; no local-initrd.gz or DRV_SPECS in this ISO).
FRUGAL_FILES="vmlinuz initrd.gz ucode.cpio adrv_${DISTRO_PREFIX}_${DISTRO_VER}.sfs bdrv_${DISTRO_PREFIX}_${DISTRO_VER}.sfs puppy_${DISTRO_PREFIX}_${DISTRO_VER}.sfs $KBUILD fdrv_${DISTRO_PREFIX}_${DISTRO_VER}.sfs zdrv_${DISTRO_PREFIX}_${DISTRO_VER}.sfs"
PSUB=/trixiepup64w
SAVE_NAME=${DISTRO_PREFIX}save
# GRUB in grub2-efi-bin.tar.xz: its embedded config is "normal
# (memdisk)/grub.cfg", which sources $prefix/grub.cfg, else $cmdpath/grub.cfg.
GRUBX64_SHA256=1f6e5850a783d1929e6385d23801fc5e409f02cb6f429ecc047d882c70ea108f
SHIMX64_SHA256=c5fc5e5e74057e7a6be857eb5dc39209396dffd945a3e8c93e9cf13c103f88f8
# The layout.
ESP_START_MIB=1
ESP_MIB=512
GUID_ESP=C12A7328-F81F-11D2-BA4B-00A0C93EC93B
GUID_LINUX=0FC63DAF-8483-4772-8E79-3D69D8477DE4
EFI_LABEL="Puppy Linux - Grub2"
# timezone-tz on the live session (/etc/localtime -> Etc/GMT-0).
BOOT_TZ=GMT0
W=/run/bko-puppy
umask 022

die() { echo "puppy-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# --- FrugalPup's rules, as functions (the unit tests run them) --------------------------

# layout_sfdisk SECTOR_BYTES: the partition table, as sfdisk input.
layout_sfdisk() {
    local mib=$((1048576 / $1)) s1 s2
    s1=$((ESP_START_MIB * mib))
    s2=$((s1 + ESP_MIB * mib))
    echo "label: gpt"
    echo "start=$s1, size=$((ESP_MIB * mib)), type=$GUID_ESP"
    echo "start=$s2, type=$GUID_LINUX"
}

# mke2fs_opts "MKE2FS -V LINE": -O ^orphan_file from e2fsprogs 1.47 on (its
# default there; the initrd's e2fsck 1.46.2 can't check such a file system).
mke2fs_opts() {
    local v maj min
    v=$(printf '%s\n' "$1" | awk '{ for (i = 1; i <= NF; i++) if ($i ~ /^[0-9]+\.[0-9]+/) { print $i; exit } }')
    [[ -n $v ]] || die "can't read mke2fs's version from \"$1\""
    maj=${v%%.*} min=${v#*.}; min=${min%%[!0-9]*}
    if (( maj > 1 || (maj == 1 && min >= 47) )); then echo "-O ^orphan_file"; fi
}

# pfix_value ROTATIONAL: bootentry's pfix= when no PFIXPARMS: trim on a
# disk whose queue/rotational is 0.
pfix_value() { if [[ $1 == 0 ]]; then echo fsck,fsckp,trim; else echo fsck,fsckp; fi; }

# grub_entry PUP_VER UUID PSUBDIR PFIX TZ: bootentry's grub2 entry, "fs"
# type, for an ext4 install partition with no label (pdrv= its UUID),
# pmedia ata (not USB) and hd (ext*).
grub_entry() {
    local s=$3
    printf 'menuentry "Puppy %s" {\n' "${1/_/ }"
    printf '  insmod ext2\n'
    printf '  set bootid=%s\n' "$2"
    printf '  search --no-floppy --fs-uuid --set=root ${bootid}\n'
    printf '  echo "Loading vmlinuz"\n'
    printf '  linux %s/vmlinuz pmedia=atahd pdrv=%s psubdir=%s pfix=%s%s\n' "$s" "$2" "$s" "$4" "${5:+ TZ=$5}"
    printf '  if [ -e %s/local-initrd.gz ]; then\n' "$s"
    printf '    set local_rd=%s/local-initrd.gz\n' "$s"
    printf '  else\n    set local_rd=\n  fi\n'
    printf '  if [ -e %s/ucode.cpio ]; then\n' "$s"
    printf '    set ucode_rd=%s/ucode.cpio\n' "$s"
    printf '    echo "Loading ucode.cpio and initrd.gz"\n'
    printf '  else\n    set ucode_rd=\n    echo "Loading initrd.gz"\n  fi\n'
    printf '  initrd ${ucode_rd} %s/initrd.gz ${local_rd}\n' "$s"
    printf '}\n'
}

# savespec_text ID DIR: dopupdir's SAVESPEC (doAUTO, no separate save
# partition, a woof build from 2021 on).
savespec_text() {
    echo "# This file, if present, will be used by WoofCE PUPs at boot time."
    echo "# It defines the save location for a booting Puppy."
    echo ""
    echo "# Define the label or UUID of the partition containing the save location."
    echo "SS_ID='$1'"
    echo "# Define the relative path to the directory containing the save location."
    echo "SS_DIR='$2'"
}

# puppy_boot_nums EFIBOOTMGR_OUTPUT: the entries dobootpart would replace
# (labelled "Puppy Linux..."), every one of them.
puppy_boot_nums() {
    printf '%s\n' "$1" | sed -nE 's/^Boot([0-9A-Fa-f]{4})\*? +Puppy Linux([[:space:]].*|$)/\1/p'
}

# hosts_text HOSTNAME: the image's /etc/hosts with HOSTNAME for puppypc.
hosts_text() { printf '127.0.0.1 localhost %s\n::1 localhost %s\n' "$1" "$1"; }

# hosts_allow_text: /etc/hosts.allow (on stdin) as it was, plus "sshd: ALL"
# unless it has that line.  Debian's sshd checks TCP wrappers (libwrap,
# daemon name sshd) and Puppy's policy (hosts.deny ALL: ALL, hosts.allow
# ALL: LOCAL) refuses every network client; hosts.deny stays as it is.
hosts_allow_text() {
    local f
    f=$(cat; echo .)
    f=${f%.}
    printf '%s' "$f"
    [[ -z $f || $f == *$'\n' ]] || echo
    grep -qx 'sshd: ALL' <<<"$f" || echo 'sshd: ALL'
}

# sshd_conf_text: BackShot1's drop-in.
sshd_conf_text() {
    printf '# BackShot1: root by key only (puppy-bootstrap.sh)\n'
    printf 'PermitRootLogin prohibit-password\nPasswordAuthentication no\nKbdInteractiveAuthentication no\n'
}

# apt_conf_text: Puppy's apt for this run only (apt-get -c): no Post-Invoke
# hooks (00puppy's auto-setup-spot, command-not-found's), no Contents
# indexes (apt-file's), no recommends, no _apt sandbox user.
apt_conf_text() {
    cat <<'EOF'
#clear DPkg::Post-Invoke;
#clear APT::Update::Post-Invoke;
#clear APT::Update::Post-Invoke-Success;
Acquire::IndexTargets::deb::Contents-deb::DefaultEnabled "false";
Acquire::IndexTargets::deb::Contents-deb-legacy::DefaultEnabled "false";
APT::Install-Recommends "false";
APT::Sandbox::User "root";
EOF
}

# start_script_text: /etc/init.d/rc.firewall-backshot1.  rc.services runs
# every executable /etc/init.d/* with start, in glob order and one at a
# time (but a script naming dbus-daemon), so this one runs just after
# rc.firewall, whose INPUT policy is DROP; rc.shutdown runs it with stop.
start_script_text() {
    cat <<'EOF'
#!/bin/sh
# BackShot1 (puppy-bootstrap.sh): root's SSH and mDNS (HOSTNAME.local).
# rc.services runs this right after rc.firewall (glob order): it opens tcp
# 22 and udp 5353 in front of rc.firewall's rules, starts sshd and
# avahi-daemon, and puts the two rules back every 30 s should the firewall
# be reloaded.  Debian's own init scripts for them are left non-executable.
PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
WATCH=/run/backshot1-fw.pid
BOOT=/run/backshot1.boot
# Puppy's /run and /var/run are plain directories in the save layer, not a
# tmpfs, and rc.sysinit removes only /var/run/*.pid: a pid file left by a
# power cut, a forced off or a restored live backup names a pid that some
# other process may hold at this boot, and kill -0 (avahi-daemon --check
# too) would take it for ours.  So the first start of each boot (by the
# kernel's boot_id) drops the watcher's and avahi's pid files.
stale() {
    id=$(cat /proc/sys/kernel/random/boot_id 2>/dev/null)
    if [ -z "$id" ] || [ "$(cat $BOOT 2>/dev/null)" != "$id" ]; then
        rm -f $WATCH /run/avahi-daemon/pid /var/run/avahi-daemon/pid
        [ -z "$id" ] || echo "$id" >$BOOT
    fi
}
fw() {
    for t in iptables ip6tables; do
        command -v $t >/dev/null 2>&1 || continue
        $t -C INPUT -p tcp --dport 22 -j ACCEPT 2>/dev/null || $t -I INPUT 1 -p tcp --dport 22 -j ACCEPT
        $t -C INPUT -p udp --dport 5353 -j ACCEPT 2>/dev/null || $t -I INPUT 1 -p udp --dport 5353 -j ACCEPT
    done
}
case "$1" in
start)
    stale
    fw
    if [ ! -s $WATCH ] || ! kill -0 "$(cat $WATCH)" 2>/dev/null; then
        ( while sleep 30; do fw >/dev/null 2>&1; done ) </dev/null >/dev/null 2>&1 &
        echo $! >$WATCH
    fi
    mkdir -p -m 755 /run/sshd
    [ -s /etc/ssh/ssh_host_ed25519_key ] || ssh-keygen -A
    start-stop-daemon --start --quiet --oknodo --pidfile /run/sshd.pid --exec /usr/sbin/sshd
    avahi-daemon --check 2>/dev/null || avahi-daemon -D
    ;;
stop)
    [ -s $WATCH ] && kill "$(cat $WATCH)" 2>/dev/null
    rm -f $WATCH
    start-stop-daemon --stop --quiet --oknodo --pidfile /run/sshd.pid --exec /usr/sbin/sshd
    avahi-daemon -k 2>/dev/null
    ;;
restart)
    "$0" stop
    "$0" start
    ;;
*)
    echo "usage: $0 start|stop|restart" >&2
    exit 1
    ;;
esac
exit 0
EOF
}

# --- Arguments --------------------------------------------------------------------------
[[ $# -eq 4 ]] || die "$USAGE"
SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $HOST != puppypc ]] || die "HOSTNAME puppypc is the one rc.sysinit replaces with a random name"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
[[ $EUID -eq 0 ]] || die "run it as root"
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
[[ -s $ISO ]] || die "no $ISO"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
for t in lsblk findmnt blkid blockdev wipefs udevadm sha512sum sha256sum sfdisk mkfs.fat mkfs.ext4 mke2fs dumpe2fs \
    efibootmgr losetup chroot mknod tar xz cmp find awk; do
    command -v $t >/dev/null || die "this system has no $t"
done
for m in loop squashfs overlay vfat ext4; do
    grep -qw "$m" /proc/filesystems 2>/dev/null || modprobe "$m" 2>/dev/null || true
done

step "checking $(basename "$ISO")"
sum=$(sha512sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA512" ]] || die "$ISO's sha512 is $sum, not $ISO_SHA512 ($ISO_NAME)"

# The disk, by serial and nothing else: not USB, nor the one holding the ISO
# or the keys (the backup drive), nor the stick's.
holder() { lsblk -snlpo NAME,TYPE "$1" 2>/dev/null | awk '$2 == "disk" { print $1 }'; }
disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$SERIAL" '$2 == "disk" && $3 == s { print $1 }')
[[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] || die "not exactly one disk has serial $SERIAL (found: $(paste -sd ' ' - <<<"${disks:-none}"))"
DISK=$disks
[[ $(lsblk -dno TRAN "$DISK" | tr -d ' ') != usb ]] || die "$DISK (serial $SERIAL) is a USB disk"
[[ $(cat "/sys/block/${DISK##*/}/removable" 2>/dev/null || echo 0) == 0 ]] ||
    die "$DISK is removable: Puppy would boot it as PUPMODE 13 (saved only on request)"
for p in "$ISO" "$KEYS"; do
    [[ $(holder "$(findmnt -nro SOURCE --target "$p")") != "$DISK" ]] || die "$p is on $DISK"
done
if src=$(findmnt -nro SOURCE /cdrom 2>/dev/null) && [[ -n $src ]]; then
    [[ $(holder "$src") != "$DISK" ]] || die "the stick is on $DISK"
fi
if lsblk -nro MOUNTPOINTS "$DISK" | grep -q .; then die "something on $DISK is mounted"; fi
part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }
ESP=$(part 1) DATA=$(part 2)

# --- Work space -------------------------------------------------------------------------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.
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
        echo "stopping $(wc -w <<<"$pids") processes left in the chroot"
        # shellcheck disable=SC2086
        kill $pids 2>/dev/null || true
        sleep 2
        pids=$(in_chroot_procs)
        # shellcheck disable=SC2086
        [[ -z $pids ]] || kill -9 $pids 2>/dev/null || true
    fi
    umount -R "$W" 2>/dev/null || umount -R -l "$W" || true
}
cleanup() {
    set +e
    teardown
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "puppy-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=256M,mode=0700 bko-puppy "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,data,esp,root} "$W"/l/{a,b,p,k,f,z}
mount -o loop,ro "$ISO" "$W/iso"
for f in $FRUGAL_FILES DISTRO_SPECS; do
    [[ -f $W/iso/$f && ! -L $W/iso/$f ]] || die "$ISO has no $f at its root"
done
extra=$(cd "$W/iso" && find . -maxdepth 1 -name '*.sfs' -printf '%f\n' | sort)
[[ $extra == "$(tr ' ' '\n' <<<"$FRUGAL_FILES" | grep '\.sfs$' | sort)" ]] ||
    die "the ISO's root holds other sfs files than this script knows: $(paste -sd ' ' - <<<"$extra")"
grep -qxE "DISTRO_FILE_PREFIX=['\"]?$DISTRO_PREFIX['\"]?" "$W/iso/DISTRO_SPECS" &&
    grep -qxE "DISTRO_VERSION=['\"]?$DISTRO_VER['\"]?" "$W/iso/DISTRO_SPECS" || die "the ISO's DISTRO_SPECS isn't $DISTRO_PREFIX $DISTRO_VER"
echo "image: $(sed -nE "s/^DISTRO_NAME=['\"]?([^'\"]*)['\"]?$/\1/p" "$W/iso/DISTRO_SPECS") $DISTRO_VER"

# --- partition and file systems ---------------------------------------------------------
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
for n in $(lsblk -lnpo NAME "$DISK"); do swapoff "$n" 2>/dev/null || true; done
lsblk -lnpo NAME "$DISK" | sort -r | xargs wipefs -aq
# Zero the first 4 MiB and the last 1 MiB (old GPT backup header, signatures).
sectors=$(blockdev --getsz "$DISK")
dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none
blockdev --rereadpt "$DISK" 2>/dev/null || true
udevadm settle

step "partitioning: ESP ${ESP_MIB} MiB at ${ESP_START_MIB} MiB, ext4 the rest"
lss=$(blockdev --getss "$DISK")
layout_sfdisk "$lss" | sfdisk --quiet --wipe always "$DISK"
udevadm settle
for _ in $(seq 20); do [[ -b $ESP && -b $DATA ]] && break; sleep 1; udevadm settle; done
[[ -b $ESP && -b $DATA ]] || die "no $ESP and $DATA after partitioning"
for p in "$ESP" "$DATA"; do dd if=/dev/zero of="$p" bs=1M count=4 conv=fsync status=none; done
mkfs.fat -F32 "$ESP" >/dev/null
e2v=$(mke2fs -V 2>&1 | head -n 1)
# shellcheck disable=SC2046
mkfs.ext4 -q -F $(mke2fs_opts "$e2v") "$DATA"
udevadm settle
UUID=$(blkid -s UUID -o value "$DATA")
[[ $UUID =~ ^[0-9a-f-]{36}$ ]] || die "$DATA's UUID is \"$UUID\""
! dumpe2fs -h "$DATA" 2>/dev/null | grep -i '^Filesystem features:' | grep -qw orphan_file ||
    die "$DATA has orphan_file, which the initrd's e2fsck refuses"
rot=$(cat "/sys/block/${DISK##*/}/queue/rotational" 2>/dev/null || echo 1)
PFIX=$(pfix_value "$rot")
echo "ext4 $UUID ($e2v), rotational $rot: pfix=$PFIX"

# --- the frugal install: dopupdir -------------------------------------------------------
step "the frugal files in $PSUB (dopupdir)"
mount -t ext4 -o noatime "$DATA" "$W/data"
D=$W/data$PSUB
mkdir -p "$D"
for f in $FRUGAL_FILES; do
    cp -a "$W/iso/$f" "$D/"
    cmp -s "$W/iso/$f" "$D/$f" || die "$D/$f isn't the ISO's"
done
touch "$D/AUTOSAVE"
savespec_text "$UUID" "$PSUB" >"$D/SAVESPEC"
SAVE=$D/$SAVE_NAME
install -d -m 755 "$SAVE" "$SAVE/upper" "$SAVE/work"
ls -l "$D" | sed 's/^/    /'

# --- the overlay as the initrd stacks it, chrooted into ---------------------------------
step "the save layer: Puppy's root as overlay of its own sfs copies"
lay() { case $1 in a) echo "adrv_${DISTRO_PREFIX}_${DISTRO_VER}.sfs" ;; b) echo "bdrv_${DISTRO_PREFIX}_${DISTRO_VER}.sfs" ;;
    p) echo "puppy_${DISTRO_PREFIX}_${DISTRO_VER}.sfs" ;; k) echo "$KBUILD" ;; f) echo "fdrv_${DISTRO_PREFIX}_${DISTRO_VER}.sfs" ;;
    z) echo "zdrv_${DISTRO_PREFIX}_${DISTRO_VER}.sfs" ;; esac; }
lower=""
for l in a b p k f z; do
    mount -t squashfs -o loop,ro "$D/$(lay $l)" "$W/l/$l" || die "can't mount $(lay $l) (zstd squashfs?)"
    lower=${lower:+$lower:}$W/l/$l
done
R=$W/root
mount -t overlay bko-puppy-root -o "lowerdir=$lower,upperdir=$SAVE/upper,workdir=$SAVE/work,redirect_dir=off,index=off,metacopy=off" "$R"
PUPFS=$W/l/p
FP=$PUPFS/usr/local/frugalpup
for f in grub2-efi-bin.tar.xz grub2-efi-font.tar.xz cfg-top-uefi.txt cfg-bios.txt cfg-bot.txt; do
    [[ -s $FP/$f ]] || die "the puppy sfs has no /usr/local/frugalpup/$f"
done
[[ ! -e $PUPFS/usr/share/grub2/grub2-efi-bin.tar.xz ]] || die "the puppy sfs has /usr/share/grub2's tarballs, which FrugalPup would take first"
grep -q 'for service_script in /etc/init.d/\*' "$R/etc/rc.d/rc.services" || die "rc.services doesn't run /etc/init.d/*"
[[ -x $R/etc/init.d/rc.firewall ]] || die "the image has no executable /etc/init.d/rc.firewall"
[[ $(cat "$R/etc/hostname") == puppypc ]] || die "the image's /etc/hostname isn't puppypc"
# Files written below from outside the root: none may be a link out of it.
for f in etc/hostname etc/hosts etc/hosts.allow etc/resolv.conf root/.ssh etc/ssh etc/init.d/rc.firewall-backshot1 \
    var/local/delayedrun_firstboot_flag usr/sbin/policy-rc.d; do
    [[ ! -L $R/$f ]] || die "the image's /$f is a link to $(readlink "$R/$f")"
done
[[ ! -e $R/usr/sbin/policy-rc.d && ! -e $R/etc/init.d/rc.firewall-backshot1 ]] ||
    die "the image already has /usr/sbin/policy-rc.d or /etc/init.d/rc.firewall-backshot1"
[[ -f $R/etc/resolv.conf ]] || die "the image's /etc/resolv.conf isn't a file"
[[ -f $R/etc/hosts.allow ]] || die "the image's /etc/hosts.allow isn't a file"
# Its own /dev (a tmpfs with the nodes apt and dpkg use), /proc, and tmpfs
# where nothing should reach the save layer: /run, /tmp, apt's lists and
# cache, man-db's index.
mount -t tmpfs -o mode=0755,size=1M bko-dev "$R/dev"
mknod -m 666 "$R/dev/null" c 1 3; mknod -m 666 "$R/dev/zero" c 1 5; mknod -m 666 "$R/dev/full" c 1 7
mknod -m 666 "$R/dev/random" c 1 8; mknod -m 666 "$R/dev/urandom" c 1 9; mknod -m 666 "$R/dev/tty" c 5 0
ln -s /proc/self/fd "$R/dev/fd"; ln -s fd/0 "$R/dev/stdin"; ln -s fd/1 "$R/dev/stdout"; ln -s fd/2 "$R/dev/stderr"
mkdir "$R/dev/pts" "$R/dev/shm"
mount -t proc proc "$R/proc"
mount -t tmpfs -o mode=0755 run "$R/run"
mount -t tmpfs -o mode=1777 tmp "$R/tmp"
for d in var/lib/apt/lists var/cache/apt var/cache/man; do
    [[ -d $R/$d && ! -L $R/$d ]] || die "the image has no /$d directory"
    mount -t tmpfs -o mode=0755 bko-tmp "$R/$d"
done
mkdir -p "$R/var/lib/apt/lists/partial" "$R/var/cache/apt/archives/partial"
cp -L /etc/resolv.conf "$W/resolv.conf"
mount --bind -o ro "$W/resolv.conf" "$R/etc/resolv.conf"
in_root() { chroot "$R" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root LANG=C.UTF-8 DEBIAN_FRONTEND=noninteractive "$@"; }
for t in apt-get apt-mark dpkg-query ssh-keygen; do
    in_root sh -c "command -v $t" >/dev/null || die "the image has no $t"
done
printf '#!/bin/sh\nexit 101\n' >"$R/usr/sbin/policy-rc.d"
chmod 755 "$R/usr/sbin/policy-rc.d"
apt_conf_text >"$R/tmp/bko-apt.conf"

# --- BackShot1's packages ---------------------------------------------------------------
step "openssh-server, avahi-daemon and fdisk from Debian trixie (Puppy's apt)"
AC=(-c /tmp/bko-apt.conf)
ver() { in_root dpkg-query -W -f '${Version}' "$1" 2>/dev/null; }
installed() { in_root dpkg-query -W -f '${db:Status-Abbrev} ${Package}\n' | awk '$1 == "ii" { print $2 }' | sort; }
installed >"$W/pkgs.before"
v_ssh=$(ver openssh-client) v_avahi=$(ver libavahi-common3) v_ul=$(ver util-linux)
[[ -n $v_ssh && -n $v_avahi && -n $v_ul ]] || die "the image lacks openssh-client, libavahi-common3 or util-linux"
echo "installed: openssh-client $v_ssh, libavahi-common3 $v_avahi, util-linux $v_ul"
in_root apt-get "${AC[@]}" -q update >/dev/null || die "apt-get update failed (the stick's network, the Debian archive)"
want=(openssh-server avahi-daemon fdisk)
pinned=("openssh-server=$v_ssh" "avahi-daemon=$v_avahi" "fdisk=$v_ul")
DPKG_OPTS=(-o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold)
if in_root apt-get "${AC[@]}" -s install "${pinned[@]}" >"$W/apt-sim.txt" 2>&1; then
    echo "the archive has them at the installed versions"
    args=("${pinned[@]}")
    held=()
else
    # The archive moved on (security updates): its versions, and their
    # partners in the image upgraded with them (held, as all of Puppy's).
    in_root apt-get "${AC[@]}" -s --allow-change-held-packages install "${want[@]}" >"$W/apt-sim.txt" 2>&1 ||
        { tail -n 20 "$W/apt-sim.txt" >&2; die "apt can't install ${want[*]}"; }
    ! grep -q '^Remv ' "$W/apt-sim.txt" || { grep '^Remv ' "$W/apt-sim.txt" >&2; die "installing ${want[*]} would remove packages"; }
    echo "the archive's versions differ from the image's; apt upgrades with them:"
    grep -E '^Inst [^ ]+ \[' "$W/apt-sim.txt" | sed 's/^/    /' || true
    args=("${want[@]}")
    held=(--allow-change-held-packages)
fi
echo "  installs: $(awk '$1 == "Inst" { print $2 }' "$W/apt-sim.txt" | paste -sd ' ' -)"
in_root apt-get "${AC[@]}" -y -q "${DPKG_OPTS[@]}" "${held[@]}" install "${args[@]}" >"$W/apt.log" 2>&1 ||
    { tail -n 30 "$W/apt.log" >&2; die "apt-get install failed"; }
installed >"$W/pkgs.after"
new=$(comm -13 "$W/pkgs.before" "$W/pkgs.after")
for p in "${want[@]}"; do grep -qx "$p" <<<"$new" || die "$p isn't installed after apt-get"; done
# shellcheck disable=SC2086
in_root apt-mark hold $new >/dev/null
echo "new packages, held: $(paste -sd ' ' - <<<"$new")"
# Our start script starts the daemons; Debian's init scripts would too.
for s in ssh avahi-daemon; do [[ ! -e $R/etc/init.d/$s ]] || chmod a-x "$R/etc/init.d/$s"; done
for t in sshd avahi-daemon sfdisk; do in_root sh -c "command -v $t" >/dev/null || die "no $t after apt-get"; done

# --- SSH, the host name, the start script -----------------------------------------------
step "SSH for BackShot1: root by key only, the fixed host key; host name $HOST"
install -d -m 700 "$R/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$R/root/.ssh/authorized_keys"
install -d -m 755 "$R/etc/ssh/sshd_config.d"
sshd_conf_text >"$R/etc/ssh/sshd_config.d/10-backshot1.conf"
rm -f "$R"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$R/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$R/etc/ssh/ssh_host_ed25519_key.pub"
in_root ssh-keygen -A >/dev/null
mkdir -p -m 755 "$R/run/sshd"
in_root /usr/sbin/sshd -t || die "sshd -t refuses the configuration"
in_root /usr/sbin/sshd -T >"$W/sshd-T.txt" 2>&1 || true
grep -qixE 'permitrootlogin (without-password|prohibit-password)' "$W/sshd-T.txt" &&
    grep -qix 'passwordauthentication no' "$W/sshd-T.txt" || die "sshd -T: root isn't key-only"
# TCP wrappers: sshd from the network, Puppy's own lines kept, hosts.deny
# untouched (written through the overlay, so the save layer has it).
hosts_allow_text <"$R/etc/hosts.allow" >"$W/hosts.allow"
cat "$W/hosts.allow" >"$R/etc/hosts.allow"
grep -qx 'sshd: ALL' "$R/etc/hosts.allow" || die "/etc/hosts.allow has no \"sshd: ALL\""
if in_root sh -c 'command -v tcpdmatch' >/dev/null; then
    tcpd_out=$(in_root tcpdmatch sshd 192.0.2.1 2>&1 || true)
    grep -qE '^access: +granted' <<<"$tcpd_out" || { echo "$tcpd_out" >&2; die "tcpdmatch: TCP wrappers refuse sshd to 192.0.2.1"; }
fi
echo "$HOST" >"$R/etc/hostname"
hosts_text "$HOST" >"$R/etc/hosts"
start_script_text >"$R/etc/init.d/rc.firewall-backshot1"
chmod 755 "$R/etc/init.d/rc.firewall-backshot1"
first=$(cd "$R/etc/init.d" && for s in *; do if [[ -x $s ]]; then echo "$s"; fi; done | LC_ALL=C sort | LC_ALL=C awk '$0 > "rc.firewall"' | head -n 1)
[[ $first == rc.firewall-backshot1 ]] || die "rc.firewall-backshot1 isn't the first script after rc.firewall (\"$first\" is)"
in_root touch /var/local/delayedrun_firstboot_flag

# --- the ESP: dobootpart ----------------------------------------------------------------
step "the ESP: FrugalPup's GRUB (dobootpart), /grub.cfg, the NVRAM entry"
mount -t vfat -o noatime,shortname=mixed,quiet,utf8 "$ESP" "$W/esp"
E=$W/esp
tar -xJf "$FP/grub2-efi-font.tar.xz" --no-same-owner -C "$E"
mkdir -p "$E/EFI/Puppy"
tar -xJf "$FP/grub2-efi-bin.tar.xz" --no-same-owner -C "$E/EFI/Puppy"
for f in bootx64.efi grubx64.efi mmx64.efi grub.cfg; do [[ -s $E/EFI/Puppy/$f ]] || die "grub2-efi-bin.tar.xz has no $f"; done
[[ $(sha256sum <"$E/EFI/Puppy/grubx64.efi" | awk '{ print $1 }') == "$GRUBX64_SHA256" ]] || die "EFI/Puppy/grubx64.efi isn't FrugalPup's GRUB"
[[ $(sha256sum <"$E/EFI/Puppy/bootx64.efi" | awk '{ print $1 }') == "$SHIMX64_SHA256" ]] || die "EFI/Puppy/bootx64.efi isn't FrugalPup's shim"
# The config path that GRUB expects: its memdisk's grub.cfg sources
# $prefix/grub.cfg (/boot/grub on the ESP), else $cmdpath/grub.cfg.
LC_ALL=C grep -aqF 'normal (memdisk)/grub.cfg' "$E/EFI/Puppy/grubx64.efi" &&
    LC_ALL=C grep -aqF 'source $prefix/grub.cfg' "$E/EFI/Puppy/grubx64.efi" &&
    LC_ALL=C grep -aqF 'source $cmdpath/grub.cfg' "$E/EFI/Puppy/grubx64.efi" || die "GRUB's memdisk config isn't the one this script knows"
grep -qx 'source /grub.cfg' "$E/boot/grub/grub.cfg" || die "boot/grub/grub.cfg doesn't source /grub.cfg"
[[ -s $E/boot/grub/fonts/DejaVuSansMono18.pf2 ]] || die "no boot/grub/fonts/DejaVuSansMono18.pf2"
# The removable path, for a firmware that loses the NVRAM entry.
mkdir -p "$E/EFI/boot"
for f in bootx64.efi grubx64.efi mmx64.efi; do cp "$E/EFI/Puppy/$f" "$E/EFI/boot/$f"; done
pupver=puppy_${DISTRO_PREFIX}_${DISTRO_VER}.sfs; pupver=${pupver#puppy_}; pupver=${pupver%.sfs}
{ cat "$FP/cfg-top-uefi.txt"; grub_entry "$pupver" "$UUID" "$PSUB" "$PFIX" "$BOOT_TZ"; cat "$FP/cfg-bios.txt" "$FP/cfg-bot.txt"; } >"$E/grub.cfg"
grep -qF "  linux $PSUB/vmlinuz pmedia=atahd pdrv=$UUID psubdir=$PSUB pfix=$PFIX" "$E/grub.cfg" || die "/grub.cfg has no Puppy entry"
sync
# efibootmgr: dobootpart's: the old "Puppy Linux" entries out, its own in.
for n in $(puppy_boot_nums "$(efibootmgr)"); do echo "removing Boot$n (Puppy Linux)"; efibootmgr -q -b "$n" -B; done
efibootmgr -q -c -d "$DISK" -p 1 -l '\EFI\Puppy\bootx64.efi' -L "$EFI_LABEL"
partuuid=$(blkid -s PARTUUID -o value "$ESP")
efibootmgr -v | grep -F "$EFI_LABEL" | grep -iF '\EFI\Puppy\bootx64.efi' | grep -qi "$partuuid" ||
    die "efibootmgr made no entry for \\EFI\\Puppy\\bootx64.efi on $ESP ($partuuid)"

# --- tidy, check, unmount ---------------------------------------------------------------
step "tidying the build's own files"
rm -f "$R/usr/sbin/policy-rc.d" "$R/tmp/bko-apt.conf"
cmp -s "$KEYS/ssh_host_ed25519_key" "$R/etc/ssh/ssh_host_ed25519_key" &&
    cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$R/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
[[ $(stat -c %a "$R/root") == 700 && $(stat -c %a "$R/root/.ssh") == 700 ]] || die "/root or /root/.ssh isn't 700"

step "facts"
lsblk -o NAME,SIZE,FSTYPE,LABEL,UUID,PARTTYPE "$DISK"
dumpe2fs -h "$DATA" 2>/dev/null | grep -i '^Filesystem features:'
sed -n '/^menuentry "Puppy/,/^}/p' "$E/grub.cfg" | grep -E '^\s*(menuentry|linux|initrd) '
find "$E" -type f | sed "s|^$E||" | sort
efibootmgr -v | grep -Ev '^ +(dp|data):' || true
grep -iE '^(permitrootlogin|passwordauthentication|port) ' "$W/sshd-T.txt"
ssh-keygen -lf "$R/etc/ssh/ssh_host_ed25519_key.pub" 2>/dev/null || cat "$R/etc/ssh/ssh_host_ed25519_key.pub"

step "unmounting"
sync
teardown_chroot() {
    local pids m
    pids=$(in_chroot_procs)
    # shellcheck disable=SC2086
    [[ -z $pids ]] || { echo "stopping processes left in the chroot: $pids"; kill $pids 2>/dev/null; sleep 2; kill -9 $pids 2>/dev/null || true; }
    for m in etc/resolv.conf var/cache/man var/cache/apt var/lib/apt/lists tmp run proc dev; do umount "$R/$m"; done
    umount "$R"
}
teardown_chroot
for l in z f k p b a; do umount "$W/l/$l"; done
umount "$E"
# The save folder: the overlay's work dir left empty (the initrd makes
# what it needs), whiteouts only as 0:0 character devices.
rm -rf "${SAVE:?}/work" && install -d -m 755 "$SAVE/work"
bad=$(find "$SAVE/upper" -type c ! -exec sh -c '[ "$(stat -c %t,%T "$1")" = 0,0 ]' sh {} \; -print)
[[ -z $bad ]] || die "the save layer has device nodes that aren't whiteouts: $bad"
for d in dev proc run tmp var/lib/apt/lists var/cache/apt/archives; do
    [[ -z $(find "$SAVE/upper/$d" -mindepth 1 -maxdepth 1 2>/dev/null | head -n 1) ]] || die "the save layer has /$d contents"
done
echo "save layer: $(du -sh "$SAVE/upper" | cut -f1), $(find "$SAVE/upper" | wc -l) entries, $(find "$SAVE/upper" -type c | wc -l) whiteouts"
(cd "$SAVE/upper" && find . -mindepth 1 -maxdepth 2 | sort | sed 's/^/    /' | head -n 60)
df -h "$W/data"
umount "$W/data"
sync
trap - EXIT
teardown
rmdir "$W"
sync
echo BKO-PUPPY-INSTALL-OK
