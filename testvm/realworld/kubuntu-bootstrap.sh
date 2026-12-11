#!/bin/bash
# Install Kubuntu 26.04.1 LTS on a real machine from another running Linux
# (the BackOtter rescue stick), the way Kubuntu's own installer, Calamares
# 3.3.14, does "Erase disk" with "Encrypt system" and btrfs chosen, for
# BackShot1 (docs/design/kubuntu.md).  The installer's exec sequence is
# replayed step by step from its settings and module code (the ISO's
# /etc/calamares and calamares/modules/*), and the tools it runs on the live
# system (sfdisk, mkfs, cryptsetup, btrfs, rsync, chattr, mkswap) are the
# live system's own: the ISO's squashfs under a tmpfs overlay, chrooted
# into, as the live session is.  As root, on the rescue:
#
#   kubuntu-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       kubuntu-26.04.1-desktop-amd64.iso, its signature already
#             checked (gpg, on the build hosts); its sha256 is checked here
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the volume's passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at the
#             installer's "Encrypt system" and at each boot until bs1-adopt)
#
# The disk, as Calamares 3.3.14 and kpmcore 25.12 make it (UEFI, GPT; the
# partition module's doAutopartition and Kubuntu's partitionLayout):
#   p1  at 2 MiB, 300 MiB (Calamares's built-in recommended ESP size), FAT32
#       (mkfs.fat -F32 -I), no label, /boot/efi
#   p2  4 GiB ext4 (mkfs.ext4 -qF), GPT name and label kubuntu_boot, /boot,
#       not encrypted (noEncrypt)
#   p3  the rest, GPT name kubuntu_2604: LUKS2 (kpmcore's luksFormat:
#       --use-random --key-size 512 --hash sha512 --type luks2, cryptsetup's
#       other defaults), opened as luks-<LUKS UUID>, holding btrfs (mkfs.btrfs
#       --force) labelled kubuntu_2604 with subvolumes @ (/), @home (/home)
#       and @swap (/swap, the swap file's: initialSwapChoice file)
# Mount options are the mount module's, with its slip: it takes a partition's
# disk name by stripping digits from the base name, so for nvme0n1p3 it reads
# /sys/block/nvme0n1p/queue/rotational, finds nothing and takes the disk for
# a hard disk; the fstab module gets nvme0n1 right.  So on the A100's NVMe:
# btrfs defaults,noatime,autodefrag (no discard, compress=lzo), /boot and the
# ESP defaults (fstab.conf's efiMountOptions is read by nothing in 3.3), and
# /tmp a tmpfs (the fstab module's SSD rule).  The swap file is
# /swap/swapfile, 512 MiB of written zeros, chattr +C +m, mode 600, mkswap.
# crypttab: luks-<UUID> UUID=<UUID> none, and no options: with /boot outside
# LUKS the fstab module drops crypttabOptions (luks,keyscript=/bin/cat);
# luksbootkeyfile makes no /crypto_keyfile.bin ("/boot partition is not
# encrypted"); initramfscfg installs encrypt_hook_nokey as
# /usr/share/initramfs-tools/hooks/encrypt_hook.  grubcfg (overwrite false,
# /etc/default/grub present) sets only GRUB_CMDLINE_LINUX_DEFAULT ('quiet
# cryptdevice=UUID=<UUID>:luks-<UUID> root=/dev/mapper/luks-<UUID> splash':
# no dracut, so the non-systemd form) and GRUB_DISTRIBUTOR ('Kubuntu');
# grubcfg.conf's defaults (GRUB_ENABLE_CRYPTODISK) apply only when it
# writes a new file, and its own GRUB_ENABLE_CRYPTODISK=y only when /boot is
# encrypted, so neither is written.  The bootloader module: grub-install
# --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=ubuntu
# --force (Ubuntu's grub-install puts shim, GRUB and its helpers in
# EFI/ubuntu and makes the NVRAM entry), the debconf grub-efi/install_devices
# answer, then installEFIFallback's copy of EFI/ubuntu/grubx64.efi over
# EFI/BOOT/bootx64.efi (the ESP is FAT: whatever case grub-install gave it),
# then grub-mkconfig -o /boot/grub/grub.cfg.  The packages module removes
# ^live-*, calamares and its settings, cifs-utils and
# kubuntu-installer-prompt, then autoremoves; automirror writes
# ubuntu.sources (archive.ubuntu.com: the A100's country has no subdomain in
# its table) and removes sources.list; add386arch, rmcdrom and the logs.
#
# A stock installer-made system: unlocked at boot by the typed passphrase
# (initramfs-tools' cryptroot asks on the screen), no key file, no
# BackShot1 hook (bs1-adopt's family D adds its keyscript afterwards,
# testvm/realworld/backshot1/bs1-luks).  The user "tester" in Kubuntu's
# defaultGroups (sambashare made as a system group), a random password in
# /root/tester-password (mode 600, printed nowhere); root's password stays
# locked (setRootPassword false); the locale en_US.UTF-8, the time zone
# Europe/Paris, the US keyboard (the image's own).  Then, for BackShot1 only:
# openssh-server from the online archive (the image has avahi-daemon), root
# by key only, the fixed host key, sshd and avahi enabled (HOSTNAME.local).
# Needs the stick's wired network (the installer's own apt-get update and
# the archive).  The passphrase is read only by cryptsetup, from KEYS_DIR on
# its stdin: never printed, logged, copied or put on a command line, and
# checked to be in no file of the new system.  Prints BKO-KUBUNTU-INSTALL-OK.
#
# Where this is not the installer: grub-mkconfig runs with os-prober off (a
# build-time grub.d drop-in, removed after), so the stick and the backup
# drive aren't listed in the new grub.cfg; the live session's own state
# (fixconkeys' loadkeys on the live console, the session's logs in
# /var/log/installer, a country mirror from GeoIP) is stood in for as noted
# where each happens; pkgselect's buttons are all left off.

