#!/bin/bash
# Install Linux Lite 8.2 (Ubuntu 26.04.1 underneath) on a real machine from
# another running Linux (the BackOtter rescue stick), the way Linux Lite's
# own installer, Calamares 3.3.14 (Ubuntu package 4.3.14-0ubuntu25, kpmcore
# 25.12.3), does "Erase disk" with "Encrypt system" ticked and everything else
# left at its default, for BackShot1 (docs/design/linuxlite.md).  The
# installer's exec sequence is replayed step by step from its settings and
# module code (the ISO's /etc/calamares, calamares/modules/*, kpmcore and
# libcalamares, the shellprocess helpers in /usr/libexec/linuxlite), and the
# tools it runs on the live system (sfdisk, mkfs, cryptsetup, mkswap,
# swaplabel, rsync, sed) are the live system's own: the ISO's squashfs under a
# tmpfs overlay, chrooted into, as the live session is.  As root, on the
# rescue:
#
#   linuxlite-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL;
#             the testbed conf's INTERNAL_SERIAL): not a USB disk, not the
#             one holding ISO or KEYS_DIR (the drive), not the stick's
#   ISO       linux-lite-8.2-64bit.iso; its sha256 is checked here (the
#             vendor publishes a sha256 sum and no signature)
#   KEYS_DIR  BackShot1's keys/ on the drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the volumes' passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at the
#             installer's "Encrypt system", at GRUB and in the initramfs)
#   HOSTNAME  the installed system's host name (the conf's SOURCE_HOST:
#             a100, x13 or g3)
#
# Nothing here is a testbed's: the drive (the stick's own ext4 partition 4,
# LABEL=bs1-<testbed>, on all three; mybig512's XFS on the A100 before) is
# only where ISO and KEYS_DIR are, which the caller names.  From the
# controller, `backshot1 --on TESTBED bootstrap` puts this script and the
# ISO on the drive and fills in all four (docs/design/linuxlite.md, "Real
# run").  It refuses a machine not booted by UEFI, or with Secure Boot on
# (the installed system boots from the ESP's fallback, a copy of Ubuntu's
# GRUB that the firmware's own keys don't sign, and Linux Lite's kernel is
# unsigned), before anything is erased.
#
# The disk, as Calamares 3.3.14's doAutopartition and kpmcore's sfdisk
# backend make it (UEFI, GPT; partition.conf: efiSystemPartitionSize 512M,
# one layout entry "rootfs" ext4 / 100%, initialSwapChoice small, no
# luksGeneration so LUKS1):
#   p1  at 2 MiB, 512 MiB, FAT32 (mkfs.fat -F32 -I), no name or label,
#       /boot/efi
#   p2  the rest but the swap, GPT name rootfs: LUKS1 (kpmcore's luksFormat:
#       -s 512 --type luks1, cryptsetup's other defaults), opened as
#       luks-<LUKS UUID>, ext4 (mkfs.ext4 -qF) labelled rootfs, /
#   p3  the swap, from the end of p2 to the disk's last sector less 67
#       (doAutopartition's GPT margin): LUKS1 as p2, no GPT name, mkswap,
#       labelled swap.  Its size is swapSuggestion's for "small": twice the
#       RAM up to 4 GiB, else 8 GiB, times 1.1 (getTotalMemoryB's
#       overestimation factor), at most a tenth of the free space; made only
#       if the free space is more than 12 GiB (requiredStorageGiB) + 600 MiB +
#       the swap.
# Both LUKS partitions keep kpmcore's GPT type, 0FC63DAF (its type map has
# no LUKS type).  /boot is inside the root's LUKS1 volume, so GRUB opens it
# (GRUB_ENABLE_CRYPTODISK=y, cryptomount in the ESP's grub.cfg) and asks for
# the passphrase before Linux; then initramfs-tools' cryptroot asks for it
# again, for the root and for the swap (both are in its crypttab: the swap as
# the resume device, from /proc/swaps, which the mount module's swapon fills).
# luksbootkeyfile adds /crypto_keyfile.bin (2048 random bytes, mode 600) to
# both volumes and initramfscfg's encrypt_hook copies it into the initramfs,
# but crypttab says none (the fstab module runs before the key file exists),
# so nothing uses it at boot.  An attended system: bs1-adopt records family A
# (bs1-luks's lk_grub_luks: GRUB asks before Linux).
#
# The other modules, in settings.conf's order: mount (every mount defaults:
# mount.conf has no mountOptions; the swap turned on first; extraMounts proc,
# sys, /dev, /run, /run/udev: no efivarfs, so grub-install makes no NVRAM
# entry), unpackfs, machineid (no config: nothing, the image's machine-id
# stays), fstab, locale (Europe/Paris), localecfg (LANG en_US.UTF-8, every
# LC_* fr_FR.UTF-8), keyboard (the US layout: vconsole.conf, which is the
# image's link to default/keyboard, xorg.conf.d/00-keyboard.conf,
# /etc/default/keyboard),
# luksbootkeyfile, luksopenswaphookcfg (/etc/openswap.conf), initramfscfg,
# initramfs (update-initramfs -k all -c -t under UMASK=0077), users (the user
# tester, yescrypt password, root locked), displaymanager (LightDM: xfce,
# autologin off), grubcfg (quiet, cryptdevice=, root=, splash, resume=;
# GRUB_DISTRIBUTOR 'Linux Lite'; GRUB_ENABLE_CRYPTODISK=y), bootloader
# (grub-install --bootloader-id=Linux_Lite, Ubuntu's shim and signed GRUB;
# installEFIFallback's copy of grubx64.efi as EFI/BOOT/BOOTX64.EFI;
# grub-mkconfig), shellprocess (Linux Lite's own list: the time zone note,
# the Broadcom blacklist, the LANGUAGE chain, lightdm/graphical/NetworkManager
# enabled, ubiquity purged, the autologin greeter's drop-in removed,
# EFI/Linux_Lite/grub.cfg copied to EFI/ubuntu/grub.cfg (the signed GRUB's
# prefix), the country mirror (chattr +i on ubuntu.sources), unused
# language packs and Calamares purged, the swap off), umount.  No network is
# needed: no step downloads anything.
#
# Then, for BackShot1 only: root by key only, the fixed host key (the image
# has openssh-server with ssh.socket enabled, but no host keys, and its
# sshd-keygen.service never runs: the image's /etc/machine-id makes no boot
# a first boot), ssh-keygen -A for the rest, avahi-daemon enabled
# (HOSTNAME.local).  The user tester's random password is in
# /root/tester-password (mode 600, printed nowhere).  The passphrase is read
# only by cryptsetup, from KEYS_DIR on its stdin: never printed, logged,
# copied or put on a command line, and checked to be in no file of the new
# system.  Prints BKO-LINUXLITE-INSTALL-OK.
#
# Where this is not the installer: grub-mkconfig runs with os-prober off (a
# build-time grub.d drop-in, removed after), so the stick and the backup
# drive aren't listed in the new grub.cfg; a policy-rc.d keeps maintainer
# scripts from starting services while it builds; apt runs with
# DEBIAN_FRONTEND=noninteractive; the rescue's own swap (zram0) is off while
# it installs, as the live session has none (its boot line masks
# swap.target), and comes back after (through systemctl, as zram-generator's
# unit holds it); the claimed swap's swapon runs from the rescue's root, not
# chrooted into the live root, so the target sees it in /proc/swaps as
# /dev/dm-N, as in the installer.

