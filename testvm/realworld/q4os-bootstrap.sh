#!/bin/bash
# Install Q4OS 6.11 "Andromeda" x64 Plasma (Debian trixie 13.8) on a real
# machine from another running Linux (the BackOtter rescue stick), the way
# Q4OS's own installer, Calamares 3.3.14 with calamares-settings-debian
# 13.0.13-deb13.1.7 (Q4OS's), does "Erase disk" with "Encrypt system" ticked
# and the swap choice left at its default ("Swap (with Hibernate)"), for
# BackShot1 (docs/design/q4os.md).  The installer's exec sequence
# (settings.conf) is replayed step by step: its Python and C++ modules as
# read from the ISO, and its process jobs (Debian's and Q4OS's shell hooks:
# calamares-dpkg-unsafe-io, calamares-sources-media,
# calamares-bootloader-config, debian_adjust2.sh, debian_adjust3.sh,
# debian_adjust5.sh) run unchanged, as the installer runs them, on the live
# system: the ISO's live/filesystem.squashfs under a tmpfs overlay, chrooted
# into, the ISO itself at its /run/live/medium.  As root, on the rescue:
#
#   q4os-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       q4os-6.11-x64.r1.iso (MD5 checked against q4os.org's on the
#             build hosts; Q4OS publishes no signature); its sha256 is
#             checked here
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the volumes' passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at the
#             installer's "Encrypt system" and at GRUB's prompt on each boot)
#
# The disk, as Calamares 3.3.14's doAutopartition and kpmcore 24.12 make it
# (UEFI, GPT; partition.conf: luksGeneration luks1, initialSwapChoice
# suspend, ext4, efi.label EFI; no partitionLayout):
#   p1  at 2 MiB, 300 MiB (efi.recommendedSize), GPT name EFI, FAT32
#       (mkfs.fat -F32 -I), no label, /boot/efi
#   p2  the rest but the swap: LUKS1 (kpmcore's luks1 luksFormat: -s 512
#       --batch-mode --force-password --type luks1, cryptsetup's other
#       defaults), opened as luks-<LUKS UUID>, holding ext4 (mkfs.ext4 -qF),
#       no label, /, /boot inside it
#   p3  the swap, LUKS1 the same way, holding swap (mkswap, then swaplabel
#       --label swap): Calamares's "suspend" size, from this machine's RAM
#       (swap_bytes), ending GPT_TAIL sectors before the disk's end
# Mount options: "defaults" everywhere (mount.conf has no mountOptions; the
# fstab module reads only those); /tmp a tmpfs when the root's disk is an
# SSD (the fstab module's rule).  The mount module swaps on the swap volume.
# luksbootkeyfile: /crypto_keyfile.bin (2048 random bytes, mode 600) added
# to both volumes (cryptsetup luksAddKey, the passphrase on its stdin).
# crypttab: both volumes, key /crypto_keyfile.bin, options
# luks,discard,keyscript=/bin/cat (fstab.conf's crypttabOptions: / is
# encrypted and /boot isn't apart).  initramfscfg: encrypt_hook (keyed),
# which puts the key file and crypttab in the initramfs; cryptsetup-initramfs
# opens root and swap (resume) from it, no prompt.  grubcfg (overwrite false,
# the image's /etc/default/grub edited in place): GRUB_CMDLINE_LINUX_DEFAULT
# 'quiet cryptdevice=UUID=<R>:luks-<R> root=/dev/mapper/luks-<R>
# resume=/dev/mapper/luks-<S>' and the image's own words,
# GRUB_DISTRIBUTOR='Q4OS_Andromeda', GRUB_ENABLE_CRYPTODISK=y appended.
# The bootloader module: grub-install --target=x86_64-efi
# --efi-directory=/boot/efi --bootloader-id=Q4OS_Andromeda --force
# (Debian's grub-install with grub-efi-amd64-signed and shim-signed, which
# calamares-bootloader-config installs from the ISO's pool: shim, the signed
# GRUB, mm and a grub.cfg stub in EFI/Q4OS_Andromeda, the NVRAM entry
# Q4OS_Andromeda for shimx64.efi), installEFIFallback's copy of grubx64.efi
# to EFI/boot/bootx64.efi, grub-mkconfig; then Q4OS's hook 3
# (efi_fallback_boot.sh --installer) lays the fallback out with shim as
# BOOTX64.EFI.  Q4OS's hook 3 also records the software profile "Live" (no
# other software installed: the live image cloned, offline) and purges the
# installer and live-boot; the packages module's try_remove; initramfs:
# update-initramfs -k all -c -t; hook 5: update-grub.
#
# A stock installer-made system: GRUB asks for the passphrase at every boot
# (GRUB cryptodisk, /boot inside LUKS1), the initramfs opens both volumes
# from the key file, no second prompt.  No BackShot1 hook: bs1-adopt can
# only record it attended (family A, bs1-luks's lk_grub_luks), as
# Mocaccino's and Manjaro's GRUB cryptodisk installs.  The user "tester" in
# users.conf's defaultGroups (and Q4OS hook 2's: adm, systemd-journal,
# users), a random password in /root/tester-password (mode 600, printed
# nowhere), root's password the same (setRootPassword, doReusePassword); the
# locale en_US.UTF-8, the time zone Europe/Paris, the US keyboard.  Then,
# for BackShot1 only: openssh-server from Debian's archive (the image has
# avahi-daemon but no sshd), root by key only, the fixed host key, ssh and
# avahi enabled (HOSTNAME.local).  Needs the stick's wired network (the
# installer's own apt-get update at its end, openssh-server).  The
# passphrase is read only by cryptsetup, from KEYS_DIR on its stdin: never
# printed, logged, copied or put on a command line, and checked to be in no
# file of the new system.  Prints BKO-Q4OS-INSTALL-OK.
#
# Where this is not the installer: the live session's state is stood in for
# (no live user adminq, so hook 2 copies no DPI setting; the live session's
# resolv.conf is the stick's upstream one; no GeoIP: the time zone and
# formats are picked, as Kubuntu's run did); /usr/sbin/policy-rc.d keeps
# package scripts from starting services in the chroot (removed after);
# the random seeds machineid copies from the live system are fresh random
# bytes; the swap volume's swapon runs from the stick's root, not chrooted
# into the live root, so /proc/swaps names it /dev/dm-N as in the
# installer; the stick's own swaps (its zram) are off from that swapon to
# the end, so the swap volume is the only one (the live session has no
# other), and come back after, on an error too.

set -euo pipefail
USAGE="usage: q4os-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_SHA256=e29032193ac73f97184e520935ce6af24dbb2cd3bbf813fe25d4c33b89775463
ISO_NAME=q4os-6.11-x64.r1.iso
DISK_INFO="Q4OS 6 Andromeda based on Debian GNU/Linux trixie - Live"
Q4OS_VERSION=6.11-deb13u1
# The installer's layout: Calamares's 2 MiB gap before the ESP on UEFI,
# partition.conf's efi.recommendedSize and efi.label; doAutopartition's last
# sector on GPT (the disk's sectors less GPT_TAIL); welcome.conf's
# requiredStorage (GiB) and the 600 MiB doAutopartition adds before it
# makes a swap partition.
ESP_START_MIB=2
ESP_MIB=300
ESP_NAME=EFI
GPT_TAIL=67
REQUIRED_GIB=9
GUID_ESP=C12A7328-F81F-11D2-BA4B-00A0C93EC93B
GUID_LINUX=0FC63DAF-8483-4772-8E79-3D69D8477DE4
KEYFILE_BYTES=2048
# The branding's bootloaderEntryName (the EFI directory, GRUB_DISTRIBUTOR).
EFI_ID=Q4OS_Andromeda
EXEC_SEQUENCE="partition mount unpackfs luksbootkeyfile dpkg-unsafe-io sources-media machineid fstab locale keyboard localecfg users displaymanager networkcfg hwclock services-systemd q4oshook2 bootloader-config grubcfg bootloader q4oshook3 packages plymouthcfg initramfscfg initramfs q4oshook5 dpkg-unsafe-io-undo sources-media-unmount umount"
GROUPS_WANTED="cdrom floppy sudo audio dip video plugdev netdev lpadmin scanner bluetooth"
TRY_REMOVE="live-boot live-config live-config-systemd live-tools"
# What a person picks in the installer's pages: the software profile
# (packagechooser: "Live", the image as it is, no network install), the
# time zone, the locale, the user.
PROFILE=/usr/share/apps/q4os_system/q4os_swprofiler/q4os-live.qdprrc
TZONE=Europe/Paris
LOCALE=en_US.UTF-8
USERNAME=tester
W=/run/bko-q4os
umask 022    # the installer's: the files written below get its modes