set -euo pipefail
USAGE="usage: kubuntu-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_SHA256=831e4d4bb85098339ba43d3502cd6619b27e76daf37246a084cd68a6413090b8
# The installer's layout (partition.conf, Calamares's built-in ESP size and
# its 2 MiB gap before the ESP on UEFI).
ESP_START_MIB=2
ESP_MIB=300
BOOT_MIB=4096
BOOT_NAME=kubuntu_boot
ROOT_NAME=kubuntu_2604
GUID_ESP=C12A7328-F81F-11D2-BA4B-00A0C93EC93B
GUID_LINUX=0FC63DAF-8483-4772-8E79-3D69D8477DE4
SWAP_FILE_MIB=512
EFI_ID=ubuntu
# What a person picks in the installer's pages.
TZONE=Europe/Paris
LOCALE=en_US.UTF-8
USERNAME=tester
W=/run/bko-kubuntu
umask 022    # the installer's: the files written below get its modes

die() { echo "kubuntu-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# --- The installer's rules, as functions (the unit tests run them) -----------------------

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

# layout_sfdisk SECTOR_BYTES: the partition table, as sfdisk input.
layout_sfdisk() {
    local mib=$((1048576 / $1)) s1 s2 s3
    s1=$((ESP_START_MIB * mib))
    s2=$((s1 + ESP_MIB * mib))
    s3=$((s2 + BOOT_MIB * mib))
    echo "label: gpt"
    echo "start=$s1, size=$((ESP_MIB * mib)), type=$GUID_ESP"
    echo "start=$s2, size=$((BOOT_MIB * mib)), type=$GUID_LINUX, name=\"$BOOT_NAME\""
    echo "start=$s3, type=$GUID_LINUX, name=\"$ROOT_NAME\""
}

# mount_module_disk PARTITION: the disk whose rotational flag the mount
# module reads (its disk_name_for_partition tests the base name for a
# /dev/nvme prefix, which a base name never has, so it only strips digits).
mount_module_disk() { printf '%s\n' "${1##*/}" | sed 's/[0-9]*$//'; }
# fstab_module_disk PARTITION: the fstab module's, which gets NVMe and MMC
# right.
fstab_module_disk() {
    case ${1##*/} in
        nvme*|mmcblk*) printf '%s\n' "${1##*/}" | sed 's/p[0-9][0-9]*$//' ;;
        *) printf '%s\n' "${1##*/}" | sed 's/[0-9]*$//' ;;
    esac
}
# disk_ssd SYS_BLOCK DISK: yes when SYS_BLOCK/DISK/queue/rotational says 0.
disk_ssd() {
    if [[ -f $1/$2/queue/rotational && $(cat "$1/$2/queue/rotational") == 0 ]]; then echo yes; else echo no; fi
}
# mount_options FS SSD: mount.conf's mountOptions; anything without an
# entry (the ESP's "efi", vfat, the swap subvolume's "btrfs_swap") takes
# the "default" entry, defaults, which has no ssdOptions.
mount_options() {
    case $1 in
        btrfs) if [[ $2 == yes ]]; then echo defaults,noatime,autodefrag,discard,compress=lzo; else echo defaults,noatime,autodefrag; fi ;;
        ext4|jfs|xfs|swap) if [[ $2 == yes ]]; then echo discard; else echo defaults; fi ;;
        *) echo defaults ;;
    esac
}

# fstab_line DEVICE MOUNTPOINT FS OPTIONS CHECK, crypttab_line NAME DEVICE
# PASSWORD OPTIONS: the fstab module's print_fstab_line and
# print_crypttab_line (Python's "{:41} {:<14} {:<7} {:<10} 0 {}" and
# "{:21} {:<45} {} {}", the last with a trailing space when there are no
# options).
fstab_line() { printf '%-41s %-14s %-7s %-10s 0 %s\n' "$1" "$2" "$3" "$4" "$5"; }
crypttab_line() { printf '%-21s %-45s %s %s\n' "$1" "$2" "$3" "$4"; }

# fstab_text ESP_UUID BOOT_UUID MAPPER ROOT_OPTS BOOT_OPTS ESP_OPTS ROOT_SSD:
# /etc/fstab: the partitions in disk order, the btrfs one once per
# subvolume (the mount module's btrfsSubvolumes: /@, /@home, then /@swap
# for the swap file, mounted with the "btrfs_swap" options), the swap file,
# and /tmp on a tmpfs when the root's disk is an SSD.
fstab_text() {
    cat <<'EOF'
# /etc/fstab: static file system information.
#
# Use 'blkid' to print the universally unique identifier for a device; this may
# be used with UUID= as a more robust way to name devices that works even if
# disks are added and removed. See fstab(5).
#
# <file system>             <mount point>  <type>  <options>  <dump>  <pass>
EOF
    fstab_line "UUID=$1" /boot/efi vfat "$6" 2
    fstab_line "UUID=$2" /boot ext4 "$5" 2
    fstab_line "/dev/mapper/$3" / btrfs "subvol=/@,$4" 0
    fstab_line "/dev/mapper/$3" /home btrfs "subvol=/@home,$4" 0
    fstab_line "/dev/mapper/$3" /swap btrfs "subvol=/@swap,$(mount_options btrfs_swap no)" 0
    fstab_line /swap/swapfile swap swap defaults 0
    if [[ $7 == yes ]]; then fstab_line tmpfs /tmp tmpfs defaults,noatime,mode=1777 0; fi
}

# crypttab_text MAPPER LUKS_UUID: /etc/crypttab, the root's line with
# password none and no options (/boot is not encrypted).
crypttab_text() {
    cat <<'EOF'
# /etc/crypttab: mappings for encrypted partitions.
#
# Each mapped device will be created in /dev/mapper, so your /etc/fstab
# should use the /dev/mapper/<name> paths for encrypted devices.
#
# See crypttab(5) for the supported syntax.
#
# NOTE: You need not list your root (/) partition here, but it must be set up
#       beforehand by the initramfs (/etc/mkinitcpio.conf). The same applies
#       to encrypted swap, which should be set up with mkinitcpio-openswap
#       for resume support.
#
# <name>               <device>                         <password> <options>
EOF
    crypttab_line "$1" "UUID=$2" none ""
}