set -euo pipefail
USAGE="usage: linuxlite-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_SHA256=c0967038ec23522648285d306021829bf4602327a137ecb1bdc3d4be4026e9b0
# The installer's layout: doAutopartition's 2 MiB gap before the ESP on
# UEFI, partition.conf's efiSystemPartitionSize, the 67 sectors it leaves at
# a GPT disk's end, partition.conf's requiredStorageGiB, its layout's name.
ESP_START_MIB=2
ESP_MIB=512
GPT_TAIL=67
REQUIRED_GIB=12
ROOT_NAME=rootfs
SWAP_LABEL=swap
GUID_ESP=C12A7328-F81F-11D2-BA4B-00A0C93EC93B
GUID_LINUX=0FC63DAF-8483-4772-8E79-3D69D8477DE4
# bootloader: branding's bootloaderEntryName "Linux Lite", file_name_sanitizer'd.
EFI_ID=Linux_Lite
# What a person picks (or leaves) in the installer's pages.
TZONE=Europe/Paris
# The locale page's defaults, left as they are (Linux Lite ships no
# locale.conf, so the module's built-in behaviour): LANG from the English
# UI; every LC_* from LocaleConfiguration::fromLanguageAndLocation, which for
# country FR (no en_FR in SUPPORTED, several *_FR) takes its
# country-to-language table's fr, so fr_FR.UTF-8 (as lubuntu-bootstrap.sh).
LOCALE=en_US.UTF-8
LC_LOCALE=fr_FR.UTF-8
KB_MODEL=pc105
KB_LAYOUT=us
KB_VARIANT=
USERNAME=tester
# displaymanager.conf: defaultDesktopEnvironment's desktopFile; users.conf.
DE_SESSION=xfce
USER_GROUPS=sudo,adm,cdrom,dip,plugdev,lpadmin,sambashare,users,video
W=/run/bko-linuxlite
SB_VAR=/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c
umask 022    # the installer's: the files written below get its modes