die() { echo "q4os-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# --- The installer's rules, as functions (the unit tests run them) -----------------------

# check_passphrase FILE: its shape, never its bytes: 8 to 512 of them,
# printable ASCII (typed at GRUB's prompt), no newline.
check_passphrase() {
    local n
    n=$(wc -c <"$1" | tr -d ' ')
    (( n >= 8 && n <= 512 )) || die "$1 is $n bytes: 8 to 512, please"
    [[ $(tail -c 1 "$1" | od -An -tx1 | tr -d ' ') != 0a ]] || die "$1 ends with a newline: it must be printf '%s' PASSPHRASE"
    [[ $(tr -dc '\r\n' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a newline or CR in it"
    [[ $(LC_ALL=C tr -d ' -~' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a character that isn't printable ASCII: it must be typeable at the boot prompt"
}

# swap_bytes MEMTOTAL_KIB: the swap partition's size for initialSwapChoice
# suspend (swapSuggestion, FullSwap): the RAM sysinfo gives (MemTotal),
# doubled up to 4 GiB, 8 GiB up to 8 GiB, else itself; times
# getTotalMemoryB's overestimation factor 1.1, rounded (qRound64); no cap.
swap_bytes() {
    local r=$(( $1 * 1024 )) base
    if (( r <= 4294967296 )); then base=$(( r * 2 ))
    elif (( r <= 8589934592 )); then base=8589934592
    else base=$r
    fi
    echo $(( (base * 11 + 5) / 10 ))
}

# layout_sfdisk SECTOR_BYTES SECTORS SWAP_BYTES: the partition table, as
# sfdisk input: the ESP, the root up to the swap, the swap up to the last
# sector doAutopartition uses (SECTORS - GPT_TAIL), swap_bytes / sector size
# + 1 sectors of it.  Dies where doAutopartition would make no swap (the
# space after the ESP not more than requiredStorage + 600 MiB + the swap).
layout_sfdisk() {
    local lss=$1 n=$2 swap=$3 mib s1 n1 s2 last rend avail need
    mib=$((1048576 / lss))
    s1=$((ESP_START_MIB * mib)) n1=$((ESP_MIB * mib))
    s2=$((s1 + n1))
    last=$((n - GPT_TAIL))
    avail=$(( (n - s2) * lss ))
    need=$(( REQUIRED_GIB * 1073741824 + 600 * 1048576 + swap ))
    (( avail > need )) || die "the disk has $avail bytes after the ESP, not more than $need: the installer would make no swap partition, which this script doesn't replay"
    rend=$((last - swap / lss - 1))
    echo "label: gpt"
    echo "start=$s1, size=$n1, type=$GUID_ESP, name=\"$ESP_NAME\""
    echo "start=$s2, size=$((rend - s2 + 1)), type=$GUID_LINUX"
    echo "start=$((rend + 1)), size=$((last - rend)), type=$GUID_LINUX"
}

# fstab_module_disk PARTITION: the disk whose rotational flag the fstab
# module reads (it gets NVMe and MMC right).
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

# fstab_line DEVICE MOUNTPOINT FS OPTIONS CHECK, crypttab_line NAME DEVICE
# PASSWORD OPTIONS: the fstab module's print_fstab_line and
# print_crypttab_line (Python's "{:41} {:<14} {:<7} {:<10} 0 {}" and
# "{:21} {:<45} {} {}").
fstab_line() { printf '%-41s %-14s %-7s %-10s 0 %s\n' "$1" "$2" "$3" "$4" "$5"; }
crypttab_line() { printf '%-21s %-45s %s %s\n' "$1" "$2" "$3" "$4"; }

# fstab_text ESP_UUID ROOT_MAPPER SWAP_MAPPER ROOT_SSD: /etc/fstab: the
# partitions in disk order (the ESP, the root, the swap), every one
# "defaults", and /tmp on a tmpfs when the root's disk is an SSD.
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
    fstab_line "UUID=$1" /boot/efi vfat defaults 2
    fstab_line "/dev/mapper/$2" / ext4 defaults 1
    fstab_line "/dev/mapper/$3" swap swap defaults 0
    if [[ $4 == yes ]]; then fstab_line tmpfs /tmp tmpfs defaults,noatime,mode=1777 0; fi
}

# crypttab_text ROOT_MAPPER ROOT_UUID SWAP_MAPPER SWAP_UUID: /etc/crypttab,
# a line for each volume in disk order: /crypto_keyfile.bin (it exists when
# the fstab module runs) and crypttabOptions.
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
    crypttab_line "$1" "UUID=$2" /crypto_keyfile.bin luks,discard,keyscript=/bin/cat
    crypttab_line "$3" "UUID=$4" /crypto_keyfile.bin luks,discard,keyscript=/bin/cat
}

# grub_cmdline ROOT_UUID ROOT_MAPPER SWAP_UUID SWAP_MAPPER PLYMOUTH
# SYSTEMD_NAMING [EXISTING...]: the grubcfg module's kernel parameters:
# kernel_params (quiet), the root's LUKS parameters (systemd naming, with
# dracut or mkinitcpio's systemd hook: rd.luks.uuid; else cryptdevice= and
# root=), splash with Plymouth, the encrypted swap's (rd.luks.uuid= with
# systemd naming, then resume=/dev/mapper/SWAP_MAPPER), then each existing
# GRUB_CMDLINE_LINUX_DEFAULT parameter whose name isn't there yet, nor
# quiet, resume or splash.
grub_cmdline() {
    local ru=$1 rmap=$2 su=$3 smap=$4 ply=$5 sd=$6 p q n have out
    local params=(quiet)
    shift 6
    if [[ $sd == yes ]]; then
        params+=("rd.luks.uuid=$ru")
    else
        params+=("cryptdevice=UUID=$ru:$rmap" "root=/dev/mapper/$rmap")
    fi
    [[ $ply != yes ]] || params+=(splash)
    if [[ -n $smap ]]; then
        [[ $sd != yes ]] || params+=("rd.luks.uuid=$su")
        params+=("resume=/dev/mapper/$smap")
    fi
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

# grub_default_rewrite FILE CMDLINE DISTRIBUTOR CRYPTODISK: FILE as the
# grubcfg module's update_existing_config writes it: every line stripped;
# the first line whose key (leading #s dropped) is GRUB_CMDLINE_LINUX_DEFAULT,
# GRUB_DISTRIBUTOR or (CRYPTODISK yes: / encrypted, /boot not apart)
# GRUB_ENABLE_CRYPTODISK becomes KEY=VALUE (the first two quoted, y bare);
# keys no line had are appended in that order.  (GRUB_SAVEDEFAULT only for
# btrfs, f2fs or zfs: not here.)
grub_default_rewrite() {
    awk -v cmd="$2" -v dist="$3" -v cd="$4" '
        BEGIN {
            n = 0
            k[++n] = "GRUB_CMDLINE_LINUX_DEFAULT"; v["GRUB_CMDLINE_LINUX_DEFAULT"] = "\047" cmd "\047"
            k[++n] = "GRUB_DISTRIBUTOR"; v["GRUB_DISTRIBUTOR"] = "\047" dist "\047"
            if (cd == "yes") { k[++n] = "GRUB_ENABLE_CRYPTODISK"; v["GRUB_ENABLE_CRYPTODISK"] = "y" }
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

# vconsole_rewrite FILE KEYMAP: the keyboard module's writeVConsoleData:
# FILE's lines (none if it doesn't exist), each whose trimmed text starts
# KEYMAP= replaced by KEYMAP=KEYMAP, or that line appended.
vconsole_rewrite() {
    { [[ ! -f $1 ]] || cat "$1"; } | awk -v km="$2" '
        { t = $0; sub(/^[ \t\r\f\v]+/, "", t) }
        t ~ /^KEYMAP=/ { print "KEYMAP=" km; f = 1; next }
        { print }
        END { if (!f) print "KEYMAP=" km }'
}

# x11_keyboard_text LAYOUT: the keyboard module's writeX11Data for LAYOUT,
# no variant, no options (3.3.14 writes no XkbModel line).
x11_keyboard_text() {
    printf '%s\n' "# Read and parsed by systemd-localed. It's probably wise not to edit this file" \
        "# manually too freely." 'Section "InputClass"' '        Identifier "system-keyboard"' \
        '        MatchIsKeyboard "on"' "        Option \"XkbLayout\" \"$1\"" 'EndSection'
}

# default_keyboard_text MODEL LAYOUT: the keyboard module's
# writeDefaultKeyboardData for MODEL and LAYOUT, no variant, no options.
default_keyboard_text() {
    printf '# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\n'
    printf 'XKBMODEL="%s"\nXKBLAYOUT="%s"\nXKBVARIANT=""\nXKBOPTIONS=""\n\nBACKSPACE="guess"\n' "$1" "$2"
}

# hosts_text HOSTNAME: the users module's /etc/hosts.
hosts_text() {
    printf '# Standard host addresses\n127.0.0.1  localhost\n::1        localhost ip6-localhost ip6-loopback\nff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n'
    printf '# This host address\n127.0.1.1  %s\n' "$1"
}

# exec_sequence FILE: settings.conf's "- exec:" module names, in order, on
# one line.
exec_sequence() {
    awk '/^- exec:/ { on = 1; next } /^- / { on = 0 } on && /^ *- / { sub(/^ *- */, ""); sub(/[ \t\r]+$/, ""); printf "%s%s", sep, $0; sep = " " }
         END { print "" }' "$1"
}

# --- Arguments --------------------------------------------------------------------------
[[ $# -eq 4 ]] || die "$USAGE"
SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
[[ $EUID -eq 0 ]] || die "run it as root"
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
[[ $(cat /sys/firmware/efi/fw_platform_size 2>/dev/null || echo 64) == 64 ]] || die "the firmware isn't 64-bit: the installer would install GRUB for ia32"
[[ -s $ISO ]] || die "no $ISO"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
KEY=$KEYS/disk-passphrase
check_passphrase "$KEY"
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot losetup cryptsetup find realpath cmp od tac stat swapon swapoff; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true

step "checking $(basename "$ISO")"
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256 ($ISO_NAME)"

# The disk, by serial and nothing else: not USB, nor the one holding the ISO
# or the keys (the backup drive), nor the stick's.  Each check fails closed.
# on_disk SOURCE WHAT: dies if findmnt's SOURCE (a btrfs "[/subvol]" cut
# off) is on $DISK.  A source that is no block device (tmpfs, a network
# file system) is on no disk; a block device is on the disks under it
# (all of them: an md array or an LV may sit on several), a loop device on
# the one holding its backing file.
on_disk() {
    local s=${1%%\[*} d t l bf
    [[ -n $s ]] || die "can't tell what $2 is mounted from"
    [[ -b $s ]] || return 0
    d=$(lsblk -snlpo NAME,TYPE "$s" | awk '$2 == "disk" || $2 == "loop" { print $2, $1 }') ||
        die "lsblk can't tell which disk holds $2 ($s)"
    [[ -n $d ]] || die "can't tell which disk holds $2 ($s)"
    while read -r t l; do
        if [[ $t == disk ]]; then [[ $l != "$DISK" ]] || die "$2 is on $DISK"; continue; fi
        bf=$(losetup -nO BACK-FILE "$l" | sed 's/[[:space:]]*$//') && [[ $bf == /* ]] ||
            die "can't tell what file backs $l ($2)"
        bf=$(findmnt -nro SOURCE --target "$bf") || die "findmnt can't tell what holds $l's backing file ($2)"
        on_disk "$bf" "$2"
    done <<<"$d"
}
disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$SERIAL" '$2 == "disk" && $3 == s { print $1 }')
[[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] || die "not exactly one disk has serial $SERIAL (found: $(paste -sd ' ' - <<<"${disks:-none}"))"
DISK=$disks
[[ $(lsblk -dno TRAN "$DISK" | tr -d ' ') != usb ]] || die "$DISK (serial $SERIAL) is a USB disk"
for p in "$ISO" "$KEYS"; do
    src=$(findmnt -nro SOURCE --target "$p") || die "findmnt can't tell what holds $p"
    on_disk "$src" "$p"
done
if src=$(findmnt -nro SOURCE /cdrom 2>/dev/null) && [[ -n $src ]]; then on_disk "$src" "the stick"; fi
mps=$(lsblk -nro MOUNTPOINTS "$DISK") || die "lsblk can't list what is mounted from $DISK"
if grep -q . <<<"$mps"; then die "something on $DISK is mounted"; fi
part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }
ESP=$(part 1) ROOTP=$(part 2) SWAPP=$(part 3)
# The swap's size, from this machine's RAM (the installer's sysinfo).
memkb=$(awk '$1 == "MemTotal:" { print $2 }' /proc/meminfo)
[[ $memkb =~ ^[0-9]+$ ]] || die "can't read MemTotal from /proc/meminfo"
SWAP_B=$(swap_bytes "$memkb")

# --- The live system: the ISO's squashfs under a tmpfs, chrooted into -----------------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.  The target is mounted inside the live root, at the
# installer's /tmp/calamares-root-*, so the live tools see it, and the
# ISO's shell hooks find it as they do (mount | grep proc | grep calamares).
MAP="" SMAP="" SWAPON="" HOST_SWAPS=() PROC_SWAPS=/proc/swaps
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
# swap_unit DEV: the active systemd swap unit that has DEV on (the stick's
# zram0 is systemd-zram-generator's dev-zram0.swap), or nothing.
swap_unit() {
    local u
    command -v systemctl >/dev/null && command -v systemd-escape >/dev/null || return 1
    u=$(systemd-escape -p --suffix=swap "$1" 2>/dev/null) || return 1
    [[ $(systemctl show --property=ActiveState --value "$u" 2>/dev/null) == active ]] || return 1
    printf '%s\n' "$u"
}
# same_dev A B: A and B are one device: the same path, or block devices with
# the same major:minor (/proc/swaps names a swap by its path from the root
# of whoever swapped it on: a swapon chrooted into the live root shows
# /run/bko-q4os/live/dev/dm-N for /dev/mapper/luks-<S>).
same_dev() {
    local a b
    [[ -n $1 && -n $2 ]] || return 1
    [[ $1 == "$2" ]] && return 0
    a=$(stat -Lc '%F %t:%T' "$1" 2>/dev/null) || return 1
    b=$(stat -Lc '%F %t:%T' "$2" 2>/dev/null) || return 1
    [[ $a == "block special file "* && $a == "$b" ]]
}
# host_swaps_off SWAPS KEEP: every swap in SWAPS (/proc/swaps) but KEEP (the
# swap volume, by same_dev) off until the end, each recorded in HOST_SWAPS as
# "DEV PRIORITY UNIT" (UNIT - for none).  A swap a systemd unit holds goes
# off through systemctl (linuxlite-bootstrap.sh's way): zram-generator's
# systemd-zram-setup@zram0.service is BindsTo= dev-zram0.swap, so a bare
# swapoff makes systemd stop it, and its ExecStop resets the device.  What
# a swap holds comes back into RAM (or out to KEEP, on already); a swapoff
# that fails (no room for it) stops the run, and the cleanup brings back
# the ones already off.
host_swaps_off() {
    local s used prio u
    while read -r s _ _ used prio; do
        [[ $s == /* ]] || continue
        if same_dev "$s" "$2"; then continue; fi
        if u=$(swap_unit "$s"); then
            systemctl stop "$u" || die "couldn't stop the stick's swap $s ($u, $used kB in use: no room in RAM or $2 for it?); the cleanup turns the others back on"
        else
            u=-
            swapoff "$s" || die "couldn't turn the stick's swap $s off ($used kB in use: no room in RAM or $2 for it?); the cleanup turns the others back on"
        fi
        HOST_SWAPS+=("$s $prio $u")
        echo "the stick's swap $s is off until the end (priority $prio, $used kB were in use$([[ $u == - ]] || echo ", $u"))"
    done < <(tail -n +2 "$1")
}
# host_swaps_back: the stick's own swaps on again: a unit's through
# systemctl start (zram-generator sets zram0 up anew, and the unit's
# Priority= applies), a bare one by swapon with the priority it had.  Only
# warns: the install itself is done.
host_swaps_back() {
    local r s prio u now
    for r in ${HOST_SWAPS[@]+"${HOST_SWAPS[@]}"}; do
        read -r s prio u <<<"$r"
        if [[ $u != - ]]; then systemctl start "$u" || echo "couldn't start $u ($s) again" >&2
        elif (( prio >= 0 )); then swapon -p "$prio" "$s" || echo "couldn't turn $s on again" >&2
        else swapon "$s" || echo "couldn't turn $s on again" >&2
        fi
        now=$(awk -v d="$s" '$1 == d { print $5 }' "$PROC_SWAPS")
        if [[ -z $now ]]; then echo "the stick's swap $s isn't on again" >&2
        elif (( prio >= 0 && now != prio )); then echo "the stick's swap $s is on again with priority $now, not $prio" >&2
        else echo "the stick's swap $s is on again"
        fi
    done
    HOST_SWAPS=()
}
cleanup() {
    set +e
    host_swaps_back
    if [[ -n $SWAPON ]]; then swapoff "$SWAPON"; fi
    teardown
    if [[ -n $SMAP && -e /dev/mapper/$SMAP ]]; then cryptsetup close "$SMAP"; fi
    if [[ -n $MAP && -e /dev/mapper/$MAP ]]; then cryptsetup close "$MAP"; fi
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "q4os-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-q4os "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
SQFS=$W/iso/live/filesystem.squashfs
[[ -f $SQFS && -f $W/iso/.disk/info ]] || die "$ISO has no live/filesystem.squashfs or .disk/info"
[[ $(cat "$W/iso/.disk/info") == "$DISK_INFO" ]] || die "$ISO's .disk/info isn't \"$DISK_INFO\""
mount -t squashfs -o loop,ro "$SQFS" "$W/lower"
SQ=$W/lower L=$W/live
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
[[ $(cat "$L/etc/q4os_version" 2>/dev/null) == "$Q4OS_VERSION" ]] || die "the ISO's live root isn't Q4OS $Q4OS_VERSION (/etc/q4os_version)"
grep -qx 'DEBIAN_VERSION_FULL=13.8' "$L/usr/lib/os-release" || die "the ISO's live root isn't Debian 13.8"
CAL=$L/etc/calamares
MODS=$CAL/modules
BRAND=$CAL/branding/debian/branding.desc
PYMODS=$SQ/usr/lib/x86_64-linux-gnu/calamares/modules
for f in "$CAL/settings.conf" "$BRAND" "$PYMODS/initramfscfg/encrypt_hook"; do [[ -f $f ]] || die "the live root has no ${f#"$W"/*/}"; done
echo "image: Q4OS $(cat "$L/etc/q4os_version"), $(. "$L/usr/lib/os-release" && echo "$PRETTY_NAME $DEBIAN_VERSION_FULL"), $(cat "$W/iso/.disk/info")"
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
# live-boot's mount of the boot medium, which unpackfs.conf, sources-media
# and hook 2 read.
mkdir -p "$L/run/live/medium"; mount --bind "$W/iso" "$L/run/live/medium"
# calamares-install-debian moves the live root's stale fstab aside.
mv "$L/etc/fstab" "$L/etc/fstab.orig.calamares"
live() { chroot "$L" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
for t in sfdisk mkfs.fat mkfs.ext4 cryptsetup rsync mkswap swaplabel swapon systemd-machine-id-setup unmkinitramfs \
    mktemp kwrtcfgpm q4hw-info dash; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done

# --- What only the ISO can tell: its installer's settings, as replayed below -----------
# Each one stops the run when the ISO differs from what docs/design/q4os.md
# was written from.
step "checking the installer's settings against what this script replays"
conf() { [[ -f $MODS/$1 ]] || die "the live root has no /etc/calamares/modules/$1"; grep -v '^[[:space:]]*#' "$MODS/$1"; }
has() { local c; c=$(conf "$1"); grep -qE "$2" <<<"$c" || die "/etc/calamares/modules/$1 has no line like /$2/: the installer isn't the one this script replays"; }
lacks() { local c; c=$(conf "$1"); ! grep -qE "$2" <<<"$c" || die "/etc/calamares/modules/$1 sets /$2/: the installer isn't the one this script replays"; }
seq_got=$(exec_sequence "$CAL/settings.conf")
[[ $seq_got == "$EXEC_SEQUENCE" ]] || die "settings.conf's exec sequence is \"$seq_got\", not \"$EXEC_SEQUENCE\""
grep -qE '^branding:[[:space:]]*debian[[:space:]]*$' "$CAL/settings.conf" || die "settings.conf's branding isn't debian"
grep -qE '^dont-chroot:[[:space:]]*false' "$CAL/settings.conf" || die "settings.conf's dont-chroot isn't false"
brand=$(sed -n 's/^[[:space:]]*bootloaderEntryName:[[:space:]]*//p' "$BRAND" | sed 's/[[:space:]]*$//; s/^"\(.*\)"$/\1/')
[[ $brand == "$EFI_ID" ]] || die "the branding's bootloaderEntryName is \"$brand\", not \"$EFI_ID\""
for m in keyboard.conf initramfs.conf initramfscfg.conf luksbootkeyfile.conf hwclock.conf services-systemd.conf \
    networkcfg.conf localecfg.conf plymouthcfg.conf umount.conf; do
    [[ ! -e $MODS/$m ]] || die "the live root has /etc/calamares/modules/$m: its settings aren't the defaults this script replays"
done
has partition.conf '^luksGeneration:[[:space:]]*luks1'
has partition.conf '^initialSwapChoice:[[:space:]]*suspend'
has partition.conf '^defaultFileSystemType:[[:space:]]*"ext4"'
has partition.conf '^[[:space:]]+recommendedSize:[[:space:]]*300MiB'
has partition.conf '^[[:space:]]+mountPoint:[[:space:]]*"/boot/efi"'
has partition.conf '^[[:space:]]+label:[[:space:]]*"EFI"'
lacks partition.conf '^(partitionLayout|swapPartitionName|enableLuksAutomatedPartitioning|defaultPartitionTableType|efiSystemPartition|efiSystemPartitionSize|efiSystemPartitionName):'
lacks mount.conf '^(mountOptions|btrfsSubvolumes):'
has fstab.conf '^crypttabOptions:[[:space:]]*luks,discard,keyscript=/bin/cat[[:space:]]*$'
lacks fstab.conf '^tmpOptions:'
has unpackfs.conf 'source:[[:space:]]*"/run/live/medium/live/filesystem.squashfs"'
lacks unpackfs.conf '(exclude|excludeFile):'
has bootloader.conf '^efiBootLoader:[[:space:]]*"grub"'
has bootloader.conf '^installEFIFallback:[[:space:]]*true'
has bootloader.conf '^grubInstall:[[:space:]]*"grub-install"'
lacks bootloader.conf '^(efiBootloaderId|installHybridGRUB|efiBootLoaderVar):'
has grubcfg.conf '^overwrite:[[:space:]]*false'
has grubcfg.conf '^keep_distributor:[[:space:]]*false'
has grubcfg.conf '^prefer_grub_d:[[:space:]]*false'
has grubcfg.conf '^always_use_defaults:[[:space:]]*false'
has grubcfg.conf '^kernel_params:[[:space:]]*\[[[:space:]]*"quiet"[[:space:]]*\]'
has users.conf '^setRootPassword:[[:space:]]*true'
has users.conf '^doReusePassword:[[:space:]]*true'
has users.conf '^sudoersGroup:[[:space:]]*sudo'
lacks users.conf '^(doAutologin|userShell|home_permissions|home_umask|sudoersConfigureWithGroup|hostname|setHostname):'
groups_got=$(conf users.conf | sed -n 's/^[[:space:]]*-[[:space:]]*name:[[:space:]]*//p' | paste -sd ' ' -)
[[ $groups_got == "$GROUPS_WANTED" ]] || die "users.conf's defaultGroups are \"$groups_got\", not \"$GROUPS_WANTED\""
has displaymanager.conf '^basicSetup:[[:space:]]*false'
lacks displaymanager.conf '^(defaultDesktopEnvironment|sysconfigSetup:[[:space:]]*true)'
for k in systemd dbus symlink entropy-copy; do has machineid.conf "^$k:[[:space:]]*true"; done
has packages.conf '^backend:[[:space:]]*apt'
has packages.conf '^update_db:[[:space:]]*false'
rm_got=$(conf packages.conf | sed -n "s/^[[:space:]]*-[[:space:]]*'\([^']*\)'.*/\1/p" | paste -sd ' ' -)
[[ $rm_got == "$TRY_REMOVE" ]] || die "packages.conf's try_remove is \"$rm_got\", not \"$TRY_REMOVE\""
# The process jobs, by their module.desc commands, and the hooks' way of
# finding the target.
for jc in "q4oshook2|/usr/sbin/debian_adjust2.sh" "q4oshook3|/usr/sbin/debian_adjust3.sh" "q4oshook5|/usr/sbin/debian_adjust5.sh" \
    "bootloader-config|/usr/share/calamares/helpers/calamares-bootloader-config" \
    "sources-media|/usr/share/calamares/helpers/calamares-sources-media" \
    "sources-media-unmount|/usr/share/calamares/helpers/calamares-sources-media -u" \
    "dpkg-unsafe-io|/usr/share/calamares/helpers/calamares-dpkg-unsafe-io" \
    "dpkg-unsafe-io-undo|/usr/share/calamares/helpers/calamares-dpkg-unsafe-io -u"; do
    d=$L/usr/lib/calamares/modules/${jc%%|*}/module.desc
    grep -qE '^interface:[[:space:]]*"process"' "$d" 2>/dev/null && grep -qxE "command:[[:space:]]*\"${jc#*|}\"" "$d" ||
        die "the live root's ${d#"$L"} isn't the process job \"${jc#*|}\""
    c=${jc#*|}; c=${c% -u}
    grep -qF 'CHROOT=' "$L$c" && grep -qF "grep proc | grep calamares" "$L$c" ||
        die "$c doesn't find the target as this script expects (mount | grep proc | grep calamares)"
done
grep -qF '"/tmp/.pckgchooser.tmp"' "$L/usr/sbin/debian_adjust3.sh" || die "hook 3 doesn't read /tmp/.pckgchooser.tmp"
[[ -f $L$PROFILE ]] || die "the live root has no $PROFILE"
# VirtualBox: hook 2a's and hook 3's branch (q4hw-info --vboxguest).
[[ $(systemd-detect-virt 2>/dev/null || true) != oracle ]] || die "this is VirtualBox: Q4OS's hooks would keep its guest additions"

# --- partition: erase, the table, LUKS1, the file systems ------------------------------
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
for n in $(lsblk -lnpo NAME "$DISK"); do swapoff "$n" 2>/dev/null || true; done
# What sits on $DISK's partitions, children first (each once).  Wiping one
# that also sits on another disk would write there too, so any such stops
# the run; the rest is taken down, and only then is anything wiped.
holders=$(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 != "disk" && $2 != "part" && !seen[$1]++' | tac) ||
    die "lsblk can't list what sits on $DISK"
while read -r n t; do
    [[ -n $n ]] || continue
    case $t in crypt|lvm|raid*) ;; *) die "$n on $DISK is a $t: this script takes down only crypt, lvm and raid holders" ;; esac
    others=$(lsblk -snlpo NAME,TYPE "$n" | awk -v d="$DISK" '$2 == "disk" && $1 != d { print $1 }' | sort -u | paste -sd ' ' -) ||
        die "lsblk can't tell which disks $n sits on"
    [[ -z $others ]] || die "$n ($t) on $DISK also sits on $others: take it down by hand first"
done <<<"$holders"
while read -r n t; do
    case $t in
    crypt) swapoff "$n" 2>/dev/null || true; cryptsetup close "$n" ;;
    lvm) command -v dmsetup >/dev/null || die "this system has no dmsetup for $n"; dmsetup remove "$n" ;;
    raid*) command -v mdadm >/dev/null || die "this system has no mdadm for $n"; mdadm --stop "$n" ;;
    esac
done <<<"$holders"
lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 != "disk" && $2 != "part" { f = 1 } END { exit f }' ||
    die "something still sits on $DISK's partitions"
lsblk -lnpo NAME "$DISK" | sort -r | xargs wipefs -aq
# Zero the first 4 MiB and the last 1 MiB (old GPT backup header, signatures).
sectors=$(blockdev --getsz "$DISK")
dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none
blockdev --rereadpt "$DISK" 2>/dev/null || true
udevadm settle

lss=$(blockdev --getss "$DISK")
total=$(( $(blockdev --getsize64 "$DISK") / lss ))
echo "swap: $SWAP_B bytes (MemTotal $memkb kB, initialSwapChoice suspend)"
step "partitioning: ESP ${ESP_MIB} MiB at ${ESP_START_MIB} MiB, the root, the swap ($total sectors of $lss bytes)"
layout_sfdisk "$lss" "$total" "$SWAP_B" >"$W/layout.sfdisk"
sed 's/^/    /' "$W/layout.sfdisk"
live sfdisk --quiet --wipe always "$DISK" <"$W/layout.sfdisk"
udevadm settle
for _ in $(seq 20); do [[ -b $ESP && -b $ROOTP && -b $SWAPP ]] && break; sleep 1; udevadm settle; done
[[ -b $ESP && -b $ROOTP && -b $SWAPP ]] || die "no $ESP, $ROOTP and $SWAPP after partitioning"
for p in "$ESP" "$ROOTP" "$SWAPP"; do dd if=/dev/zero of="$p" bs=1M count=4 conv=fsync status=none; done

step "file systems and LUKS1, with the live system's tools (kpmcore's commands)"
live mkfs.fat -F32 -I "$ESP" >/dev/null
# luks_volume PART: kpmcore's luks1 create (luksFormat, the passphrase on
# stdin) and open as luks-<LUKS UUID>; prints the UUID.
luks_volume() {
    local u
    live cryptsetup -s 512 --batch-mode --force-password --type luks1 luksFormat --key-file=- "$1" <"$KEY"
    u=$(live cryptsetup luksUUID "$1")
    [[ $u =~ ^[0-9a-f-]{36}$ ]] || die "$1's LUKS UUID is \"$u\""
    live cryptsetup open --key-file=- "$1" "luks-$u" <"$KEY"
    echo "$u"
}
LUKS_UUID=$(luks_volume "$ROOTP")
MAP=luks-$LUKS_UUID
SWAP_UUID=$(luks_volume "$SWAPP")
SMAP=luks-$SWAP_UUID
live cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID|Cipher name|Cipher mode|Hash spec|MK bits):' || true
udevadm settle
live mkfs.ext4 -qF "/dev/mapper/$MAP"
live mkswap "/dev/mapper/$SMAP" >/dev/null
live swaplabel --label swap "/dev/mapper/$SMAP"
udevadm settle
ESP_UUID=$(blkid -s UUID -o value "$ESP")
[[ -n $ESP_UUID ]] || die "no UUID for $ESP"

# --- mount ------------------------------------------------------------------------------
# The swap volume swapped on (the mount module's enable_swap_partition),
# the partitions and mount.conf's extraMounts, sorted by mount point; no
# mountOptions, so "defaults" for each.  The mount point is
# tempfile.mkdtemp's; one whose random part has "proc" in it would make the
# hooks' grep match a second line, so another is drawn.
# The swapon runs from the stick's own root, not chrooted into the live
# root (linuxlite-bootstrap.sh's way): /proc/swaps names a swap by its path
# from the root of the namespace, whoever reads it.  The installer's runs
# in the live session's root, so /proc/swaps shows /dev/dm-N, which the
# target's /dev bind resolves; one in $L would show $L/dev/dm-N, which
# cryptsetup-initramfs's get_resume_devno skips (it takes only ^/dev/
# lines), and the initramfs would lose the swap.  The swapon(2) is the same.
swapon "/dev/mapper/$SMAP"
SWAPON=/dev/mapper/$SMAP
# cryptsetup-initramfs takes the largest active /dev swap as the resume
# device (RESUME=auto): it must be this one, not the stick's zram.  The
# stick's own swaps go off until the end (after the swap volume is on, so
# what they hold has room there too), and the swap volume is checked to be
# the largest.
host_swaps_off "$PROC_SWAPS" "/dev/mapper/$SMAP"
big=$(grep '^/dev/' /proc/swaps | sort -rnk3 | head -n 1 | cut -d ' ' -f 1)
same_dev "$big" "/dev/mapper/$SMAP" ||
    die "the largest active /dev swap is ${big:-none}, not $SMAP: cryptsetup-initramfs would take it as the resume device"
for _ in 1 2 3 4 5; do
    TL=$(live mktemp -d /tmp/calamares-root-XXXXXXXX)
    [[ $TL != *proc* ]] && break
    rmdir "$L$TL"
done
[[ $TL != *proc* ]] || die "mktemp kept giving a name with proc in it"
T=$L$TL
step "mounting the target at $TL"
mount -t ext4 -o defaults "/dev/mapper/$MAP" "$T"
mkdir -p "$T/boot/efi"; mount -t vfat -o defaults "$ESP" "$T/boot/efi"
mkdir -p "$T/dev"; mount --bind /dev "$T/dev"
mkdir -p "$T/dev/pts"; mount --bind /dev/pts "$T/dev/pts"
mkdir -p "$T/proc"; mount -t proc -o defaults proc "$T/proc"
mkdir -p "$T/run"; mount -t tmpfs -o defaults tmpfs "$T/run"
if [[ -d /run/udev ]]; then mkdir -p "$T/run/udev"; mount --bind /run/udev "$T/run/udev"; fi
mkdir -p "$T/sys"; mount -t sysfs -o defaults sys "$T/sys"
mount -t efivarfs -o defaults efivarfs "$T/sys/firmware/efi/efivars"
# chroot_check: the target as the hooks will find it.
chroot_check() {
    local got
    # shellcheck disable=SC2016
    got=$(live sh -c 'mount | grep proc | grep calamares | awk '\''{print $3}'\'' | sed -e "s#/proc##g"')
    [[ $got == "$TL" ]] || die "the hooks' search for the target finds \"$got\", not $TL"
}
chroot_check

# --- unpackfs ---------------------------------------------------------------------------
step "unpackfs: rsync of live/filesystem.squashfs to /"
mkdir -p "$L/tmp/bko-squashfs"; mount --bind "$SQ" "$L/tmp/bko-squashfs"
t0=$(date +%s)
set +e
live rsync -aHAXSr '--filter=-x trusted.overlay.*' --exclude /proc/ --exclude /sys/ --exclude /dev/ \
    --exclude /run/ --exclude /run/udev/ --exclude /sys/firmware/efi/efivars/ --exclude /dev/pts/ \
    /tmp/bko-squashfs/ "$TL"
rc=$?
set -e
# 23: xattrs the ESP's FAT can't hold, which the installer lets pass.
[[ $rc -eq 0 || $rc -eq 23 ]] || die "rsync failed with $rc"
umount "$L/tmp/bko-squashfs"; rmdir "$L/tmp/bko-squashfs"
[[ $(stat -c %a "$T") != 777 ]] || chmod 755 "$T"
echo "copy took $(( $(date +%s) - t0 )) s (rsync $rc), $(du -sh -x "$T" | cut -f1) in /"
# Paths written below from outside the target (by this shell): each must
# resolve inside the target, its parent directories' links and its own
# followed as this shell would follow them.  Checked here and again after
# the ISO's hooks and packages have run.
TR=$(realpath "$T")
WRITE_FILES="etc/fstab etc/crypttab etc/locale.gen etc/locale.conf etc/default/locale etc/timezone etc/hostname etc/hosts
    etc/sddm.conf etc/vconsole.conf etc/X11/xorg.conf.d/00-keyboard.conf etc/default/grub etc/sudoers.d/10-installer
    etc/resolv.conf etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf usr/share/initramfs-tools/hooks/encrypt_hook
    root/tester-password crypto_keyfile.bin var/lib/systemd/random-seed var/lib/urandom/random-seed usr/sbin/policy-rc.d
    root/.ssh/authorized_keys etc/ssh/sshd_config.d/10-backshot1.conf etc/ssh/ssh_host_ed25519_key etc/ssh/ssh_host_ed25519_key.pub"
WRITE_DIRS="etc etc/default etc/ssh etc/ssh/sshd_config.d root/.ssh etc/NetworkManager/system-connections var/lib/dbus
    etc/X11/xorg.conf.d var/lib var/lib/urandom boot/efi"
check_writes() {
    local f r
    for f in $WRITE_FILES $WRITE_DIRS; do
        r=$(realpath -m -- "$T/$f") || die "the image's /$f doesn't resolve (a link loop?)"
        [[ $r == "$TR"/* ]] || die "the image's /$f resolves to $r, outside the target"
    done
}
check_writes
in_root() { chroot "$T" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root LANG=C.UTF-8 DEBIAN_FRONTEND=noninteractive "$@"; }
kvers=("$T"/usr/lib/modules/*/)
[[ ${#kvers[@]} -eq 1 && -d ${kvers[0]} ]] || die "the image has ${#kvers[@]} kernels in /usr/lib/modules; Q4OS's live image has one"
kver=$(basename "${kvers[0]}")
[[ -s $T/boot/vmlinuz-$kver ]] || die "the image's /boot has no vmlinuz-$kver"
[[ -f $T/etc/default/grub ]] || die "the image has no /etc/default/grub (grubcfg would write its own)"
grep -qx 'GRUB_DISABLE_OS_PROBER=true' "$T/etc/default/grub" || die "the image's /etc/default/grub doesn't turn os-prober off"
[[ ! -s $T/etc/sddm.conf ]] || die "the image's /etc/sddm.conf isn't empty: the displaymanager module would merge into it"
[[ ! -e $T/etc/resolv.conf && ! -L $T/etc/resolv.conf ]] || die "the image has an /etc/resolv.conf"
# Package scripts don't start services in the chroot (not the installer's;
# removed at the end).
printf '#!/bin/sh\nexit 101\n' >"$T/usr/sbin/policy-rc.d"
chmod 755 "$T/usr/sbin/policy-rc.d"

# run_job NAME COMMAND: a process job as Calamares runs it: on the live
# system, /bin/sh -c COMMAND in the module's directory, no terminal; its
# output in $W/NAME.out (its tail shown).  Dies if it fails.
run_job() {
    local rc
    chroot_check
    set +e
    chroot "$L" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin HOME=/root \
        USER=root LOGNAME=root LANG=C.UTF-8 /bin/sh -c "cd /usr/lib/calamares/modules/$1 && $2" </dev/null >"$W/$1.out" 2>&1
    rc=$?
    set -e
    tail -n 3 "$W/$1.out" | sed 's/^/    /'
    if [[ $rc -ne 0 ]]; then tail -n 40 "$W/$1.out" >&2; die "$1 ($2) failed with $rc"; fi
}
# The packagechooser page's choice, which hook 3 reads.
printf '; selected: %s\n' "$PROFILE" >"$L/tmp/.pckgchooser.tmp"

# --- luksbootkeyfile ----------------------------------------------------------------------
step "luksbootkeyfile: /crypto_keyfile.bin in a second key slot of both volumes"
(umask 077; head -c "$KEYFILE_BYTES" /dev/urandom >"$T/crypto_keyfile.bin")
chmod 600 "$T/crypto_keyfile.bin"
[[ $(stat -c %s "$T/crypto_keyfile.bin") -eq $KEYFILE_BYTES ]] || die "/crypto_keyfile.bin isn't $KEYFILE_BYTES bytes"
for p in "$ROOTP" "$SWAPP"; do
    in_root cryptsetup luksAddKey --key-file=- "$p" /crypto_keyfile.bin <"$KEY"
    in_root cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin "$p" || die "/crypto_keyfile.bin doesn't open $p"
done

# --- dpkg-unsafe-io, sources-media ----------------------------------------------------------
step "dpkg-unsafe-io, sources-media (the ISO's pool as an apt source)"
run_job dpkg-unsafe-io /usr/share/calamares/helpers/calamares-dpkg-unsafe-io
run_job sources-media /usr/share/calamares/helpers/calamares-sources-media

# --- machineid ----------------------------------------------------------------------------
step "machineid, fstab, crypttab"
rm -f "$T/etc/machine-id"
live systemd-machine-id-setup --root="$TL" >/dev/null
[[ -s $T/etc/machine-id ]] || die "systemd-machine-id-setup made no /etc/machine-id"
rm -f "$T/var/lib/dbus/machine-id"
mkdir -p "$T/var/lib/dbus"; ln -s /etc/machine-id "$T/var/lib/dbus/machine-id"
# entropy-copy: the live system's seeds, which stand in here as fresh ones.
for f in var/lib/urandom/random-seed var/lib/systemd/random-seed; do
    mkdir -p "$T/${f%/*}"
    (umask 077; head -c 512 /dev/urandom >"$T/$f")
done

# --- fstab ------------------------------------------------------------------------------
fstab_ssd=$(disk_ssd /sys/block "$(fstab_module_disk "$ROOTP")")
echo "fstab module: $(fstab_module_disk "$ROOTP") ssd=$fstab_ssd"
fstab_text "$ESP_UUID" "$MAP" "$SMAP" "$fstab_ssd" >"$T/etc/fstab"
crypttab_text "$MAP" "$LUKS_UUID" "$SMAP" "$SWAP_UUID" >"$T/etc/crypttab"
sed 's/^/    /' "$T/etc/fstab" | grep -v '^    #'
sed 's/^/    /' "$T/etc/crypttab" | grep -v '^    #'

# --- locale (the time zone), keyboard, localecfg -----------------------------------------------
step "time zone $TZONE, keyboard us, locale $LOCALE"
[[ -e $T/usr/share/zoneinfo/$TZONE ]] || die "the image has no zoneinfo for $TZONE"
rm -f "$T/etc/localtime"
in_root ln -s "/usr/share/zoneinfo/$TZONE" /etc/localtime
echo "$TZONE" >"$T/etc/timezone"
# keyboard: the module's three writes, in its order (no keyboard.conf, so
# writeEtcDefaultKeyboard is true). vconsole.conf is the image's link to
# default/keyboard: the vconsole write goes through it, appending
# KEYMAP=us to /etc/default/keyboard. The X.org file (which hook 2 renames
# .00-keyboard.conf.disabled). Last, /etc/default/keyboard rewritten from
# the module's template, which for us/pc105 is the image's own file byte
# for byte, so the KEYMAP line is gone again.
grep -qx 'XKBLAYOUT="us"' "$T/etc/default/keyboard" && grep -qx 'XKBMODEL="pc105"' "$T/etc/default/keyboard" ||
    die "the image's /etc/default/keyboard isn't the US layout on pc105"
default_keyboard_text pc105 us >"$W/default-keyboard"
cmp -s "$W/default-keyboard" "$T/etc/default/keyboard" ||
    echo "note: the keyboard module's /etc/default/keyboard differs from the image's"
vconsole_rewrite "$T/etc/vconsole.conf" us >"$W/vconsole.conf"
cat "$W/vconsole.conf" >"$T/etc/vconsole.conf"
mkdir -p "$T/etc/X11/xorg.conf.d"
x11_keyboard_text us >"$T/etc/X11/xorg.conf.d/00-keyboard.conf"
cat "$W/default-keyboard" >"$T/etc/default/keyboard"
locale_gen_rewrite "$T/etc/locale.gen" "$LOCALE" >"$W/locale.gen"
cat "$W/locale.gen" >"$T/etc/locale.gen"
in_root locale-gen >/dev/null
locale_conf_text "$LOCALE" >"$T/etc/locale.conf"
# /etc/default/locale is the image's link to ../locale.conf: written
# through, as the module's open() does.
locale_conf_text "$LOCALE" >"$T/etc/default/locale"

# --- users ------------------------------------------------------------------------------
step "users: $USERNAME (root the same password), host name $HOST"
for g in $GROUPS_WANTED; do in_root getent group "$g" >/dev/null || in_root groupadd --system "$g"; done
in_root useradd -m -U -s /bin/bash -c "$USERNAME" "$USERNAME"
in_root usermod -aG "$(tr ' ' ',' <<<"$GROUPS_WANTED")" "$USERNAME"
in_root chown -R "$USERNAME:$USERNAME" "/home/$USERNAME"
umask 077
pw=$(head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20)
printf '%s\n' "$pw" >"$T/root/tester-password"
umask 022
chmod 600 "$T/root/tester-password"
printf '%s:%s\nroot:%s\n' "$USERNAME" "$pw" "$pw" | in_root chpasswd -c SHA512
unset pw
printf '%%sudo ALL=(ALL) ALL\n' >"$T/etc/sudoers.d/10-installer"
chmod 440 "$T/etc/sudoers.d/10-installer"
echo "$HOST" >"$T/etc/hostname"
hosts_text "$HOST" >"$T/etc/hosts"

# --- displaymanager, networkcfg, hwclock, services-systemd ----------------------------------
# sddm, the only display manager in the image: the empty /etc/sddm.conf
# gets the session (startplasma-x11's plasma), no autologin.
[[ -x $T/usr/bin/startplasma-x11 ]] || die "the image has no startplasma-x11 (the displaymanager module's plasma session)"
printf '[Autologin]\nSession=plasma\n\n' >"$T/etc/sddm.conf"
# networkcfg: the live session's NetworkManager connections (none in the
# image) and its resolv.conf, a file: the stick's upstream one here.
mkdir -p "$T/etc/NetworkManager/system-connections"
for f in "$L"/etc/NetworkManager/system-connections/*; do if [[ -f $f ]]; then cp -p "$f" "$T/etc/NetworkManager/system-connections/"; fi; done
if [[ -s /run/systemd/resolve/resolv.conf ]]; then cp /run/systemd/resolve/resolv.conf "$T/etc/resolv.conf"
else cp -L /etc/resolv.conf "$T/etc/resolv.conf"
fi
chmod 644 "$T/etc/resolv.conf"
in_root hwclock --systohc --utc 2>/dev/null || in_root hwclock --systohc --utc --directisa 2>/dev/null ||
    echo "hwclock: neither the RTC nor the ISA method worked (the image has no hwclock; the installer goes on too)"

# --- q4oshook2, bootloader-config -------------------------------------------------------------
step "Q4OS's hook 2, bootloader-config (cryptsetup-initramfs, grub-efi from the ISO's pool)"
run_job q4oshook2 /usr/sbin/debian_adjust2.sh
[[ -e $L/var/lib/q4os/shim_signed_enable.stp ]] && echo "hook 2: shim-signed kept (shim_signed_enable.stp)" ||
    echo "hook 2: shim-signed to be removed (no shim_signed_enable.stp)"
run_job bootloader-config /usr/share/calamares/helpers/calamares-bootloader-config
in_root dpkg-query -W -f '    ${Package} ${Version} ${db:Status-Status}\n' cryptsetup-initramfs grub-efi-amd64 grub-efi-amd64-signed \
    shim-signed grub-pc 2>/dev/null || true

# --- grubcfg ----------------------------------------------------------------------------
step "grubcfg, the boot loader"
plymouth=no; in_root sh -c 'which plymouth' >/dev/null 2>&1 && plymouth=yes
sdnaming=no; in_root sh -c 'which dracut' >/dev/null 2>&1 && sdnaming=yes
if in_root sh -c 'grep -q "^HOOKS.*systemd" /etc/mkinitcpio.conf' 2>/dev/null; then sdnaming=yes; fi
# shellcheck disable=SC2046
cmdline=$(grub_cmdline "$LUKS_UUID" "$MAP" "$SWAP_UUID" "$SMAP" "$plymouth" "$sdnaming" $(grub_default_params "$T/etc/default/grub"))
grub_default_rewrite "$T/etc/default/grub" "$cmdline" "$EFI_ID" yes >"$W/grub.default"
rm "$T/etc/default/grub"
cat "$W/grub.default" >"$T/etc/default/grub"
grep -E '^GRUB_(CMDLINE_LINUX_DEFAULT|DISTRIBUTOR|ENABLE_CRYPTODISK|DISABLE_OS_PROBER)=' "$T/etc/default/grub" | sed 's/^/    /'

# --- bootloader -------------------------------------------------------------------------
in_root grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=$EFI_ID --force
# installEFIFallback: EFI/<id>/grubx64.efi copied (shutil.copy2) to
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
[[ -s $efi_dir/$EFI_ID/shimx64.efi ]] || die "grub-install put no EFI/$EFI_ID/shimx64.efi on the ESP (no shim-signed?)"
nodash=${LUKS_UUID//-/}
grep -qE "cryptomount -u ($nodash|$LUKS_UUID)" "$efi_dir/$EFI_ID/grub.cfg" ||
    die "EFI/$EFI_ID/grub.cfg (grub-install's stub) doesn't open the root's volume (cryptomount -u)"
partuuid=$(blkid -s PARTUUID -o value "$ESP")
in_root efibootmgr -v | grep -iF "\\EFI\\$EFI_ID\\shimx64.efi" | grep -qi "$partuuid" ||
    die "grub-install made no NVRAM entry for EFI/$EFI_ID/shimx64.efi on $ESP ($partuuid)"

# --- q4oshook3, packages, plymouthcfg --------------------------------------------------------
step "Q4OS's hook 3 (the EFI fallback, the profile, the installer purged), the packages module"
run_job q4oshook3 /usr/sbin/debian_adjust3.sh
for p in $TRY_REMOVE; do
    in_root apt-get --purge -q -y remove "$p" </dev/null >/dev/null 2>&1 || echo "try_remove $p failed (ignored, as the installer does)"
    in_root apt-get --purge -q -y autoremove </dev/null >/dev/null 2>&1 || echo "autoremove after $p failed (ignored)"
done
# plymouthcfg: nothing without Plymouth.
! in_root sh -c 'which plymouth' >/dev/null 2>&1 || die "the target has Plymouth: plymouthcfg would set its theme"
check_writes

# --- initramfscfg, initramfs ------------------------------------------------------------
step "initramfscfg (encrypt_hook), initramfs (update-initramfs -k all -c -t)"
cp --preserve=mode,timestamps "$PYMODS/initramfscfg/encrypt_hook" "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
chown 0:0 "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
chmod 755 "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
mkdir -p "$T/etc/initramfs-tools/conf.d"
printf 'UMASK=0077\n' >"$T/etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf"
# As the target's chroot (update-initramfs's) sees /proc/swaps; its /dev
# is the stick's.
big=$(in_root sh -c "grep '^/dev/' /proc/swaps | sort -rnk3 | head -n 1 | cut -d ' ' -f 1")
same_dev "$big" "/dev/mapper/$SMAP" ||
    die "the target sees ${big:-no /dev swap} as the largest active /dev swap, not $SMAP: the initramfs wouldn't open the swap for resume"
echo "resume device as cryptsetup-initramfs sees it: $big ($SMAP)"
in_root update-initramfs -k all -c -t
[[ -s $T/boot/initrd.img-$kver ]] || die "no /boot/initrd.img-$kver"
[[ $(stat -c %a "$T/boot/initrd.img-$kver") == 600 ]] || die "/boot/initrd.img-$kver isn't mode 600 (UMASK=0077)"
initrd_list=$(in_root lsinitramfs "/boot/initrd.img-$kver")
grep -qE '^(\./)?crypto_keyfile\.bin$' <<<"$initrd_list" || die "the initramfs has no crypto_keyfile.bin (encrypt_hook)"
grep -qE '^(\./)?etc/crypttab$' <<<"$initrd_list" || die "the initramfs has no etc/crypttab (encrypt_hook)"
live unmkinitramfs "$TL/boot/initrd.img-$kver" /tmp/bko-initrd
ict=$(find "$L/tmp/bko-initrd" -path '*/cryptroot/crypttab' -exec cat {} +)
rm -rf "$L/tmp/bko-initrd"
for m in "$MAP" "$SMAP"; do
    grep -qE "^$m UUID=[0-9a-f-]{36} /crypto_keyfile\.bin luks,discard,keyscript=/bin/cat$" <<<"$ict" ||
        die "the initramfs's cryptroot/crypttab has no line opening $m with the key file"
done
echo "initramfs: cryptroot opens $MAP and $SMAP with /crypto_keyfile.bin"

# --- q4oshook5, dpkg-unsafe-io-undo, sources-media-unmount --------------------------------------
step "Q4OS's hook 5 (update-grub), dpkg-unsafe-io-undo, sources-media-unmount (apt-get update)"
run_job q4oshook5 /usr/sbin/debian_adjust5.sh
run_job dpkg-unsafe-io-undo "/usr/share/calamares/helpers/calamares-dpkg-unsafe-io -u"
run_job sources-media-unmount "/usr/share/calamares/helpers/calamares-sources-media -u"
# Its "umount $CHROOT/" (the medium is mounted twice by then, so it misses
# the medium's path) fails, the target being busy: still mounted.
[[ $(findmnt -n -o SOURCE --mountpoint "$T") == "/dev/mapper/$MAP" ]] || die "the target isn't mounted at $TL any more"
grep -q '^[[:space:]]*linux[[:space:]]' "$T/boot/grub/grub.cfg" || die "/boot/grub/grub.cfg boots no kernel"
grep -qE "^[[:space:]]*cryptomount -u ($nodash|$LUKS_UUID)" "$T/boot/grub/grub.cfg" || die "/boot/grub/grub.cfg has no cryptomount for the root's volume"
! grep -q '^[[:space:]]*menuentry .*(on /dev/' "$T/boot/grub/grub.cfg" ||
    die "/boot/grub/grub.cfg lists another disk's system (os-prober ran)"
check_writes

# --- BackShot1's SSH ---------------------------------------------------------------------
step "SSH for BackShot1: openssh-server, root by key only, the fixed host key"
extra=()
for p in openssh-server avahi-daemon; do
    [[ $(in_root dpkg-query -W -f '${db:Status-Status}' "$p" 2>/dev/null) == installed ]] || extra+=("$p")
done
if [[ ${#extra[@]} -gt 0 ]]; then
    echo "installing ${extra[*]}"
    in_root apt-get -y -q install "${extra[@]}" </dev/null >/dev/null
fi
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -d -m 755 "$T/etc/ssh/sshd_config.d"
printf '# BackShot1: root by key only (q4os-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
    >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_root ssh-keygen -A >/dev/null
in_root systemctl enable ssh >/dev/null 2>&1 || true
in_root systemctl enable avahi-daemon >/dev/null 2>&1 || true

step "tidying the build's own files"
rm -f "$T/usr/sbin/policy-rc.d" "$L/tmp/.pckgchooser.tmp"
rm -f "$T"/var/cache/apt/archives/*.deb
cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" &&
    cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
[[ $(stat -c %a.%s "$T/crypto_keyfile.bin") == 600.$KEYFILE_BYTES ]] || die "/crypto_keyfile.bin isn't mode 600, $KEYFILE_BYTES bytes"
# The passphrase in no file of the new system's /etc, /root, /boot or
# /var/log (read by grep from the key file: never a command line).
leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" "$T/var/log" 2>/dev/null || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"
gone=$(in_root dpkg-query -W -f '${db:Status-Status} ${Package}\n' calamares calamares-settings-debian live-boot live-config 2>/dev/null | awk '$1 == "installed"' || true)
[[ -z $gone ]] || die "the installer's packages are still installed: $gone"
[[ ! -e $T/etc/q4oslivemedia ]] || die "/etc/q4oslivemedia is still there (hook 3 removes it)"
grep -qx 'install_type=live' "$T/etc/q4os/q4base.conf" && grep -qx 'appliedprofile=q4os-live' "$T/etc/q4os/q4base.conf" ||
    die "/etc/q4os/q4base.conf doesn't record the live install with the Live profile (hooks 2 and 3)"

step "facts"
lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL,PARTTYPE "$DISK"
for p in "$ROOTP" "$SWAPP"; do live cryptsetup luksDump "$p" | grep -E '^(Version|UUID|Hash spec|MK bits):|^Key Slot [0-7]: ENABLED' | sort -u; done
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS -R "$T" | grep -vE " (proc|sysfs|tmpfs|efivarfs|devtmpfs|devpts) " | sed "s|^$T|/|; s|^//|/|"
grep -E '^GRUB_(DISTRIBUTOR|CMDLINE_LINUX_DEFAULT|CMDLINE_LINUX|ENABLE_CRYPTODISK)=' "$T/etc/default/grub"
grep -m 3 -E '^\s*(cryptomount|linux|initrd)\s' "$T/boot/grub/grub.cfg"
find "$T/boot/efi" -type f | sed "s|^$T||" | sort
fb=$(cased "$boot_dir" bootx64.efi)
cmp -s "$efi_dir/$EFI_ID/shimx64.efi" "$fb" && echo "the fallback ${fb#"$T"} holds shim (efi_fallback_boot.sh)"
in_root efibootmgr -v | grep -Ev '^ +(dp|data):' || true
echo "default target: $(in_root systemctl get-default 2>&1 || true)"
for u in ssh avahi-daemon NetworkManager sddm q4os_first_boot; do echo "$u: $(in_root systemctl is-enabled "$u" 2>&1 || true)"; done
in_root id "$USERNAME"
ls -l "$T/crypto_keyfile.bin" "$T/root/tester-password" "$T/boot/initrd.img-$kver"
echo "live_inst: $(ls "$T/var/log/live_inst/" 2>/dev/null | paste -sd ' ' - || true)"
ssh-keygen -lf "$T/etc/ssh/ssh_host_ed25519_key.pub" 2>/dev/null || cat "$T/etc/ssh/ssh_host_ed25519_key.pub"
df -h "$T" "$T/boot/efi"

step "unmounting"
sync
trap - EXIT
host_swaps_back
swapoff "$SWAPON"
SWAPON=""
teardown
cryptsetup close "$SMAP"
cryptsetup close "$MAP"
MAP="" SMAP=""
rmdir "$W"
sync
echo BKO-Q4OS-INSTALL-OK