# grub_cmdline LUKS_UUID MAPPER PLYMOUTH SYSTEMD_NAMING [EXISTING...]: the
# grubcfg module's kernel parameters: quiet, the root's LUKS parameters
# (systemd naming, with dracut or mkinitcpio's systemd hook: rd.luks.uuid;
# else cryptdevice= and root=), splash with Plymouth, then each existing
# GRUB_CMDLINE_LINUX_DEFAULT parameter whose name isn't there yet, nor
# quiet, resume or splash.
grub_cmdline() {
    local uuid=$1 map=$2 ply=$3 sd=$4 p q n have out
    local params=(quiet)
    shift 4
    if [[ $sd == yes ]]; then
        params+=("rd.luks.uuid=$uuid")
    else
        params+=("cryptdevice=UUID=$uuid:$map" "root=/dev/mapper/$map")
    fi
    [[ $ply != yes ]] || params+=(splash)
    for p in "$@"; do
        n=${p%%=*}
        case $n in quiet|resume|splash) continue ;; esac
        have=no
        for q in "${params[@]}"; do [[ ${q%%=*} != "$n" ]] || have=yes; done
        [[ $have == yes ]] || params+=("$p")
    done
    out="${params[*]}"
    printf '%s\n' "$out"
}

# grub_default_params FILE: the parameters of FILE's GRUB_CMDLINE_LINUX_DEFAULT
# lines, as the grubcfg module reads them (the line stripped, the value's
# quotes stripped at its ends, split on white space).
grub_default_params() {
    awk '{ sub(/^[ \t]+/, ""); sub(/[ \t\r]+$/, "") }
         /^GRUB_CMDLINE_LINUX_DEFAULT/ {
             v = $0; sub(/^GRUB_CMDLINE_LINUX_DEFAULT[ \t]*=[ \t]*/, "", v)
             sub(/^["\047]+/, "", v); sub(/["\047]+$/, "", v)
             n = split(v, a, /[ \t]+/); for (i = 1; i <= n; i++) if (a[i] != "") print a[i]
         }' "$1"
}