die() { echo "linuxlite-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# --- The installer's rules, as functions (the unit tests run them) -----------------------

# check_passphrase FILE: its shape, never its bytes: 8 to 512 of them,
# printable ASCII (typed at GRUB and the boot prompt), no newline.
check_passphrase() {
    local n
    n=$(wc -c <"$1" | tr -d ' ')
    (( n >= 8 && n <= 512 )) || die "$1 is $n bytes: 8 to 512, please"
    [[ $(tail -c 1 "$1" | od -An -tx1 | tr -d ' ') != 0a ]] || die "$1 ends with a newline: it must be printf '%s' PASSPHRASE"
    [[ $(tr -dc '\r\n' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a newline or CR in it"
    [[ $(LC_ALL=C tr -d ' -~' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a character that isn't printable ASCII: it must be typeable at GRUB's prompt"
}

# secure_boot_on VAR: whether efivarfs's SecureBoot variable VAR (the EFI
# global variable GUID's) says on: its value, the byte after the four of
# attributes, is 1.  No variable: off; 0: off.  Fails closed: a variable
# that is there but can't be read, isn't four bytes of attributes and one
# of value, or holds anything else dies rather than passing for off.  od
# reads the whole variable, no -j or -N: the rescue's od (Ubuntu 26.10's
# uutils 0.12) fails "cannot skip past end of combined input" on an
# efivarfs file it is asked to skip in, where GNU od reads it.
secure_boot_on() {
    local out b=() x
    [[ -e $1 || -L $1 ]] || return 1
    out=$(od -An -t u1 -v "$1" 2>&1) || die "can't read $1 (${out//$'\n'/ }): whether Secure Boot is on can't be told"
    read -r -d '' -a b <<<"$out" || true
    for x in ${b[@]+"${b[@]}"}; do
        [[ $x =~ ^[0-9]+$ ]] || die "can't read $1 (od said: ${out//$'\n'/ }): whether Secure Boot is on can't be told"
    done
    (( ${#b[@]} == 5 )) || die "can't read $1: ${#b[@]} bytes, not four of attributes and one of value, so whether Secure Boot is on can't be told"
    case ${b[4]} in
        1) return 0 ;;
        0) return 1 ;;
        *) die "$1's value is ${b[4]}, not 0 or 1: whether Secure Boot is on can't be told" ;;
    esac
}

# swap_bytes RAM_BYTES AVAILABLE_BYTES: swapSuggestion for "small" swap: 2 x
# RAM up to 4 GiB, 8 GiB up to 8 GiB, else the RAM, at most 8 GiB; times
# 1.1 (getTotalMemoryB's factor, a double), qRound64'd; at most a tenth of
# the available space (integer division).
swap_bytes() {
    awk -v ram="$1" -v avail="$2" 'BEGIN {
        gib = 1073741824
        if (ram <= 4 * gib) s = ram * 2; else if (ram <= 8 * gib) s = 8 * gib; else s = ram
        if (s > 8 * gib) s = 8 * gib
        s = int(s * 1.1 + 0.5)
        cap = int(avail / 10)
        if (cap < s) s = cap
        printf "%.0f\n", s
    }'
}

# layout_sfdisk SECTOR_BYTES TOTAL_SECTORS RAM_BYTES: doAutopartition's
# table, as sfdisk input (kpmcore gives sfdisk start= and size= in sectors):
# the ESP, the root to lastSectorForRoot, and the swap after it to the last
# usable sector, if there's room for one.
layout_sfdisk() {
    local ss=$1 total=$2 ram=$3 first esp free last avail swap root_last
    first=$((ESP_START_MIB * 1048576 / ss))
    esp=$((ESP_MIB * 1048576 / ss))
    free=$((first + esp))
    last=$((total - GPT_TAIL))
    avail=$(( (last - free + 1) * ss ))
    swap=$(swap_bytes "$ram" "$avail")
    root_last=$last
    if (( avail > REQUIRED_GIB * 1073741824 + 600 * 1048576 + swap )); then
        root_last=$((last - (swap / ss + 1)))
    else
        swap=0
    fi
    echo "label: gpt"
    echo "start=$first, size=$esp, type=$GUID_ESP"
    echo "start=$free, size=$((root_last - free + 1)), type=$GUID_LINUX, name=\"$ROOT_NAME\""
    if (( swap > 0 )); then echo "start=$((root_last + 1)), size=$((last - root_last)), type=$GUID_LINUX"; fi
}

# fstab_module_disk PARTITION: the fstab module's disk name (NVMe and MMC
# right); disk_ssd SYS_BLOCK DISK: yes when its rotational flag says 0.
fstab_module_disk() {
    case ${1##*/} in
        nvme*|mmcblk*) printf '%s\n' "${1##*/}" | sed 's/p[0-9][0-9]*$//' ;;
        *) printf '%s\n' "${1##*/}" | sed 's/[0-9]*$//' ;;
    esac
}
disk_ssd() {
    if [[ -f $1/$2/queue/rotational && $(cat "$1/$2/queue/rotational") == 0 ]]; then echo yes; else echo no; fi
}

# fstab_line DEVICE MOUNTPOINT FS OPTIONS CHECK, crypttab_line NAME DEVICE
# PASSWORD OPTIONS: the fstab module's print_fstab_line and
# print_crypttab_line (Python's "{:41} {:<14} {:<7} {:<10} 0 {}" and
# "{:21} {:<45} {} {}").
fstab_line() { printf '%-41s %-14s %-7s %-10s 0 %s\n' "$1" "$2" "$3" "$4" "$5"; }
crypttab_line() { printf '%-21s %-45s %s %s\n' "$1" "$2" "$3" "$4"; }

# fstab_text ESP_UUID ROOT_MAP SWAP_MAP ROOT_SSD: /etc/fstab: the partitions
# in disk order, every mount's options "defaults" (the mount module's, with
# no mountOptions), the ESP's check 2 and the root's 1, the claimed swap
# (SWAP_MAP empty: none), and /tmp on a tmpfs when the root's disk is an
# SSD (no tmpOptions: the old rule).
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
    if [[ -n $3 ]]; then fstab_line "/dev/mapper/$3" swap swap defaults 0; fi
    if [[ $4 == yes ]]; then fstab_line tmpfs /tmp tmpfs defaults,noatime,mode=1777 0; fi
}

# crypttab_text ROOT_MAP ROOT_UUID [SWAP_MAP SWAP_UUID]: /etc/crypttab: each
# LUKS partition's line with password none (no /crypto_keyfile.bin yet: the
# fstab module runs before luksbootkeyfile) and crypttabOptions' default
# "luks" (/ is encrypted and there's no separate /boot).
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
    crypttab_line "$1" "UUID=$2" none luks
    if [[ $# -ge 4 ]]; then crypttab_line "$3" "UUID=$4" none luks; fi
}

# openswap_text SWAP_UUID SWAP_MAP ROOT_MAP: luksopenswaphookcfg's
# /etc/openswap.conf, from its default lines (the image has no such file),
# each key=value line rewritten (keyfile_device_mount_options has no "=" and
# stays as it is).
openswap_text() {
    printf 'swap_device=/dev/disk/by-uuid/%s\ncrypt_swap_name=%s\nkeyfile_device=/dev/mapper/%s\n' "$1" "$2" "$3"
    printf 'keyfile_filename=crypto_keyfile.bin\n# keyfile_device_mount_options\n'
}

# The keyboard module's three files (SetKeyboardLayoutJob: no additional
# layout, so no XkbOptions/XKBOPTIONS line).
xorg_keyboard_text() {
    printf '# Read and parsed by systemd-localed. It'"'"'s probably wise not to edit this file\n# manually too freely.\n'
    printf 'Section "InputClass"\n        Identifier "system-keyboard"\n        MatchIsKeyboard "on"\n'
    printf '        Option "XkbLayout" "%s"\n        Option "XkbVariant" "%s"\nEndSection\n' "$1" "$2"
}
default_keyboard_text() {
    printf '# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\n'
    printf 'XKBMODEL="%s"\nXKBLAYOUT="%s"\nXKBVARIANT="%s"\nBACKSPACE="guess"\n' "$1" "$2" "$3"
}
# vconsole_rewrite FILE KEYMAP: vconsole.conf with its KEYMAP= lines
# replaced, or one added (FILE missing: just that line).
vconsole_rewrite() {
    if [[ -e $1 ]]; then
        awk -v k="$2" '{ l = $0; sub(/^[ \t]+/, "", l) } l ~ /^KEYMAP=/ { print "KEYMAP=" k; f = 1; next } { print } END { if (!f) print "KEYMAP=" k }' "$1"
    else
        printf 'KEYMAP=%s\n' "$2"
    fi
}

# grub_cmdline LUKS_UUID MAP PLYMOUTH SWAP_MAP [EXISTING...]: the grubcfg
# module's kernel parameters without dracut or mkinitcpio's systemd hook:
# quiet, cryptdevice= and root= for the root's volume, splash with
# Plymouth, resume= for the encrypted swap's mapper, then each existing
# GRUB_CMDLINE_LINUX_DEFAULT parameter whose name isn't there yet, nor
# quiet, resume or splash.
grub_cmdline() {
    local uuid=$1 map=$2 ply=$3 swap=$4 p q n have out
    local params=(quiet "cryptdevice=UUID=$uuid:$map" "root=/dev/mapper/$map")
    shift 4
    [[ $ply != yes ]] || params+=(splash)
    [[ -z $swap ]] || params+=("resume=/dev/mapper/$swap")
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
# the first line whose key (leading #s dropped, up to the first =) is
# GRUB_CMDLINE_LINUX_DEFAULT, GRUB_DISTRIBUTOR or (CRYPTODISK yes: / is LUKS
# and there's no separate /boot) GRUB_ENABLE_CRYPTODISK becomes KEY=VALUE;
# keys no line had are appended, in that order.  (GRUB_SAVEDEFAULT: only
# for btrfs, f2fs or zfs.)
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

# locale_gen_rewrite FILE LOCALE...: FILE as the localecfg module's
# rewrite_locale_gen leaves it, every LOCALE (localeConf's values, and
# en_US.UTF-8, always) enabled: the file as it was, then a "Locales enabled
# by Calamares" block with the commented-out lines for them that no active
# line already gives, in the file's line order (the module's dict).
locale_gen_rewrite() {
    local f=$1; shift
    awk -v want="$*" '
        function trim(s) { sub(/^[ \t\r\n\f\v]+/, "", s); sub(/[ \t\r\n\f\v]+$/, "", s); return s }
        BEGIN {
            nv = 0; nw = split(want, ws, / +/); hasen = 0
            for (i = 1; i <= nw; i++) if (ws[i] != "" && !(ws[i] in got)) { got[ws[i]] = 1; vals[++nv] = ws[i]; if (ws[i] == "en_US.UTF-8") hasen = 1 }
            if (!hasen) vals[++nv] = "en_US.UTF-8"
            ne = 0
        }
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
        }' "$f"
}

# locale_conf_text LANG FORMATS: localecfg's /etc/locale.conf (and
# /etc/default/locale): the locale module's localeConf, a QVariantMap, so
# in key order: LANG, then every LC_* FORMATS.
locale_conf_text() {
    local k
    printf 'LANG=%s\n' "$1"
    for k in LC_ADDRESS LC_IDENTIFICATION LC_MEASUREMENT LC_MONETARY LC_NAME LC_NUMERIC LC_PAPER LC_TELEPHONE LC_TIME; do
        printf '%s=%s\n' "$k" "$2"
    done
}

# hosts_text HOSTNAME: the users module's /etc/hosts.
hosts_text() {
    printf '# Standard host addresses\n127.0.0.1  localhost\n::1        localhost ip6-localhost ip6-loopback\nff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n'
    printf '# This host address\n127.0.1.1  %s\n' "$1"
}

# lightdm_autologin_off FILE: the displaymanager module's DMlightdm
# set_autologin with autologin off: "[Seat:*]" put first unless some line
# (as readlines gives it, its newline kept) is "[Seat:*]" or
# "[SeatDefaults]", which only an unterminated last line can be; every line
# holding "autologin-user=" becomes "#autologin-user=".
lightdm_autologin_off() {
    local last
    last=$(tail -n 1 "$1")
    if [[ ! -s $1 || $(tail -c 1 "$1" | od -An -tx1 | tr -d ' ') == 0a || ($last != '[Seat:*]' && $last != '[SeatDefaults]') ]]; then
        printf '[Seat:*]\n'
    fi
    awk '{ if (index($0, "autologin-user=")) print "#autologin-user="; else print }' "$1"
}

# user_pw_field ROOT USER: USER's password field as ROOT's own files hold
# it, read directly (no NSS, nothing run in ROOT): /etc/passwd's, or
# /etc/shadow's line for USER when that is "x" and there is one.
user_pw_field() {
    local f s
    f=$(awk -F: -v u="$2" '$1 == u { print $2; exit }' "$1/etc/passwd")
    if [[ $f == x && -f $1/etc/shadow ]]; then
        s=$(awk -F: -v u="$2" '$1 == u { print "line:" $2; exit }' "$1/etc/shadow")
        [[ -z $s ]] || f=${s#line:}
    fi
    printf '%s\n' "$f"
}

# hash_kind FIELD: what a password field holds, for a message, never the
# hash itself: a lock's leading ! or *, then the hash's $id$ (yescrypt's
# with its parameters, $y$j9T$), or "x", or "empty".
hash_kind() {
    # shellcheck disable=SC2016  # the regexes' $ are literal
    local f=$1 lock="" y='^(\$y\$[^$]*\$)' id='^(\$[^$]*\$)'
    while [[ $f == [*!]* ]]; do lock=$lock${f:0:1}; f=${f:1}; done
    if [[ $f =~ $y || $f =~ $id ]]; then echo "$lock${BASH_REMATCH[1]}"
    elif [[ -z $f ]]; then echo "${lock:-empty}"
    elif [[ $f == x ]]; then echo "${lock}x"
    else echo "${lock}an unrecognised field"
    fi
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
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot losetup cryptsetup find realpath cmp od awk swapon swapoff; do
    command -v $t >/dev/null || die "this system has no $t"
done
# Secure Boot off, read from efivarfs: not mounted, it can't be told.
findmnt -rn -t efivarfs /sys/firmware/efi/efivars >/dev/null || die "efivarfs isn't mounted on /sys/firmware/efi/efivars: whether Secure Boot is on can't be told"
! secure_boot_on "$SB_VAR" || die "Secure Boot is on: the installed system's fallback GRUB and Linux Lite's kernel aren't signed for this firmware; turn it off in the firmware's setup first"
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true

step "checking $(basename "$ISO")"
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256 (linux-lite-8.2-64bit.iso)"

# The disk, by serial and nothing else: not USB, nor the one holding the ISO
# or the keys (the drive: on the testbeds a partition of the stick itself),
# nor the stick's.  Each check fails closed: a command that errors, or a
# block device whose disks can't be told, stops the run (sparky-bootstrap.sh's).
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
        # shellcheck disable=SC2015  # die exits: no fall-through
        bf=$(losetup -nO BACK-FILE "$l" | sed 's/[[:space:]]*$//') && [[ $bf == /* ]] ||
            die "can't tell what file backs $l ($2)"
        bf=$(findmnt -nro SOURCE --target "$bf") || die "findmnt can't tell what holds $l's backing file ($2)"
        on_disk "$bf" "$2"
    done <<<"$d"
}
disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$SERIAL" '$2 == "disk" && $3 == s { print $1 }')
[[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] || die "not exactly one disk has serial $SERIAL (found: $(paste -sd ' ' - <<<"${disks:-none}"))"
DISK=$disks
tran=$(lsblk -dno TRAN "$DISK") || die "lsblk can't tell how $DISK (serial $SERIAL) is attached"
[[ ${tran//[[:space:]]/} != usb ]] || die "$DISK (serial $SERIAL) is a USB disk"
for p in "$ISO" "$KEYS"; do
    src=$(findmnt -nro SOURCE --target "$p") || die "findmnt can't tell what holds $p"
    on_disk "$src" "$p"
done
if src=$(findmnt -nro SOURCE /cdrom 2>/dev/null) && [[ -n $src ]]; then on_disk "$src" "the stick"; fi
mps=$(lsblk -nro MOUNTPOINTS "$DISK") || die "lsblk can't list what is mounted from $DISK"
if grep -q . <<<"$mps"; then die "something on $DISK is mounted"; fi
part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }
ESP=$(part 1) ROOTP=$(part 2) SWAPP=$(part 3)

# --- The live system: the ISO's squashfs under a tmpfs, chrooted into -----------------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.  The target is mounted inside the live root, at the
# installer's /tmp/calamares-root-*, so the live tools see it.
ROOT_MAP="" SWAP_MAP="" HOST_SWAPS=() PROC_SWAPS=/proc/swaps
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
# swap_unit DEV: the active systemd swap unit that has DEV on (the rescue's
# zram0 is systemd-zram-generator's dev-zram0.swap), or nothing.
swap_unit() {
    local u
    command -v systemctl >/dev/null && command -v systemd-escape >/dev/null || return 1
    u=$(systemd-escape -p --suffix=swap "$1" 2>/dev/null) || return 1
    [[ $(systemctl show --property=ActiveState --value "$u" 2>/dev/null) == active ]] || return 1
    printf '%s\n' "$u"
}
# host_swaps_off SWAPS: every swap in SWAPS (/proc/swaps) off until the end,
# each recorded in HOST_SWAPS as "DEV PRIORITY UNIT" (UNIT - for none).  A
# swap a systemd unit holds goes off through systemctl: zram-generator's
# systemd-zram-setup@zram0.service is BindsTo= dev-zram0.swap, so a bare
# swapoff makes systemd stop it, and its ExecStop resets the device (a later
# bare swapon then finds no swap header).
host_swaps_off() {
    local s prio u
    while read -r s _ _ _ prio; do
        [[ $s == /* ]] || continue
        if u=$(swap_unit "$s"); then
            systemctl stop "$u" || die "couldn't stop the rescue's swap $s ($u)"
        else
            u=-
            swapoff "$s" || die "couldn't turn the rescue's swap $s off"
        fi
        HOST_SWAPS+=("$s $prio $u")
        echo "the rescue's swap $s is off until the end (priority $prio$([[ $u == - ]] || echo ", $u"))"
    done < <(tail -n +2 "$1")
}
# host_swaps_back: the rescue's own swaps on again: a unit's through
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
        if [[ -z $now ]]; then echo "the rescue's swap $s isn't on again" >&2
        elif (( prio >= 0 && now != prio )); then echo "the rescue's swap $s is on again with priority $now, not $prio" >&2
        fi
    done
    HOST_SWAPS=()
}
cleanup() {
    set +e
    teardown
    if [[ -n $SWAP_MAP && -e /dev/mapper/$SWAP_MAP ]]; then
        swapoff "/dev/mapper/$SWAP_MAP" 2>/dev/null
        cryptsetup close "$SWAP_MAP"
    fi
    if [[ -n $ROOT_MAP && -e /dev/mapper/$ROOT_MAP ]]; then cryptsetup close "$ROOT_MAP"; fi
    host_swaps_back
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "linuxlite-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-linuxlite "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
SQFS=$W/iso/casper/filesystem.squashfs
[[ -f $SQFS && -f $W/iso/casper/vmlinuz && -f $W/iso/.disk/info ]] || die "$ISO has no casper/filesystem.squashfs, casper/vmlinuz or .disk/info"
mount -t squashfs -o loop,ro "$SQFS" "$W/lower"
SQ=$W/lower L=$W/live
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
grep -qx 'PRETTY_NAME="Linux Lite 8.2"' "$L/usr/lib/os-release" || die "the ISO's live root isn't Linux Lite 8.2"
grep -qx 'VERSION="26.04.1 LTS (Resolute Raccoon)"' "$L/usr/lib/os-release" || die "the ISO's live root isn't Ubuntu 26.04.1 underneath"
BRANDING=$L/etc/calamares/branding/linuxlite/branding.desc
[[ -f $BRANDING ]] || die "the ISO's live root has no Linux Lite Calamares branding"
echo "image: $(. "$L/usr/lib/os-release" && echo "$PRETTY_NAME ($VERSION)"), $(cat "$W/iso/.disk/info")"
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
mkdir -p "$L/cdrom"; mount --bind "$W/iso" "$L/cdrom"
live() { chroot "$L" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
for t in sfdisk mkfs.fat mkfs.ext4 e2label cryptsetup mkswap swaplabel rsync sed; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done
DISTRIBUTOR=$(awk -F'"' '$1 ~ /^[ \t]*bootloaderEntryName:/ { print $2; exit }' "$BRANDING")
[[ $DISTRIBUTOR == "Linux Lite" ]] || die "the branding's bootloaderEntryName is \"$DISTRIBUTOR\", not Linux Lite"
[[ $(printf '%s' "$DISTRIBUTOR" | tr ' /()' '_-__') == "$EFI_ID" ]] || die "the boot loader id isn't $EFI_ID"
KEY_HOOK=$SQ/usr/lib/x86_64-linux-gnu/calamares/modules/initramfscfg/encrypt_hook
[[ -s $KEY_HOOK ]] || die "the image has no initramfscfg/encrypt_hook"

# --- partition: erase, the table, the file systems, LUKS1 -----------------------------
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
for m in $(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 == "crypt" { print $1 }'); do swapoff "$m" 2>/dev/null || true; cryptsetup close "$m"; done
for n in $(lsblk -lnpo NAME "$DISK"); do swapoff "$n" 2>/dev/null || true; done
lsblk -lnpo NAME "$DISK" | sort -r | xargs wipefs -aq
# Zero the first 4 MiB and the last 1 MiB (old GPT backup header, signatures).
sectors=$(blockdev --getsz "$DISK")
dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none
blockdev --rereadpt "$DISK" 2>/dev/null || true
udevadm settle

# The live session boots with swap.target masked, so the swap the mount
# module turns on is the only one: cryptsetup-initramfs's cryptroot hook
# takes the biggest /dev entry of /proc/swaps for the resume device it opens
# (its get_resume_devno, unlike initramfs-tools' resume hook, doesn't skip
# zram).  The rescue's own (zram0) goes off until the end.
host_swaps_off "$PROC_SWAPS"

lss=$(blockdev --getss "$DISK")
total=$(( $(blockdev --getsize64 "$DISK") / lss ))
ram=$(( $(awk '$1 == "MemTotal:" { print $2 }' /proc/meminfo) * 1024 ))
layout=$(layout_sfdisk "$lss" "$total" "$ram")
nparts=$(grep -c '^start=' <<<"$layout")
step "partitioning ($total sectors of $lss bytes, RAM $ram bytes): ESP ${ESP_MIB} MiB at ${ESP_START_MIB} MiB, $ROOT_NAME, $([[ $nparts -eq 3 ]] && echo "and the swap" || echo "no swap (no room)")"
sed 's/^/sfdisk: /' <<<"$layout"
live sfdisk --quiet --wipe always "$DISK" <<<"$layout"
udevadm settle
parts=("$ESP" "$ROOTP")
[[ $nparts -eq 2 ]] || parts+=("$SWAPP")
for _ in $(seq 20); do
    ok=yes; for p in "${parts[@]}"; do [[ -b $p ]] || ok=no; done
    [[ $ok == yes ]] && break; sleep 1; udevadm settle
done
for p in "${parts[@]}"; do
    [[ -b $p ]] || die "no $p after partitioning"
    dd if=/dev/zero of="$p" bs=1M count=4 conv=fsync status=none
done

# luks1_format PARTITION: kpmcore's LUKS1 luksFormat (the passphrase on
# stdin), then the volume's LUKS UUID on stdout; luks1_open PARTITION NAME.
luks1_format() {
    local uuid
    live cryptsetup -s 512 --batch-mode --force-password --type luks1 luksFormat --key-file=- "$1" <"$KEY"
    uuid=$(live cryptsetup luksUUID "$1")
    [[ $uuid =~ ^[0-9a-f-]{36}$ ]] || die "$1's LUKS UUID is \"$uuid\""
    echo "$uuid"
}
luks1_open() { live cryptsetup open --key-file=- "$1" "$2" <"$KEY"; }
step "file systems and LUKS1, with the live system's tools (kpmcore's commands)"
live mkfs.fat -F32 -I "$ESP" >/dev/null
ROOT_UUID=$(luks1_format "$ROOTP")
ROOT_MAP=luks-$ROOT_UUID
luks1_open "$ROOTP" "$ROOT_MAP"
udevadm settle
live mkfs.ext4 -qF "/dev/mapper/$ROOT_MAP"
live e2label "/dev/mapper/$ROOT_MAP" "$ROOT_NAME"
if [[ $nparts -eq 3 ]]; then
    SWAP_UUID=$(luks1_format "$SWAPP")
    SWAP_MAP=luks-$SWAP_UUID
    luks1_open "$SWAPP" "$SWAP_MAP"
    udevadm settle
    live mkswap "/dev/mapper/$SWAP_MAP" >/dev/null
    live swaplabel --label "$SWAP_LABEL" "/dev/mapper/$SWAP_MAP"
fi
for p in "${parts[@]:1}"; do
    live cryptsetup luksDump "$p" | grep -E '^(Version|UUID|Cipher name|Cipher mode|Hash spec|MK bits):' || true
done
udevadm settle
uuid() { blkid -s UUID -o value "$1"; }
ESP_UUID=$(uuid "$ESP")
[[ -n $ESP_UUID ]] || die "no UUID for $ESP"

# --- mount ------------------------------------------------------------------------------
# The claimed swap first (swapon on the live host), then the target at
# /tmp/calamares-root-*, then extraMounts, all by mount point; no
# mountOptions, so every mount is "defaults".
# The swapon runs from the rescue's own root, not chrooted into the live
# root: /proc/swaps names a swap by its path from the namespace's root,
# whoever reads it.  The installer's swapon runs in the live session's root
# namespace, so the target's chroot sees /dev/dm-N there, which its /dev bind
# resolves; one run in $L would show $L/dev/dm-N, which cryptroot's hook
# skips (it takes only ^/dev/ lines), and the initramfs would lose the
# swap's line.  The swapon(2) call is the same: no options, no priority.
if [[ -n $SWAP_MAP ]]; then swapon "/dev/mapper/$SWAP_MAP"; fi
fstab_ssd=$(disk_ssd /sys/block "$(fstab_module_disk "$ROOTP")")
echo "fstab module: $(fstab_module_disk "$ROOTP") ssd=$fstab_ssd"
TL=$(live mktemp -d /tmp/calamares-root-XXXXXXXX)
T=$L$TL
step "mounting the target at $TL"
mount -t ext4 -o defaults "/dev/mapper/$ROOT_MAP" "$T"
mkdir -p "$T/boot/efi"; mount -t vfat -o defaults "$ESP" "$T/boot/efi"
mkdir -p "$T/dev"; mount -o bind /dev "$T/dev"
mkdir -p "$T/proc"; mount -t proc proc "$T/proc"
mkdir -p "$T/run"; mount -t tmpfs tmpfs "$T/run"
if [[ -d /run/udev ]]; then mkdir -p "$T/run/udev"; mount -o bind /run/udev "$T/run/udev"; fi
mkdir -p "$T/sys"; mount -t sysfs sys "$T/sys"

# --- unpackfs ---------------------------------------------------------------------------
step "unpackfs: rsync of casper/filesystem.squashfs to /"
mkdir -p "$L/tmp/bko-squashfs"; mount --bind "$SQ" "$L/tmp/bko-squashfs"
t0=$(date +%s)
set +e
live rsync -aHAXSr '--filter=-x trusted.overlay.*' --exclude /proc/ --exclude /sys/ --exclude /dev/ \
    --exclude /run/ --exclude /run/udev/ /tmp/bko-squashfs/ "$TL"
rc=$?
set -e
# 23: xattrs the ESP's FAT can't hold, which the installer lets pass.
[[ $rc -eq 0 || $rc -eq 23 ]] || die "rsync failed with $rc"
umount "$L/tmp/bko-squashfs"; rmdir "$L/tmp/bko-squashfs"
[[ $(stat -c %a "$T") != 777 ]] || chmod 755 "$T"
echo "copy took $(( $(date +%s) - t0 )) s (rsync $rc), $(du -sh -x "$T" | cut -f1) in /"
# Files written or read below from outside the target: none may be a link
# out of it (an absolute link would land on the stick's own file).
for f in etc/fstab etc/crypttab etc/locale.gen etc/locale.conf etc/default/locale etc/timezone etc/hostname \
    etc/hosts etc/vconsole.conf etc/X11/xorg.conf.d/00-keyboard.conf etc/default/keyboard crypto_keyfile.bin \
    etc/openswap.conf usr/share/initramfs-tools/hooks/encrypt_hook etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf \
    etc/sudoers.d/10-installer root/tester-password etc/passwd etc/shadow etc/lightdm/lightdm.conf etc/default/grub \
    etc/default/grub.d/zz-bko-build-no-os-prober.cfg usr/sbin/policy-rc.d etc/ssh/sshd_config.d/10-backshot1.conf; do
    [[ ! -L $T/$f || $(readlink "$T/$f") != /* ]] || die "the image's /$f is a link to $(readlink "$T/$f")"
done
in_root() { chroot "$T" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root LANG=C.UTF-8 DEBIAN_FRONTEND=noninteractive "$@"; }
# The kernel: /boot's one vmlinuz-K (the image's /boot/vmlinuz and
# initrd.img links point at a kernel it doesn't have; /usr/lib/modules keeps
# old kernels' directories), with its modules.
kimgs=("$T"/boot/vmlinuz-*)
[[ ${#kimgs[@]} -eq 1 && -f ${kimgs[0]} && ! -L ${kimgs[0]} ]] || die "the image's /boot has ${#kimgs[@]} vmlinuz-*; Linux Lite 8.2's has one"
kver=${kimgs[0]##*/vmlinuz-}
[[ -d $T/usr/lib/modules/$kver && -s $T/boot/initrd.img-$kver ]] || die "the image has no /usr/lib/modules/$kver or /boot/initrd.img-$kver"
echo "kernel: $kver"
# No os-prober while building (grub-mkconfig would list the stick and the
# backup drive); a grub.d drop-in, gone again below.  No services started
# by maintainer scripts while building.
no_prober=$T/etc/default/grub.d/zz-bko-build-no-os-prober.cfg
[[ -d $T/etc/default/grub.d ]] || die "the image has no /etc/default/grub.d"
echo 'GRUB_DISABLE_OS_PROBER=true' >"$no_prober"
printf '#!/bin/sh\nexit 101\n' >"$T/usr/sbin/policy-rc.d"
chmod 755 "$T/usr/sbin/policy-rc.d"

# --- machineid --------------------------------------------------------------------------
# No machineid.conf: systemd, dbus and the entropy files all default to
# false, so nothing is done; the image's /etc/machine-id stays.
[[ -s $T/etc/machine-id ]] || die "the image has no /etc/machine-id (the machineid module would make none)"

# --- fstab ------------------------------------------------------------------------------
step "fstab, crypttab, the time zone, the locale, the keyboard"
fstab_text "$ESP_UUID" "$ROOT_MAP" "$SWAP_MAP" "$fstab_ssd" >"$T/etc/fstab"
if [[ -n $SWAP_MAP ]]; then crypttab_text "$ROOT_MAP" "$ROOT_UUID" "$SWAP_MAP" "$SWAP_UUID" >"$T/etc/crypttab"
else crypttab_text "$ROOT_MAP" "$ROOT_UUID" >"$T/etc/crypttab"
fi
sed 's/^/    /' "$T/etc/fstab" | grep -v '^    #'
sed 's/^/    /' "$T/etc/crypttab" | grep -v '^    #'

# --- locale (the time zone), localecfg, keyboard --------------------------------------
[[ -e $T/usr/share/zoneinfo/$TZONE ]] || die "the image has no zoneinfo for $TZONE"
rm -f "$T/etc/localtime"
in_root ln -s "/usr/share/zoneinfo/$TZONE" /etc/localtime
echo "$TZONE" >"$T/etc/timezone"
# The locale page's LC_* default (see LC_LOCALE) holds only while the
# image's SUPPORTED has fr_FR.UTF-8 and no en_FR.
if ! grep -qx 'fr_FR.UTF-8 UTF-8' "$L/usr/share/i18n/SUPPORTED" || grep -q '^en_FR' "$L/usr/share/i18n/SUPPORTED"; then
    die "the live root's /usr/share/i18n/SUPPORTED has no fr_FR.UTF-8, or has an en_FR: LC_LOCALE is no longer the installer's default"
fi
locale_gen_rewrite "$T/etc/locale.gen" "$LOCALE" "$LC_LOCALE" >"$W/locale.gen"
cat "$W/locale.gen" >"$T/etc/locale.gen"
in_root locale-gen >/dev/null
locale_conf_text "$LOCALE" "$LC_LOCALE" >"$T/etc/locale.conf"
# /etc/default/locale is the image's link to ../locale.conf: written
# through, as the module's open() does.
locale_conf_text "$LOCALE" "$LC_LOCALE" >"$T/etc/default/locale"
# keyboard: the X11 session makes useLocale1 false, so the module writes the
# files itself, in its order.  vconsole.conf first: the image's is a link to
# default/keyboard and the module's plain QFile write follows it, so its
# KEYMAP= line (findLegacyKeymap's "us" for us/pc105) lands in
# /etc/default/keyboard; then the X11 file; then /etc/default/keyboard
# written whole, which drops that KEYMAP line again.  The installed system
# keeps the link and has no KEYMAP= anywhere.
[[ $(readlink "$T/etc/vconsole.conf") == default/keyboard ]] || die "the image's /etc/vconsole.conf isn't its link to default/keyboard"
vconsole_rewrite "$T/etc/vconsole.conf" "$KB_LAYOUT" >"$W/vconsole.conf"
cat "$W/vconsole.conf" >"$T/etc/vconsole.conf"
mkdir -p "$T/etc/X11/xorg.conf.d"
xorg_keyboard_text "$KB_LAYOUT" "$KB_VARIANT" >"$T/etc/X11/xorg.conf.d/00-keyboard.conf"
default_keyboard_text "$KB_MODEL" "$KB_LAYOUT" "$KB_VARIANT" >"$T/etc/default/keyboard"
[[ $(readlink "$T/etc/vconsole.conf") == default/keyboard ]] && ! grep -q '^KEYMAP=' "$T/etc/vconsole.conf" ||
    die "/etc/vconsole.conf isn't the link to default/keyboard without a KEYMAP= line"

# --- luksbootkeyfile, luksopenswaphookcfg -----------------------------------------------
# / is LUKS and /boot isn't separate: /crypto_keyfile.bin, 2048 bytes from
# /dev/urandom under the safe umask, added to each LUKS device, the root
# first, in the target (cryptsetup luksAddKey DEV FILE, the passphrase on
# stdin; LUKS1: no --pbkdf, and a free slot first).
step "luksbootkeyfile: /crypto_keyfile.bin in ${parts[*]:1}"
(umask 077; head -c 2048 /dev/urandom >"$T/crypto_keyfile.bin")
for p in "${parts[@]:1}"; do
    dump=$(in_root cryptsetup luksDump "$p")
    grep -qE '^Version:[[:space:]]*1$' <<<"$dump" || die "$p isn't LUKS1"
    [[ $(grep -ciE '[0-9]+:[[:space:]]*enabled' <<<"$dump") -lt 8 ]] || die "$p has no key slot left"
    in_root cryptsetup luksAddKey "$p" /crypto_keyfile.bin <"$KEY"
done
if [[ -n $SWAP_MAP ]]; then openswap_text "$SWAP_UUID" "$SWAP_MAP" "$ROOT_MAP" >"$T/etc/openswap.conf"; fi

# --- initramfscfg, initramfs ------------------------------------------------------------
step "initramfscfg and initramfs (update-initramfs -k all -c -t)"
cp --preserve=mode,timestamps "$KEY_HOOK" "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
chown 0:0 "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
chmod 755 "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
# cryptroot's get_resume_devno, as the target's chroot sees /proc/swaps: its
# biggest /dev entry must be the claimed swap, as in the installer.
if [[ -n $SWAP_MAP ]]; then
    swap_dev=$(realpath "/dev/mapper/$SWAP_MAP")
    resume_dev=$(in_root sh -c 'grep ^/dev/ /proc/swaps | sort -rnk3 | head -n 1 | cut -d " " -f 1')
    [[ $resume_dev == "$swap_dev" ]] ||
        die "the target sees ${resume_dev:-no /dev swap} as /proc/swaps' biggest, not the swap $swap_dev: cryptroot would miss the resume device"
    echo "resume device as cryptroot's hook sees it: $resume_dev ($SWAP_MAP)"
fi
(
    umask 077
    printf 'UMASK=0077\n' >"$T/etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf"
    in_root update-initramfs -k all -c -t
)
[[ -s $T/boot/initrd.img-$kver ]] || die "no /boot/initrd.img-$kver"
initrd_list=$(in_root lsinitramfs "/boot/initrd.img-$kver")
grep -qE '^(\./)?cryptroot/crypttab$' <<<"$initrd_list" || die "the initramfs has no cryptroot/crypttab: it couldn't unlock the root"
grep -qE '^(\./)?etc/crypttab$' <<<"$initrd_list" || die "the initramfs has no etc/crypttab (encrypt_hook)"
grep -qE '^(\./)?crypto_keyfile\.bin$' <<<"$initrd_list" || die "the initramfs has no crypto_keyfile.bin (encrypt_hook)"
# cryptroot's own crypttab: the root's line, and the swap's as the resume
# device (/proc/swaps' biggest /dev entry).
initrd_tab=$(in_root sh -c 'd=$(mktemp -d /tmp/bko-initrd.XXXXXX) && unmkinitramfs "$1" "$d" &&
    find "$d" -path "*/cryptroot/crypttab" -exec cat {} +; rc=$?; rm -rf "$d"; exit $rc' sh "/boot/initrd.img-$kver")
sed 's/^/    initramfs: /' <<<"$initrd_tab"
grep -qE "^$ROOT_MAP [^ ]+ none( |$)" <<<"$initrd_tab" || die "the initramfs's cryptroot/crypttab has no line for $ROOT_MAP"
[[ -z $SWAP_MAP ]] || grep -qE "^$SWAP_MAP [^ ]+ none( |$)" <<<"$initrd_tab" ||
    die "the initramfs's cryptroot/crypttab has no line for the swap $SWAP_MAP (the installer's has it, as the resume device)"

# --- users ------------------------------------------------------------------------------
step "users: $USERNAME, host name $HOST"
for g in ${USER_GROUPS//,/ }; do in_root getent group "$g" >/dev/null || in_root groupadd --system "$g"; done
in_root useradd -m -U -s /bin/bash -c "$USERNAME" "$USERNAME"
in_root usermod -aG "$USER_GROUPS" "$USERNAME"
in_root chown -R "$USERNAME:$USERNAME" "/home/$USERNAME"
umask 077
pw=$(head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20)
printf '%s\n' "$pw" >"$T/root/tester-password"
umask 022
chmod 600 "$T/root/tester-password"
# SetPasswordJob: crypt() with crypt_gensalt(NULL, 0, ...), libxcrypt's
# default, yescrypt at cost 5 ($y$j9T$), then `usermod -p HASH USER` in the
# target.  chpasswd -c YESCRYPT (no PAM with -c; login.defs sets no
# YESCRYPT_COST_FACTOR, so cost 5) writes the same field, the password on
# its stdin instead of a hash on a command line.  Linux Lite 8.2's image has
# no /etc/shadow (nor gshadow; only a 2020 shadow.org) and every passwd line
# says "x": shadow's tools then keep passwords in /etc/passwd itself, so
# useradd left "!" there and the hash goes there, in the image's 664 file,
# as the installer's usermod puts it.  The check reads the target's files,
# not NSS: no shadow, no `getent shadow` line (the second rehearsal).
shadow_file=passwd; [[ ! -e $T/etc/shadow ]] || shadow_file=shadow
printf '%s:%s\n' "$USERNAME" "$pw" | in_root chpasswd -c YESCRYPT
unset pw
hash=$(user_pw_field "$T" "$USERNAME")
[[ $hash == '$y$j9T$'* ]] ||
    die "$USERNAME's password field in /etc/$shadow_file holds $(hash_kind "$hash"), not a yescrypt hash at libxcrypt's default cost (\$y\$j9T\$)"
[[ $shadow_file == shadow || ! -e $T/etc/shadow ]] || die "chpasswd made an /etc/shadow the image didn't have"
echo "$USERNAME's password: a $(hash_kind "$hash") hash in /etc/$shadow_file ($(stat -c '%a %U:%G' "$T/etc/$shadow_file"))"
unset hash
printf '%%sudo ALL=(ALL) ALL\n' >"$T/etc/sudoers.d/10-installer"
chmod 440 "$T/etc/sudoers.d/10-installer"
echo "$HOST" >"$T/etc/hostname"
hosts_text "$HOST" >"$T/etc/hosts"

# --- displaymanager ---------------------------------------------------------------------
# LightDM, basicSetup false: user-session (sed), the greeter (the first
# .desktop in usr/share/xgreeters, sorted: its sed finds no greeter-session
# line in lightdm.conf), then autologin off.
step "displaymanager: LightDM, session $DE_SESSION, no autologin"
[[ -x $T/usr/sbin/lightdm || -x $T/usr/bin/lightdm ]] || die "the image has no lightdm"
[[ -f $T/usr/share/xsessions/$DE_SESSION.desktop ]] || die "the image has no xsessions/$DE_SESSION.desktop"
[[ -f $T/etc/lightdm/lightdm.conf ]] || die "the image has no /etc/lightdm/lightdm.conf"
# find_preferred_greeter: the first directory of these that exists, its
# names sorted, the first ending .desktop; none: the module fails.
greeter=""
for g in usr/share/xgreeters usr/share/lightdm/greeters; do
    [[ -d $T/$g ]] || continue
    greeter=$(find "$T/$g" -mindepth 1 -maxdepth 1 -name '*.desktop' -printf '%f\n' | LC_ALL=C sort | awk 'NR == 1')
    [[ -z $greeter ]] || break
done
[[ -n $greeter ]] || die "the image has no LightDM greeter (the displaymanager module would fail)"
live sed -i -e "s/^.*user-session=.*/user-session=$DE_SESSION/" "$TL/etc/lightdm/lightdm.conf"
live sed -i -e "s/^.*greeter-session=.*/greeter-session=${greeter%.desktop}/" "$TL/etc/lightdm/lightdm.conf"
lightdm_autologin_off "$T/etc/lightdm/lightdm.conf" >"$W/lightdm.conf"
cat "$W/lightdm.conf" >"$T/etc/lightdm/lightdm.conf"

# --- grubcfg ----------------------------------------------------------------------------
step "grubcfg, the boot loader"
plymouth=no; in_root sh -c 'which plymouth' >/dev/null 2>&1 && plymouth=yes
! in_root sh -c 'which dracut' >/dev/null 2>&1 || die "the image has dracut: grubcfg would use rd.luks.uuid="
! in_root sh -c 'grep -q "^HOOKS.*systemd" /etc/mkinitcpio.conf' 2>/dev/null || die "the image has mkinitcpio's systemd hook"
# shellcheck disable=SC2046
cmdline=$(grub_cmdline "$ROOT_UUID" "$ROOT_MAP" "$plymouth" "$SWAP_MAP" $(grub_default_params "$T/etc/default/grub"))
grub_default_rewrite "$T/etc/default/grub" "$cmdline" "$DISTRIBUTOR" yes >"$W/grub.default"
rm "$T/etc/default/grub"
cat "$W/grub.default" >"$T/etc/default/grub"
grep -E '^GRUB_(CMDLINE_LINUX_DEFAULT|DISTRIBUTOR|ENABLE_CRYPTODISK)=' "$T/etc/default/grub" | sed 's/^/    /'

# --- bootloader -------------------------------------------------------------------------
# The target's /sys is a sysfs of its own (extraMounts), without efivarfs:
# grub-install says EFI variables aren't supported and makes no NVRAM
# entry, as in the installer; the firmware boots the fallback copy.
bits=$(cat /sys/firmware/efi/fw_platform_size 2>/dev/null || echo 64)
[[ $bits == 64 ]] || die "the firmware is ${bits}-bit: the installer would install grub-efi-ia32"
! findmnt -rn "$T/sys/firmware/efi/efivars" >/dev/null || die "efivarfs is mounted in the target"
in_root grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=$EFI_ID --force 2>&1 | sed 's/^/    /'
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
# installEFIFallback: EFI/Linux_Lite/grubx64.efi copied (shutil.copy2) to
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
# Ubuntu's grub-install puts its signed GRUB (and shim, mmx64.efi) there
# with a grub.cfg that opens the LUKS volume and reads /boot/grub's.
for f in grubx64.efi grub.cfg; do
    [[ -s $efi_dir/$EFI_ID/$f ]] || die "grub-install put no EFI/$EFI_ID/$f on the ESP"
done
grep -qE '^[[:space:]]*cryptomount ' "$efi_dir/$EFI_ID/grub.cfg" || die "EFI/$EFI_ID/grub.cfg doesn't open the LUKS volume (no cryptomount)"
cp --preserve=mode,timestamps "$efi_dir/$EFI_ID/grubx64.efi" "$boot_dir/bootx64.efi"
in_root grub-mkconfig -o /boot/grub/grub.cfg 2>/dev/null
grep -q '^[[:space:]]*linux[[:space:]]' "$T/boot/grub/grub.cfg" || die "/boot/grub/grub.cfg boots no kernel"
grep -q '^[[:space:]]*cryptomount ' "$T/boot/grub/grub.cfg" || die "/boot/grub/grub.cfg has no cryptomount"
! grep -q '^[[:space:]]*menuentry .*(on /dev/' "$T/boot/grub/grub.cfg" ||
    die "/boot/grub/grub.cfg lists another disk's system (os-prober ran)"

# --- shellprocess -----------------------------------------------------------------------
# shellprocess.conf's script, in the target, in order; a leading "-" in it
# (here: || true) lets the command fail.
step "shellprocess: Linux Lite's own steps"
sp() { in_root sh -c "$1"; }
sp "readlink -f /etc/localtime | sed s,.*/zoneinfo/,, > /root/.calamares-tz" || true
sp /usr/libexec/linuxlite/broadcom-ac-blacklist || true
sp /usr/libexec/linuxlite/calamares-write-language-chain.sh || true
sp "systemctl enable lightdm"
sp "systemctl set-default graphical.target"
sp "systemctl enable NetworkManager"
sp "apt purge -y ubiquity" >/dev/null 2>&1 || true
sp "rm -f /etc/gdm3/custom.conf" || true
sp "rm -f /etc/mdm/mdm.conf" || true
sp "rm -f /etc/lightdm/lightdm.conf.d/lightdm-autologin-greeter.conf" || true
sp "rm -f /etc/lightdm/lightdm.conf.d/99-autologin.conf" || true
sp "test -f /boot/efi/EFI/Linux_Lite/grub.cfg && install -d /boot/efi/EFI/ubuntu && cp -f /boot/efi/EFI/Linux_Lite/grub.cfg /boot/efi/EFI/ubuntu/grub.cfg" || true
sp /usr/libexec/linuxlite/choose-apt-mirror.sh || true
sp /usr/libexec/linuxlite/calamares-purge-unused-langpacks.sh || true
sp "rm -f /usr/share/applications/calamares.desktop" || true
sp "apt purge -y calamares calamares-settings-linuxlite" >/dev/null 2>&1 || true
sp "swapoff /dev/mapper/luks-* 2>/dev/null || true" || true
[[ -s $efi/EFI/ubuntu/grub.cfg ]] && cmp -s "$efi_dir/$EFI_ID/grub.cfg" "$efi/EFI/ubuntu/grub.cfg" ||
    die "EFI/ubuntu/grub.cfg isn't EFI/$EFI_ID/grub.cfg (the signed GRUB's prefix is /EFI/ubuntu)"
if [[ -n $SWAP_MAP ]] && grep -q "^$(realpath "/dev/mapper/$SWAP_MAP") " /proc/swaps; then
    die "the swap is still on after shellprocess's swapoff"
fi

# --- BackShot1's SSH ---------------------------------------------------------------------
step "SSH for BackShot1: root by key only, the fixed host key, avahi"
for p in openssh-server avahi-daemon; do
    [[ $(in_root dpkg-query -W -f '${db:Status-Status}' "$p" 2>/dev/null) == installed ]] || die "the image has no $p"
done
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -d -m 755 "$T/etc/ssh/sshd_config.d"
printf '# BackShot1: root by key only (linuxlite-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
    >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_root ssh-keygen -A >/dev/null
# The image starts sshd by ssh.socket; only if that's off, ssh.service.
in_root systemctl is-enabled -q ssh.socket 2>/dev/null || in_root systemctl enable ssh >/dev/null 2>&1 || true
in_root systemctl enable avahi-daemon >/dev/null 2>&1 || true

step "tidying the build's own files"
rm -f "$T/usr/sbin/policy-rc.d" "$no_prober"
cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" &&
    cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
[[ $(stat -c '%a %s %u' "$T/crypto_keyfile.bin") == "600 2048 0" ]] || die "/crypto_keyfile.bin isn't root's, 600, 2048 bytes"
# The passphrase in no file of the new system's /etc, /root or /boot (read
# by grep from the key file: never a command line).
leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" 2>/dev/null || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"
gone=$(in_root dpkg-query -W -f '${db:Status-Status} ${Package}\n' calamares calamares-settings-linuxlite 2>/dev/null | awk '$1 == "installed"' || true)
[[ -z $gone ]] || die "the installer's packages are still installed: $gone"

step "facts"
lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE "$DISK"
for p in "${parts[@]:1}"; do
    echo "$p:"; live cryptsetup luksDump "$p" | grep -E '^(Version|UUID|Cipher name|Cipher mode|Hash spec|MK bits):|^Key Slot [0-9]+: ENABLED'
done
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS -R "$T" | grep -vE " (proc|sysfs|tmpfs|devtmpfs) " | sed "s|^$T|/|; s|^//|/|"
[[ ! -e $T/etc/openswap.conf ]] || sed 's/^/    openswap.conf: /' "$T/etc/openswap.conf"
grep -E '^GRUB_(DISTRIBUTOR|CMDLINE_LINUX_DEFAULT|CMDLINE_LINUX|ENABLE_CRYPTODISK)=' "$T/etc/default/grub"
grep -m 3 -E '^\s*(cryptomount|linux|initrd)\s' "$T/boot/grub/grub.cfg"
grep -E '^\s*cryptomount\s' "$efi_dir/$EFI_ID/grub.cfg" | sed 's/^/    ESP grub.cfg: /'
find "$T/boot/efi" -type f | sed "s|^$T||" | sort
cmp -s "$efi_dir/$EFI_ID/grubx64.efi" "$boot_dir/bootx64.efi" && echo "the fallback ${boot_dir#"$T"}/ holds GRUB (grubx64.efi)"
echo "default target: $(in_root systemctl get-default 2>&1 || true)"
for u in ssh.socket ssh.service avahi-daemon lightdm NetworkManager; do echo "$u: $(in_root systemctl is-enabled "$u" 2>&1 || true)"; done
in_root id "$USERNAME"
ls -l "$T/crypto_keyfile.bin" "$T/root/tester-password" "$T/boot/initrd.img-$kver"
lsattr "$T/etc/apt/sources.list.d/ubuntu.sources" 2>/dev/null || true
ssh-keygen -lf "$T/etc/ssh/ssh_host_ed25519_key.pub" 2>/dev/null || cat "$T/etc/ssh/ssh_host_ed25519_key.pub"
df -h "$T" "$T/boot/efi"

step "unmounting"
sync
# The EXIT trap stays until the end: if a close fails, cleanup() still turns
# the rescue's own swap on again and retries the closes.
teardown
if [[ -n $SWAP_MAP ]]; then
    swapoff "/dev/mapper/$SWAP_MAP" 2>/dev/null || true
    cryptsetup close "$SWAP_MAP"
fi
cryptsetup close "$ROOT_MAP"
ROOT_MAP="" SWAP_MAP=""
host_swaps_back
rmdir "$W"
sync
echo BKO-LINUXLITE-INSTALL-OK
trap - EXIT