# grub_default_rewrite FILE CMDLINE DISTRIBUTOR: FILE as the grubcfg module's
# update_existing_config writes it: every line stripped; the first line
# whose key (leading #s dropped) is GRUB_SAVEDEFAULT (when FILE sets it: the
# root is btrfs), GRUB_CMDLINE_LINUX_DEFAULT or GRUB_DISTRIBUTOR becomes
# KEY='VALUE'; keys no line had are appended.
grub_default_rewrite() {
    local savedefault=no
    if awk '{ sub(/^[ \t]+/, "") } /^GRUB_SAVEDEFAULT/ { f = 1 } END { exit !f }' "$1"; then savedefault=yes; fi
    awk -v sd="$savedefault" -v cmd="$2" -v dist="$3" '
        BEGIN {
            n = 0
            if (sd == "yes") { k[++n] = "GRUB_SAVEDEFAULT"; v["GRUB_SAVEDEFAULT"] = "false" }
            k[++n] = "GRUB_CMDLINE_LINUX_DEFAULT"; v["GRUB_CMDLINE_LINUX_DEFAULT"] = "\047" cmd "\047"
            k[++n] = "GRUB_DISTRIBUTOR"; v["GRUB_DISTRIBUTOR"] = "\047" dist "\047"
        }
        {
            line = $0; sub(/^[ \t\r\f\v]+/, "", line); sub(/[ \t\r\f\v]+$/, "", line)
            if (index(line, "=")) {
                key = line; sub(/^#+/, "", key); key = substr(key, 1, index(key, "=") - 1)
                sub(/^[ \t]+/, "", key); sub(/[ \t]+$/, "", key)
                if ((key in v) && !(key in done)) { print key "=" v[key]; done[key] = 1; next }
            }
            print line
        }
        END { for (i = 1; i <= n; i++) if (!(k[i] in done)) print k[i] "=" v[k[i]] }' "$1"
}

# locale_gen_rewrite FILE LOCALE: FILE as the localecfg module's
# rewrite_locale_gen leaves it, LOCALE (and en_US.UTF-8, always) enabled:
# the file as it was, then a "Locales enabled by Calamares" block with the
# commented-out lines for them that no active line already gives.
locale_gen_rewrite() {
    awk -v want="$2" '
        function trim(s) { sub(/^[ \t\r\n\f\v]+/, "", s); sub(/[ \t\r\n\f\v]+$/, "", s); return s }
        BEGIN { nv = 0; vals[++nv] = want; if (want != "en_US.UTF-8") vals[++nv] = "en_US.UTF-8"; ne = 0 }
        {
            c = ($0 ~ /^ *#/)
            l = $0; sub(/^ *#/, "", l); unc = trim(l)
            f = unc; sub(/#.*$/, "", f); f = trim(f)
            loc = ""
            if (split(f, fs, /[ \t\r\n\f\v]+/) == 2 && f != "") { loc = unc; sub(/[ \t\r\n\f\v].*$/, "", loc) }
            if (!c) seen[loc] = 1
            else for (i = 1; i <= nv; i++) if (loc != "" && index(loc, vals[i]) == 1) {
                if (!(loc in en)) order[++ne] = loc
                en[loc] = unc
            }
            print
        }
        END {
            printf "\n###\n#\n# Locales enabled by Calamares\n"
            for (i = 1; i <= ne; i++) if (!(order[i] in seen)) { print en[order[i]]; seen[order[i]] = 1 }
            for (i = 1; i <= nv; i++) if (!(vals[i] in seen)) printf "# Missing: %s\n", vals[i]
        }' "$1"
}

# locale_conf_text LOCALE: localecfg's /etc/locale.conf (and
# /etc/default/locale): the locale module's localeConf, a QVariantMap, so
# in key order, every key LOCALE.
locale_conf_text() {
    local k
    for k in LANG LC_ADDRESS LC_IDENTIFICATION LC_MEASUREMENT LC_MONETARY LC_NAME LC_NUMERIC LC_PAPER LC_TELEPHONE LC_TIME; do
        printf '%s=%s\n' "$k" "$1"
    done
}

# hosts_text HOSTNAME: the users module's /etc/hosts.
hosts_text() {
    printf '# Standard host addresses\n127.0.0.1  localhost\n::1        localhost ip6-localhost ip6-loopback\nff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n'
    printf '# This host address\n127.0.1.1  %s\n' "$1"
}

# --- Arguments --------------------------------------------------------------------------
[[ $# -eq 4 ]] || die "$USAGE"
SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
[[ $EUID -eq 0 ]] || die "run it as root"
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
[[ -s $ISO ]] || die "no $ISO"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
KEY=$KEYS/disk-passphrase
check_passphrase "$KEY"
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot losetup cryptsetup find realpath cmp gzip od; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true

step "checking $(basename "$ISO")"
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256 (kubuntu-26.04.1-desktop-amd64.iso)"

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
part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }
ESP=$(part 1) BOOTP=$(part 2) ROOTP=$(part 3)

# --- The live system: the ISO's squashfs under a tmpfs, chrooted into -----------------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.  The target is mounted inside the live root, at the
# installer's /tmp/calamares-root-*, so the live tools see it.
MAP=""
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
cleanup() {
    set +e
    teardown
    if [[ -n $MAP && -e /dev/mapper/$MAP ]]; then cryptsetup close "$MAP"; fi
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "kubuntu-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-kubuntu "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
SQFS=$W/iso/casper/filesystem.squashfs
[[ -f $SQFS && -f $W/iso/casper/vmlinuz && -f $W/iso/.disk/info ]] || die "$ISO has no casper/filesystem.squashfs, casper/vmlinuz or .disk/info"
mount -t squashfs -o loop,ro "$SQFS" "$W/lower"
SQ=$W/lower L=$W/live
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
grep -qx 'VERSION="26.04.1 LTS (Resolute Raccoon)"' "$L/usr/lib/os-release" || die "the ISO's live root isn't Ubuntu 26.04.1"
[[ -f $L/etc/calamares/branding/kubuntu/branding.desc ]] || die "the ISO's live root has no Kubuntu Calamares branding"
echo "image: $(. "$L/usr/lib/os-release" && echo "$PRETTY_NAME"), $(cat "$W/iso/.disk/info")"
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
mkdir -p "$L/cdrom"; mount --bind "$W/iso" "$L/cdrom"
live() { chroot "$L" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
for t in sfdisk mkfs.fat mkfs.ext4 e2label cryptsetup mkfs.btrfs btrfs rsync chattr mkswap systemd-machine-id-setup cp gzip; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done
DISTRIBUTOR=$(awk '$1 == "bootloaderEntryName:" { print $2; exit }' "$L/etc/calamares/branding/kubuntu/branding.desc")
[[ $DISTRIBUTOR == Kubuntu ]] || die "the branding's bootloaderEntryName is \"$DISTRIBUTOR\", not Kubuntu"
NOKEY_HOOK=$SQ/usr/lib/x86_64-linux-gnu/calamares/modules/initramfscfg/encrypt_hook_nokey
[[ -s $NOKEY_HOOK ]] || die "the image has no initramfscfg/encrypt_hook_nokey"

# --- partition: erase, the table, the file systems, LUKS ------------------------------
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
for m in $(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 == "crypt" { print $1 }'); do cryptsetup close "$m"; done
for n in $(lsblk -lnpo NAME "$DISK"); do swapoff "$n" 2>/dev/null || true; done
lsblk -lnpo NAME "$DISK" | sort -r | xargs wipefs -aq
# Zero the first 4 MiB and the last 1 MiB (old GPT backup header, signatures).
sectors=$(blockdev --getsz "$DISK")
dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none
blockdev --rereadpt "$DISK" 2>/dev/null || true
udevadm settle

step "partitioning: ESP ${ESP_MIB} MiB at ${ESP_START_MIB} MiB, $BOOT_NAME ${BOOT_MIB} MiB, $ROOT_NAME the rest"
lss=$(blockdev --getss "$DISK")
layout_sfdisk "$lss" | live sfdisk --quiet --wipe always "$DISK"
udevadm settle
for _ in $(seq 20); do [[ -b $ESP && -b $BOOTP && -b $ROOTP ]] && break; sleep 1; udevadm settle; done
[[ -b $ESP && -b $BOOTP && -b $ROOTP ]] || die "no $ESP, $BOOTP and $ROOTP after partitioning"
for p in "$ESP" "$BOOTP" "$ROOTP"; do dd if=/dev/zero of="$p" bs=1M count=4 conv=fsync status=none; done

step "file systems and LUKS2, with the live system's tools (kpmcore's commands)"
live mkfs.fat -F32 -I "$ESP" >/dev/null
live mkfs.ext4 -qF "$BOOTP"
live e2label "$BOOTP" "$BOOT_NAME"
live cryptsetup --use-random --key-size 512 --hash sha512 --batch-mode --force-password --type luks2 \
    luksFormat --key-file=- "$ROOTP" <"$KEY"
LUKS_UUID=$(live cryptsetup luksUUID "$ROOTP")
[[ $LUKS_UUID =~ ^[0-9a-f-]{36}$ ]] || die "$ROOTP's LUKS UUID is \"$LUKS_UUID\""
MAP=luks-$LUKS_UUID
live cryptsetup open --key-file=- "$ROOTP" "$MAP" <"$KEY"
live cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID|Label):|^\s+(cipher|PBKDF|Hash):' || true
udevadm settle
live mkfs.btrfs --force "/dev/mapper/$MAP" >/dev/null
live btrfs filesystem label "/dev/mapper/$MAP" "$ROOT_NAME"
udevadm settle
uuid() { blkid -s UUID -o value "$1"; }
ESP_UUID=$(uuid "$ESP") BOOT_UUID=$(uuid "$BOOTP")
[[ -n $ESP_UUID && -n $BOOT_UUID ]] || die "no UUID for $ESP or $BOOTP"

# --- mount ------------------------------------------------------------------------------
# The mount module's SSD test (its slip on NVMe), and the fstab module's.
mount_ssd=$(disk_ssd /sys/block "$(mount_module_disk "$ROOTP")")
fstab_ssd=$(disk_ssd /sys/block "$(fstab_module_disk "$ROOTP")")
ROOT_OPTS=$(mount_options btrfs "$mount_ssd")
BOOT_OPTS=$(mount_options ext4 "$mount_ssd")
ESP_OPTS=$(mount_options efi "$mount_ssd")
SWAPVOL_OPTS=$(mount_options btrfs_swap "$mount_ssd")
echo "mount module: $(mount_module_disk "$ROOTP") ssd=$mount_ssd; fstab module: $(fstab_module_disk "$ROOTP") ssd=$fstab_ssd"
TL=$(live mktemp -d /tmp/calamares-root-XXXXXXXX)
T=$L$TL
step "mounting the target at $TL (btrfs: $ROOT_OPTS)"
mount -t btrfs -o "$ROOT_OPTS" "/dev/mapper/$MAP" "$T"
for s in @ @home @swap; do live btrfs subvolume create "$TL/$s" >/dev/null; done
umount "$T"
mount -t btrfs -o "subvol=/@,$ROOT_OPTS" "/dev/mapper/$MAP" "$T"
mkdir -p "$T/home"; mount -t btrfs -o "subvol=/@home,$ROOT_OPTS" "/dev/mapper/$MAP" "$T/home"
mkdir -p "$T/swap"; mount -t btrfs -o "subvol=/@swap,$SWAPVOL_OPTS" "/dev/mapper/$MAP" "$T/swap"
mkdir -p "$T/boot"; mount -t ext4 -o "$BOOT_OPTS" "$BOOTP" "$T/boot"
mkdir -p "$T/boot/efi"; mount -t vfat -o "$ESP_OPTS" "$ESP" "$T/boot/efi"
# mount.conf's extraMounts, in the module's order (by mount point).  /dev is
# a plain bind, as the installer's (no /dev/pts).  /run/systemd/resolve:
# the live session's resolver; here a copy of the stick's resolv.conf.
mkdir -p "$T/cdrom"; mount --bind "$W/iso" "$T/cdrom"
mkdir -p "$T/dev"; mount --bind /dev "$T/dev"
mkdir -p "$T/proc"; mount -t proc proc "$T/proc"
mkdir -p "$T/run"; mount -t tmpfs tmpfs "$T/run"
mkdir -p "$T/run/systemd/resolve"; cp -L /etc/resolv.conf "$T/run/systemd/resolve/stub-resolv.conf"
cp -L /etc/resolv.conf "$T/run/systemd/resolve/resolv.conf"
if [[ -d /run/udev ]]; then mkdir -p "$T/run/udev"; mount --bind /run/udev "$T/run/udev"; fi
mkdir -p "$T/sys"; mount -t sysfs sysfs "$T/sys"
mount -t efivarfs efivarfs "$T/sys/firmware/efi/efivars"

# --- unpackfs ---------------------------------------------------------------------------
step "unpackfs: rsync of casper/filesystem.squashfs to /"
mkdir -p "$L/tmp/bko-squashfs"; mount --bind "$SQ" "$L/tmp/bko-squashfs"
t0=$(date +%s)
set +e
live rsync -aHAXSr '--filter=-x trusted.overlay.*' --exclude /proc/ --exclude /sys/ --exclude /dev/ \
    --exclude /run/ --exclude /run/udev/ --exclude /sys/firmware/efi/efivars/ --exclude /run/systemd/resolve/ \
    --exclude /cdrom/ /tmp/bko-squashfs/ "$TL"
rc=$?
set -e
# 23: xattrs the ESP's FAT can't hold, which the installer lets pass.
[[ $rc -eq 0 || $rc -eq 23 ]] || die "rsync failed with $rc"
umount "$L/tmp/bko-squashfs"; rmdir "$L/tmp/bko-squashfs"
[[ $(stat -c %a "$T") != 777 ]] || chmod 755 "$T"
echo "copy took $(( $(date +%s) - t0 )) s (rsync $rc), $(du -sh -x "$T" | cut -f1) in /"
# Files written below from outside the target: none may be a link out of it
# (an absolute link would land on the stick's own file).
for f in etc/fstab etc/crypttab etc/locale.gen etc/locale.conf etc/default/locale etc/timezone etc/hostname \
    etc/hosts etc/sddm.conf etc/netplan/01-network-manager-all.yaml etc/default/grub etc/sudoers.d/10-installer \
    etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf etc/apt/sources.list.d/ubuntu.sources \
    usr/share/initramfs-tools/hooks/encrypt_hook root/tester-password etc/default/grub.d/zz-bko-build-no-os-prober.cfg; do
    [[ ! -L $T/$f || $(readlink "$T/$f") != /* ]] || die "the image's /$f is a link to $(readlink "$T/$f")"
done
in_root() { chroot "$T" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root LANG=C.UTF-8 DEBIAN_FRONTEND=noninteractive "$@"; }
kvers=("$T"/usr/lib/modules/*/)
[[ ${#kvers[@]} -eq 1 && -d ${kvers[0]} ]] || die "the image has ${#kvers[@]} kernels in /usr/lib/modules; Kubuntu's live image has one"
kver=$(basename "${kvers[0]}")
[[ -s $T/boot/vmlinuz-$kver && -s $T/boot/initrd.img-$kver ]] || die "the image's /boot has no vmlinuz-$kver or initrd.img-$kver"
# No os-prober while building (grub-mkconfig, and the postinsts' update-grub,
# would list the stick and the backup drive); a grub.d drop-in, as Ubuntu's
# grub-mkconfig resets the environment's value; gone again below.
no_prober=$T/etc/default/grub.d/zz-bko-build-no-os-prober.cfg
[[ -d $T/etc/default/grub.d ]] || die "the image has no /etc/default/grub.d"
echo 'GRUB_DISABLE_OS_PROBER=true' >"$no_prober"
printf '#!/bin/sh\nexit 101\n' >"$T/usr/sbin/policy-rc.d"
chmod 755 "$T/usr/sbin/policy-rc.d"

# --- machineid --------------------------------------------------------------------------
step "machineid, fstab and the swap file, crypttab"
rm -f "$T/etc/machine-id" "$T/var/lib/dbus/machine-id"
live systemd-machine-id-setup --root="$TL" >/dev/null
[[ -s $T/etc/machine-id ]] || die "systemd-machine-id-setup made no /etc/machine-id"
mkdir -p "$T/var/lib/dbus"; ln -s /etc/machine-id "$T/var/lib/dbus/machine-id"

# --- fstab ------------------------------------------------------------------------------
# create_swapfile: an empty file, no COW and no compression, then the zeros
# written out in full (16 KiB at a time), mode 600, mkswap.
: >"$T/swap/swapfile"
live chattr +C +m "$TL/swap/swapfile"
dd if=/dev/zero of="$T/swap/swapfile" bs=16384 count=$((SWAP_FILE_MIB * 64)) status=none
chmod 600 "$T/swap/swapfile"
live mkswap "$TL/swap/swapfile" >/dev/null
fstab_text "$ESP_UUID" "$BOOT_UUID" "$MAP" "$ROOT_OPTS" "$BOOT_OPTS" "$ESP_OPTS" "$fstab_ssd" >"$T/etc/fstab"
crypttab_text "$MAP" "$LUKS_UUID" >"$T/etc/crypttab"
sed 's/^/    /' "$T/etc/fstab" | grep -v '^    #'
sed 's/^/    /' "$T/etc/crypttab" | grep -v '^    #'

# --- locale (the time zone), keyboard, localecfg, luksbootkeyfile -------------------------
step "time zone $TZONE, locale $LOCALE"
[[ -e $T/usr/share/zoneinfo/$TZONE ]] || die "the image has no zoneinfo for $TZONE"
rm -f "$T/etc/localtime"
in_root ln -s "/usr/share/zoneinfo/$TZONE" /etc/localtime
echo "$TZONE" >"$T/etc/timezone"
# keyboard: the US layout, which the image's /etc/default/keyboard already
# has (the keyboard module writes the same lines).
grep -qx 'XKBLAYOUT="us"' "$T/etc/default/keyboard" || die "the image's /etc/default/keyboard isn't the US layout"
locale_gen_rewrite "$T/etc/locale.gen" "$LOCALE" >"$W/locale.gen"
cat "$W/locale.gen" >"$T/etc/locale.gen"
in_root locale-gen >/dev/null
locale_conf_text "$LOCALE" >"$T/etc/locale.conf"
# /etc/default/locale is the image's link to ../locale.conf: written
# through, as the module's open() does.
locale_conf_text "$LOCALE" >"$T/etc/default/locale"
# luksbootkeyfile: "/boot partition is not encrypted, skipping keyfile
# creation."

# --- users ------------------------------------------------------------------------------
step "users: $USERNAME, host name $HOST"
in_root getent group sambashare >/dev/null || in_root groupadd --system sambashare
in_root useradd -m -U -s /bin/bash -c "$USERNAME" "$USERNAME"
in_root usermod -aG adm,cdrom,dip,lpadmin,plugdev,sambashare,sudo "$USERNAME"
in_root chown -R "$USERNAME:$USERNAME" "/home/$USERNAME"
umask 077
pw=$(head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20)
printf '%s\n' "$pw" >"$T/root/tester-password"
umask 022
chmod 600 "$T/root/tester-password"
printf '%s:%s\n' "$USERNAME" "$pw" | in_root chpasswd -c SHA512
unset pw
printf '%%sudo ALL=(ALL) ALL\n' >"$T/etc/sudoers.d/10-installer"
chmod 440 "$T/etc/sudoers.d/10-installer"
echo "$HOST" >"$T/etc/hostname"
hosts_text "$HOST" >"$T/etc/hosts"

# --- displaymanager, networkcfg, hwclock ----------------------------------------------
[[ ! -e $T/etc/sddm.conf ]] || die "the image has an /etc/sddm.conf, which the displaymanager module would merge into"
printf '[Autologin]\nSession=plasma\n\n' >"$T/etc/sddm.conf"
# networkcfg: no /usr/lib/netplan/00-network-manager-all.yaml, so it writes
# its own renderer file over the image's; resolv.conf stays the image's link.
if [[ ! -e $T/usr/lib/netplan/00-network-manager-all.yaml ]]; then
    printf '# This file was written by calamares.\nnetwork:\n  version: 2\n  renderer: NetworkManager\n' \
        >"$T/etc/netplan/01-network-manager-all.yaml"
    chmod 600 "$T/etc/netplan/01-network-manager-all.yaml"
fi
in_root hwclock --systohc --utc 2>/dev/null || in_root hwclock --systohc --utc --directisa 2>/dev/null ||
    echo "hwclock: neither the RTC nor the ISA method worked (the installer goes on too)"

# --- shellprocess: kerncopy, LP#1829805, fixconkeys --------------------------------------
step "the kernel from casper, fixconkeys, initramfscfg and initramfs"
live cp /cdrom/casper/vmlinuz "$TL/boot/vmlinuz-$kver"
in_root touch "/boot/initrd.img-$kver"
# fixconkeys: part 2 runs loadkeys on the live console (not here: it only
# changes the running console), saves the console setup and removes itself.
in_root setupcon --save-only || echo "setupcon --save-only failed (fixconkeys-part2 goes on too)"
rm -f "$T/usr/libexec/fixconkeys-part2"

# --- initramfscfg, initramfs ------------------------------------------------------------
cp --preserve=mode,timestamps "$NOKEY_HOOK" "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
chown 0:0 "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
chmod 755 "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
printf 'UMASK=0077\n' >"$T/etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf"
in_root update-initramfs -k "$kver" -c -t
[[ -s $T/boot/initrd.img-$kver ]] || die "no /boot/initrd.img-$kver"
initrd_list=$(in_root lsinitramfs "/boot/initrd.img-$kver")
grep -qE '^(\./)?cryptroot/crypttab$' <<<"$initrd_list" || die "the initramfs has no cryptroot/crypttab: it couldn't unlock the root"
grep -qE '^(\./)?etc/crypttab$' <<<"$initrd_list" || die "the initramfs has no etc/crypttab (encrypt_hook)"
! grep -qE '^(\./)?crypto_keyfile\.bin$' <<<"$initrd_list" || die "the initramfs has a crypto_keyfile.bin"

# --- grubcfg ----------------------------------------------------------------------------
step "grubcfg, the boot loader"
plymouth=no; in_root sh -c 'which plymouth' >/dev/null 2>&1 && plymouth=yes
sdnaming=no; in_root sh -c 'which dracut' >/dev/null 2>&1 && sdnaming=yes
if in_root sh -c 'grep -q "^HOOKS.*systemd" /etc/mkinitcpio.conf' 2>/dev/null; then sdnaming=yes; fi
# shellcheck disable=SC2046
cmdline=$(grub_cmdline "$LUKS_UUID" "$MAP" "$plymouth" "$sdnaming" $(grub_default_params "$T/etc/default/grub"))
grub_default_rewrite "$T/etc/default/grub" "$cmdline" "$DISTRIBUTOR" >"$W/grub.default"
rm "$T/etc/default/grub"
cat "$W/grub.default" >"$T/etc/default/grub"
grep -E '^GRUB_(CMDLINE_LINUX_DEFAULT|DISTRIBUTOR|ENABLE_CRYPTODISK|SAVEDEFAULT)=' "$T/etc/default/grub" | sed 's/^/    /'

# --- contextualprocess@before_bootloader: the signed boot packages from the ISO ------------
in_root mkdir /tmp/calamares-cdrom-sources
in_root cp /etc/apt/sources.list.d/cdrom.sources /tmp/calamares-cdrom-sources/
in_root apt-get -o Dir::Etc::sourceparts=/tmp/calamares-cdrom-sources update >/dev/null
bits=$(cat /sys/firmware/efi/fw_platform_size 2>/dev/null || echo 64)
[[ $bits == 64 ]] || die "the firmware is ${bits}-bit: the installer would install grub-efi-ia32"
in_root apt install -y --no-upgrade -o Acquire::gpgv::Options::=--ignore-time-conflict grub-efi-amd64-signed 2>/dev/null | tail -n 1
in_root apt install -y --no-upgrade -o Acquire::gpgv::Options::=--ignore-time-conflict shim-signed 2>/dev/null | tail -n 1
in_root rm /tmp/calamares-cdrom-sources/cdrom.sources
in_root rmdir /tmp/calamares-cdrom-sources

# --- bootloader -------------------------------------------------------------------------
in_root grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=$EFI_ID --force
# set_grub_debconf_config: the first /dev/disk/by-id name of the ESP, in
# directory order (os.listdir), as grub-efi/install_devices.
esp_real=$(realpath "$ESP") esp_id=""
while read -r e; do
    [[ $(realpath "/dev/disk/by-id/$e") == "$esp_real" ]] && { esp_id=/dev/disk/by-id/$e; break; }
done < <(find /dev/disk/by-id -mindepth 1 -maxdepth 1 -printf '%f\n')
if [[ -n $esp_id ]]; then
    sel=$(mktemp "$T/tmp/tmpXXXXXXXX")
    printf 'grub-pc grub-efi/install_devices multiselect %s\n' "$esp_id" >"$sel"
    in_root /usr/bin/debconf-set-selections "/tmp/${sel##*/}"
    rm -f "$sel"
    echo "debconf: grub-efi/install_devices $esp_id"
fi
# installEFIFallback: EFI/ubuntu/grubx64.efi copied (shutil.copy2) to
# bootx64.efi in the ESP's EFI/boot directory, in whatever case it has.
efi=$T/boot/efi
cased() {
    local c
    for c in "$1"/*; do
        [[ -e $c && $(printf '%s' "${c##*/}" | tr 'A-Z' 'a-z') == "$2" ]] && { echo "$c"; return; }
    done
    echo "$1/$2"
}
efi_dir=$(cased "$efi" efi); mkdir -p "$efi_dir"
boot_dir=$(cased "$efi_dir" boot); mkdir -p "$boot_dir"
[[ -s $efi_dir/$EFI_ID/grubx64.efi ]] || die "grub-install put no EFI/$EFI_ID/grubx64.efi on the ESP"
cp --preserve=mode,timestamps "$efi_dir/$EFI_ID/grubx64.efi" "$boot_dir/bootx64.efi"
in_root grub-mkconfig -o /boot/grub/grub.cfg 2>/dev/null
grep -q '^[[:space:]]*linux[[:space:]]' "$T/boot/grub/grub.cfg" || die "/boot/grub/grub.cfg boots no kernel"
! grep -q '^[[:space:]]*menuentry .*(on /dev/' "$T/boot/grub/grub.cfg" ||
    die "/boot/grub/grub.cfg lists another disk's system (os-prober ran)"
[[ -s $efi_dir/$EFI_ID/shimx64.efi ]] || die "grub-install put no EFI/$EFI_ID/shimx64.efi on the ESP"
partuuid=$(blkid -s PARTUUID -o value "$ESP")
in_root efibootmgr -v | grep -iF "\\EFI\\$EFI_ID\\shimx64.efi" | grep -qi "$partuuid" ||
    die "grub-install made no NVRAM entry for EFI/$EFI_ID/shimx64.efi on $ESP ($partuuid)"

# --- add386arch, automirror, packages, pkgselect, rmcdrom, logs ----------------------------
step "add386arch, automirror, the packages module"
in_root /usr/bin/dpkg --add-architecture i386
# automirror's own template (its get_sources_template), read from the
# module in the target: Kubuntu, the image's codename, no country subdomain.
codename=$(. "$T/usr/lib/os-release" && echo "$VERSION_CODENAME")
in_root python3 - "$(date +%Y-%m-%d)" "$codename" >"$W/ubuntu.sources" <<'PY'
import ast, sys
tree = ast.parse(open("/usr/lib/calamares/modules/automirror/main.py").read())
fn = [n for n in tree.body if isinstance(n, ast.FunctionDef) and n.name == "get_sources_template"][0]
tmpl = fn.body[-1].value.value
sys.stdout.write(tmpl.format(date=sys.argv[1], distro="Kubuntu", url="http://archive.ubuntu.com/ubuntu", codename=sys.argv[2]))
PY
cat "$W/ubuntu.sources" >"$T/etc/apt/sources.list.d/ubuntu.sources"
rm "$T/etc/apt/sources.list"
in_root apt-get update >/dev/null || echo "apt-get update failed (ignore_update_db_error: the installer goes on)"
in_root apt-get --purge -q -y remove '^live-*' calamares-settings-kubuntu calamares-settings-ubuntu-common \
    calamares-settings-ubuntu-common-data calamares calamares-data libcalamaresui3.3 cifs-utils kubuntu-installer-prompt >/dev/null
in_root apt-get --purge -q -y autoremove >/dev/null
rm "$T/etc/apt/sources.list.d/cdrom.sources"
umount "$T/cdrom"
rmdir "$T/cdrom"
# calamares-logs-helper: the session's own logs (Calamares's session.log,
# casper.log, syslog) don't exist here; a note stands in for each.
inst=$T/var/log/installer
mkdir -p "$inst"
for f in debug casper.log syslog; do echo "kubuntu-bootstrap.sh (BackOtter) installed this system from the rescue stick" >"$inst/$f"; done
cp "$W/iso/.disk/info" "$inst/media-info"
live gzip --stdout "$TL/var/lib/dpkg/status" >"$inst/initial-status.gz"
chmod 600 "$inst"/*
chmod 644 "$inst/initial-status.gz" "$inst/media-info"

# --- BackShot1's SSH ---------------------------------------------------------------------
step "SSH for BackShot1: openssh-server, root by key only, the fixed host key"
extra=()
for p in openssh-server avahi-daemon; do
    [[ $(in_root dpkg-query -W -f '${db:Status-Status}' "$p" 2>/dev/null) == installed ]] || extra+=("$p")
done
if [[ ${#extra[@]} -gt 0 ]]; then
    echo "installing ${extra[*]}"
    in_root apt-get -y -q install "${extra[@]}" >/dev/null
fi
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -d -m 755 "$T/etc/ssh/sshd_config.d"
printf '# BackShot1: root by key only (kubuntu-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
    >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_root ssh-keygen -A >/dev/null
in_root systemctl enable ssh >/dev/null 2>&1 || true
in_root systemctl enable avahi-daemon >/dev/null 2>&1 || true

step "tidying the build's own files"
rm -f "$T/usr/sbin/policy-rc.d" "$no_prober"
rm -f "$T"/var/cache/apt/archives/*.deb
[[ -L $T/etc/resolv.conf && $(readlink "$T/etc/resolv.conf") == ../run/systemd/resolve/stub-resolv.conf ]] ||
    die "/etc/resolv.conf isn't the image's link to ../run/systemd/resolve/stub-resolv.conf"
cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" &&
    cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
[[ ! -e $T/crypto_keyfile.bin ]] || die "the system has /crypto_keyfile.bin"
# The passphrase in no file of the new system's /etc, /root or /boot (read
# by grep from the key file: never a command line).
leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" 2>/dev/null || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"
gone=$(in_root dpkg-query -W -f '${db:Status-Status} ${Package}\n' calamares calamares-settings-kubuntu kubuntu-installer-prompt 2>/dev/null | awk '$1 == "installed"' || true)
[[ -z $gone ]] || die "the installer's packages are still installed: $gone"

step "facts"
lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL,PARTTYPE "$DISK"
live cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID):|^\s+(cipher|PBKDF|Hash|Key):' | sort -u
live btrfs subvolume list "$TL"
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS -R "$T" | grep -vE " (proc|sysfs|tmpfs|efivarfs|devtmpfs) " | sed "s|^$T|/|; s|^//|/|"
grep -E '^GRUB_(DISTRIBUTOR|CMDLINE_LINUX_DEFAULT|CMDLINE_LINUX)=' "$T/etc/default/grub"
grep -m 2 -E '^\s*(linux|initrd)\s' "$T/boot/grub/grub.cfg"
find "$T/boot/efi" -type f | sed "s|^$T||" | sort
cmp -s "$efi_dir/$EFI_ID/grubx64.efi" "$boot_dir/bootx64.efi" && echo "the fallback ${boot_dir#"$T"}/ holds GRUB (grubx64.efi)"
in_root efibootmgr -v | grep -Ev '^ +(dp|data):' || true
echo "default target: $(in_root systemctl get-default 2>&1 || true)"
for u in ssh avahi-daemon NetworkManager sddm; do echo "$u: $(in_root systemctl is-enabled "$u" 2>&1 || true)"; done
in_root id "$USERNAME"
ls -l "$T/swap/swapfile" "$T/root/tester-password"
ssh-keygen -lf "$T/etc/ssh/ssh_host_ed25519_key.pub" 2>/dev/null || cat "$T/etc/ssh/ssh_host_ed25519_key.pub"
df -h "$T" "$T/boot" "$T/boot/efi"

step "unmounting"
sync
trap - EXIT
teardown
cryptsetup close "$MAP"
MAP=""
rmdir "$W"
sync
echo BKO-KUBUNTU-INSTALL-OK
