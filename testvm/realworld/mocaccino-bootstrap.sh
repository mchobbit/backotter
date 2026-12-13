#!/bin/bash
# Install MocaccinoOS v26.12 (the KDE edition, MocaccinoOS-KDE-0.20261201.iso)
# on a real machine from another running Linux (the BackOtter rescue stick),
# the way MocaccinoOS's own installer, Calamares 3.4.2 with kpmcore 26.08.3,
# does "Erase disk" with "Encrypt system", for BackShot1
# (docs/design/mocaccino.md).  The installer's exec sequence (the ISO's
# /etc/calamares/settings.conf) is replayed step by step from its settings
# and module code, and the tools it runs on the live system (sfdisk, mkfs,
# cryptsetup, rsync, mkswap) are the live system's own: the ISO's
# rootfs.squashfs under a tmpfs overlay, chrooted into, as the live session
# is.  As root, on the rescue:
#
#   mocaccino-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       MocaccinoOS-KDE-0.20261201.iso; its sha256 is checked here (the
#             project publishes a .sha256 beside it and no signature)
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the volume's passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at the
#             installer's "Encrypt system", and at GRUB's prompt and the
#             initramfs's at each boot)
#
# The disk, as Calamares 3.4.2 and kpmcore 26.08.3 make it (UEFI, GPT; the
# partition module's doAutopartition, MocaccinoOS's partition.conf: no
# partitionLayout, no luksGeneration, initialSwapChoice file, ext4):
#   p1  at 2 MiB, 300 MiB (Calamares's built-in ESP size), no GPT name,
#       FAT32 (mkfs.fat -F32 -I), no label, /boot/efi
#   p2  the rest, to the last 4 KiB-aligned sector before the backup GPT's
#       67 (alignEndSectorTo4K), GPT name root (applyDefaultLabel): LUKS1
#       (kpmcore's luksFormat: -s 512 --type luks1, cryptsetup's other
#       defaults), opened as luks-<LUKS UUID>, holding ext4 (mkfs.ext4 -qF),
#       no label, at /.  /boot is in it: GRUB opens it (cryptodisk).
# No swap partition: the swap is /swapfile, 512 MiB of written zeros, mode
# 600, mkswap.  Mount options: mount.conf has no mountOptions, so every
# mount and every fstab line takes "defaults"; /tmp a tmpfs when the root's
# disk is an SSD (the fstab module's rule; the A100's NVMe is one).
# crypttab: luks-<UUID> UUID=<UUID> none luks: the fstab module runs before
# luksbootkeyfile, so there is no key file yet.  luksbootkeyfile then makes
# /crypto_keyfile.bin (2048 random bytes, mode 600) and adds it as a second
# key slot (cryptsetup luksAddKey, the passphrase on its stdin);
# dracutlukscfg writes /etc/dracut.conf.d/calamares-luks.conf, which puts
# /etc/crypttab and that key file in the initramfs.  grubcfg (overwrite
# false, /etc/default/grub present) sets GRUB_CMDLINE_LINUX_DEFAULT ('quiet
# rd.luks.uuid=<UUID> splash' and the image's own rd.udev.log-priority=3:
# dracut is there, so the systemd naming), GRUB_DISTRIBUTOR ('Mocaccino
# Linux') and GRUB_ENABLE_CRYPTODISK=y (the root is LUKS and /boot isn't
# apart).  The bootloader module: grub-install --target=x86_64-efi
# --efi-directory=/boot/efi --bootloader-id=Mocaccino_Linux --force, the
# fallback copy of EFI/Mocaccino_Linux/grubx64.efi to EFI/boot/bootx64.efi,
# grub-mkconfig -o /boot/grub/grub.cfg.  MocaccinoOS's own module
# (mocaccino/main.py): locale.conf and locale.gen, locale-gen, VirtualBox's
# service off, "mos config-update", "luet uninstall" of the live initramfs,
# "mocaccino-dracut --rebuild-all --force" (dracut -H without its systemd
# modules: the initramfs's crypt module), "luet uninstall" of the live setup
# and the installer, env-update.
#
# A stock installer-made system: GRUB asks for the passphrase before Linux
# (LUKS1, cryptodisk), and the initramfs's dracut crypt module likely asks
# again (crypttab's key field is none and nothing names the key file on the
# command line; unverified until rehearsal); no BackShot1 hook (BackShot1
# can't make this one hands-free: docs/design/mocaccino.md).  The user
# "tester" in MocaccinoOS's defaultGroups (the missing ones made with
# groupadd), a random password in /root/tester-password (mode 600, printed
# nowhere), root's the same (setRootPassword, doReusePassword); the locale
# en_US.UTF-8, the time zone Europe/Paris, the US keyboard.  Then, for
# BackShot1 only: root by key only over SSH, the fixed host key, sshd and
# avahi-daemon enabled (HOSTNAME.local); both are in the image.  Needs no
# network.  The passphrase is read only by cryptsetup, from KEYS_DIR on its
# stdin: never printed, logged, copied or put on a command line, and checked
# to be in no file of the new system.  Prints BKO-MOCACCINO-INSTALL-OK.
#
# Where this is not the installer: grub-mkconfig runs with os-prober off
# (/etc/grub.d/30_os-prober not executable while it runs, its mode put back
# after; MocaccinoOS's /etc/default/grub turns it on), so the stick and the
# backup drive aren't listed in the new grub.cfg; the live session's own
# /etc/resolv.conf (NetworkManager's) is stood in for by the image's, as
# noted where it happens; netinstall's choices are all left off.  What
# only the ISO can tell is checked here and stops the run when it differs
# (the "unverified until rehearsal" list in docs/design/mocaccino.md).

set -euo pipefail
USAGE="usage: mocaccino-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_SHA256=2b0d871f5e167845ce450e876bb506f5b1c3c53db21484ef522d1ac81c59a895
ISO_NAME=MocaccinoOS-KDE-0.20261201.iso
# The installer's layout (Calamares's built-in ESP size, its 2 MiB gap before
# the ESP on UEFI, the 67 sectors it leaves for the backup GPT).
ESP_START_MIB=2
ESP_MIB=300
GPT_OVERHEAD=67
ROOT_NAME=root
GUID_ESP=C12A7328-F81F-11D2-BA4B-00A0C93EC93B
GUID_LINUX=0FC63DAF-8483-4772-8E79-3D69D8477DE4
SWAP_FILE_MIB=512
KEYFILE_BYTES=2048
# The branding's bootloaderEntryName, and the bootloader module's EFI
# directory made of it (" /()" become "_-__").
DISTRIBUTOR="Mocaccino Linux"
EFI_ID=Mocaccino_Linux
# users.conf's defaultGroups, in its order.
GROUPS_WANTED="users lp video wheel audio cdrom cdrw scanner usb plugdev vboxusers vboxsf vboxguest messagebus lpadmin"
# services-systemd.conf's units, ACTION:NAME in its order (3.4.2 reads no
# "targets").
SERVICES="enable:NetworkManager disable:cpupower-frequency-set enable:cups enable:systemd-timesyncd enable:cronie enable:yip-boot enable:cosmic-greeter"
# settings.conf's exec sequence, which this script replays.
EXEC_SEQUENCE="partition mount unpackfs machineid fstab locale keyboard luksbootkeyfile dracutlukscfg users displaymanager networkcfg hwclock services-systemd mocaccino grubcfg bootloader umount"
# The mocaccino module's luet_packages2remove.
LUET_REMOVE="mocaccino/live-setup system/mocaccino-calamares apps/calamares repository/livecd"
# What a person picks in the installer's pages.
TZONE=Europe/Paris
LOCALE=en_US.UTF-8
KEYMAP=us
USERNAME=tester
W=/run/bko-mocaccino
umask 022    # the installer's: the files written below get its modes

die() { echo "mocaccino-bootstrap: $*" >&2; exit 1; }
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
    [[ $(LC_ALL=C tr -d ' -~' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a character that isn't printable ASCII: it must be typeable at GRUB's prompt"
}

# layout_sfdisk SECTOR_BYTES TOTAL_SECTORS: the partition table, as sfdisk
# input.  The root runs to doAutopartition's last usable sector:
# alignEndSectorTo4K(total - 67), which on 512-byte sectors rounds down to
# the last sector of a 4 KiB page and leaves other sizes alone.
layout_sfdisk() {
    local mib=$((1048576 / $1)) s1 s2 e last
    s1=$((ESP_START_MIB * mib))
    s2=$((s1 + ESP_MIB * mib))
    e=$(($2 - GPT_OVERHEAD))
    if [[ $1 -eq 512 ]]; then last=$((e - (e + 1) % 8)); else last=$e; fi
    echo "label: gpt"
    echo "start=$s1, size=$((ESP_MIB * mib)), type=$GUID_ESP"
    echo "start=$s2, size=$((last - s2 + 1)), type=$GUID_LINUX, name=\"$ROOT_NAME\""
}

# fstab_module_disk PARTITION: the fstab module's disk_name_for_partition
# (NVMe and MMC: the pN suffix off; else the digits).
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

# fstab_text ESP_UUID MAPPER ROOT_SSD: /etc/fstab: the partitions in disk
# order (the mount module's options: all "defaults"; check 1 for /, 2 for
# the ESP), the swap file's line the module sneaks in last, and /tmp on a
# tmpfs when the root's disk is an SSD.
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
    fstab_line /swapfile swap swap defaults 0
    if [[ $3 == yes ]]; then fstab_line tmpfs /tmp tmpfs defaults,noatime,mode=1777 0; fi
}

# crypttab_text MAPPER LUKS_UUID: /etc/crypttab, the root's line: password
# none (no /crypto_keyfile.bin when the fstab module runs) and
# crypttabOptions' luks (/boot is not apart).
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
}

# grub_cmdline LUKS_UUID MAPPER PLYMOUTH SYSTEMD_NAMING [EXISTING...]: the
# grubcfg module's kernel parameters: quiet, the root's LUKS parameters
# (systemd naming, with dracut or mkinitcpio's systemd hook: rd.luks.uuid;
# else cryptdevice= and root=), splash with Plymouth, then each existing
# GRUB_CMDLINE_LINUX_DEFAULT parameter whose name isn't there yet, nor
# quiet, resume or splash.  (rd.luks.key=/crypto_keyfile.bin only comes
# with mkinitcpio's systemd hook, which MocaccinoOS hasn't.)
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

# grub_default_rewrite FILE CMDLINE DISTRIBUTOR CRYPTODISK: FILE as the
# grubcfg module's update_existing_config writes it: every line stripped;
# the first line whose key (leading #s dropped) is GRUB_SAVEDEFAULT (when
# FILE sets it and the root is btrfs, f2fs or zfs: never here),
# GRUB_CMDLINE_LINUX_DEFAULT, GRUB_DISTRIBUTOR or, with CRYPTODISK yes,
# GRUB_ENABLE_CRYPTODISK becomes KEY=VALUE; keys no line had are appended,
# in that order.
grub_default_rewrite() {
    awk -v cmd="$2" -v dist="$3" -v crypt="$4" '
        BEGIN {
            n = 0
            k[++n] = "GRUB_CMDLINE_LINUX_DEFAULT"; v["GRUB_CMDLINE_LINUX_DEFAULT"] = "\047" cmd "\047"
            k[++n] = "GRUB_DISTRIBUTOR"; v["GRUB_DISTRIBUTOR"] = "\047" dist "\047"
            if (crypt == "yes") { k[++n] = "GRUB_ENABLE_CRYPTODISK"; v["GRUB_ENABLE_CRYPTODISK"] = "y" }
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

# locale_bases VALUE...: the mocaccino module's required_bases: each value
# but C and POSIX, cut at its first "." and then its first "@", once each,
# sorted (Python's sorted(): byte order).
locale_bases() {
    local v b
    for v in "$@"; do
        case $v in ''|C|POSIX) continue ;; esac
        b=${v%%.*}
        printf '%s\n' "${b%%@*}"
    done | LC_ALL=C sort -u
}

# mocaccino_locale_gen_rewrite FILE VALUE...: FILE as the mocaccino module's
# setup_locales leaves /etc/locale.gen: a blank line kept; a line whose
# first word (after leading "#"s and spaces) has a wanted base becomes
# "BASE.UTF-8 UTF-8" the first time and goes after; any other active line
# is commented out ("# " before it); comments kept; then every wanted base
# no line had, appended.
mocaccino_locale_gen_rewrite() {
    local f=$1 bases
    shift
    bases=$(locale_bases "$@" | paste -sd ' ' -)
    awk -v req="$bases" '
        BEGIN { n = split(req, r, " "); for (i = 1; i <= n; i++) need[r[i]] = 1 }
        {
            s = $0; sub(/^[ \t\r\n\f\v]+/, "", s); sub(/[ \t\r\n\f\v]+$/, "", s)
            if (s == "") { print; next }
            c = s; sub(/^[# ]+/, "", c); sub(/^[ \t\r\n\f\v]+/, "", c)
            w = c; sub(/[ \t\r\n\f\v].*$/, "", w)
            b = w; sub(/\..*$/, "", b); sub(/@.*$/, "", b)
            if (b != "" && (b in need)) {
                if (!(b in found)) { print b ".UTF-8 UTF-8"; found[b] = 1 }
                next
            }
            if (substr(s, 1, 1) != "#") { print "# " $0; next }
            print
        }
        END { for (i = 1; i <= n; i++) if (!(r[i] in found)) print r[i] ".UTF-8 UTF-8" }' "$f"
}

# locale_conf_text LOCALE: the mocaccino module's /etc/locale.conf: the
# locale module's localeConf (a QVariantMap: in key order), every key LOCALE.
locale_conf_text() {
    local k
    for k in LANG LC_ADDRESS LC_IDENTIFICATION LC_MEASUREMENT LC_MONETARY LC_NAME LC_NUMERIC LC_PAPER LC_TELEPHONE LC_TIME; do
        printf '%s=%s\n' "$k" "$1"
    done
}

# vconsole_rewrite FILE KEYMAP: the keyboard module's writeVConsoleData:
# FILE's lines (none when it is missing), each whose trimmed text starts
# with KEYMAP= replaced by KEYMAP=KEYMAP, and one appended when none was.
vconsole_rewrite() {
    if [[ -e $1 ]]; then
        awk -v km="$2" '{ t = $0; sub(/^[ \t\r\f\v]+/, "", t)
                          if (index(t, "KEYMAP=") == 1) { print "KEYMAP=" km; f = 1 } else print }
                        END { if (!f) print "KEYMAP=" km }' "$1"
    else
        printf 'KEYMAP=%s\n' "$2"
    fi
}

# x11_keyboard_text LAYOUT VARIANT: the keyboard module's writeX11Data, no
# additional layout.
x11_keyboard_text() {
    printf '# Read and parsed by systemd-localed. It'\''s probably wise not to edit this file\n'
    printf '# manually too freely.\n'
    printf 'Section "InputClass"\n'
    printf '        Identifier "system-keyboard"\n'
    printf '        MatchIsKeyboard "on"\n'
    printf '        Option "XkbLayout" "%s"\n' "$1"
    printf '        Option "XkbVariant" "%s"\n' "$2"
    printf 'EndSection\n'
}

# dracut_luks_conf_text: dracutlukscfg's /etc/dracut.conf.d/calamares-luks.conf
# with the root in LUKS, /boot not apart, no encrypted swap partition.
dracut_luks_conf_text() {
    printf '# Configuration file automatically written by the Calamares system installer\n'
    printf '# (This file is written once at install time and should be safe to edit.)\n'
    printf '# Enables support for LUKS full disk encryption with single sign on from GRUB.\n'
    printf '\n'
    printf '# force installing /etc/crypttab even if hostonly="no", install the keyfile\n'
    printf 'install_items+=" /etc/crypttab /crypto_keyfile.bin "\n'
}

# hosts_text HOSTNAME: the users module's /etc/hosts.
hosts_text() {
    printf '# Standard host addresses\n127.0.0.1  localhost\n::1        localhost ip6-localhost ip6-loopback\nff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n'
    printf '# This host address\n127.0.1.1  %s\n' "$1"
}

# kernel_version FILE_NAME: the kernel's version from its /boot name as
# mocaccino-dracut reads it (kernel-TYPE-ARCH-VERSION-mocaccino), with its
# type: "vanilla 6.18.65"; nothing for any other name.
kernel_version() {
    printf '%s\n' "$1" | sed -n 's/^kernel-\([A-Za-z0-9_]*\)-x86_64-\([0-9][0-9.]*[0-9]\)-mocaccino$/\1 \2/p'
}

# sshd_includes_dropins FILE: yes (status 0) when FILE has an active
# Include of /etc/ssh/sshd_config.d/*.conf, its path bare or in double
# quotes.
sshd_includes_dropins() {
    grep -qE '^[[:space:]]*Include[[:space:]]+("/etc/ssh/sshd_config\.d/\*\.conf"|/etc/ssh/sshd_config\.d/\*\.conf)[[:space:]]*$' "$1"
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
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot losetup cryptsetup find realpath cmp od tac; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true

step "checking $(basename "$ISO")"
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256 ($ISO_NAME)"

# The disk, by serial and nothing else: not USB, nor the one holding the ISO
# or the keys (the backup drive), nor the stick's.
# Each check fails closed: a command that errors, or a block device whose
# disks can't be told, stops the run.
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
ESP=$(part 1) ROOTP=$(part 2)

# --- The live system: the ISO's rootfs.squashfs under a tmpfs, chrooted into --------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.  The target is mounted inside the live root, at the
# installer's /tmp/calamares-root-*, so the live tools see it.
MAP=""
OSPROBER_MODE=""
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
    # os-prober's mode back if a failure came while it was off.
    if [[ -n $OSPROBER_MODE && -n ${T:-} && -e $T/etc/grub.d/30_os-prober ]]; then chmod "$OSPROBER_MODE" "$T/etc/grub.d/30_os-prober"; fi
    teardown
    if [[ -n $MAP && -e /dev/mapper/$MAP ]]; then cryptsetup close "$MAP"; fi
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "mocaccino-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-mocaccino "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
# unpackfs.conf's source, /tmp/mnt/device/rootfs.squashfs: the live
# initramfs's loader mounts the boot medium at /tmp/mnt/device.
SQFS=$W/iso/rootfs.squashfs
[[ -f $SQFS ]] || die "$ISO has no /rootfs.squashfs (unpackfs.conf's /tmp/mnt/device/rootfs.squashfs)"
mount -t squashfs -o loop,ro "$SQFS" "$W/lower"
SQ=$W/lower L=$W/live
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
osr=$L/etc/os-release; [[ -e $osr ]] || osr=$L/usr/lib/os-release
grep -qx 'ID=mocaccinoos' "$osr" 2>/dev/null || die "the ISO's live root isn't MocaccinoOS (no ID=mocaccinoos in its os-release)"
echo "image: $(. "$osr" && echo "${PRETTY_NAME:-$NAME}") ($ISO_NAME)"
CAL=$L/etc/calamares
MODS=$CAL/modules
BRAND=$CAL/branding/default/branding.desc
MOCMOD=$L/usr/lib64/calamares/modules/mocaccino/main.py
for f in "$CAL/settings.conf" "$BRAND" "$MOCMOD"; do [[ -f $f ]] || die "the live root has no ${f#"$L"}"; done
# The live session's own mount points.  rootfs.squashfs has no /sys (its
# top level: boot dev etc home media mnt opt proc root run tmp usr var and
# the usr links); the live initramfs makes it.  Made here in the overlay's
# tmpfs upper only: unpackfs copies the squashfs itself, not this overlay,
# so the target gets /sys as a real install does, from the mount module.
mkdir -p "$L"/{dev,proc,sys,run,tmp}
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
mkdir -p "$L/run/lock"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
mkdir -p "$L/tmp/mnt/device"; mount --bind "$W/iso" "$L/tmp/mnt/device"
live() { chroot "$L" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
# unsquashfs: unpackfs stops before it copies when the live system has none
# (it only counts the files with it).
for t in sfdisk mkfs.fat mkfs.ext4 cryptsetup rsync unsquashfs mkswap systemd-machine-id-setup python3; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done

# --- What only the ISO can tell: its installer's settings, as replayed below -----------
# Each one stops the run when the ISO differs from what docs/design/mocaccino.md
# was written from (codeberg Calamares v3.4.2, mocaccinoOS/os-commons).
step "checking the installer's settings against what this script replays"
conf() { [[ -f $MODS/$1 ]] || die "the live root has no /etc/calamares/modules/$1"; grep -v '^[[:space:]]*#' "$MODS/$1"; }
has() { local c; c=$(conf "$1"); grep -qE "$2" <<<"$c" || die "/etc/calamares/modules/$1 has no line like /$2/: the installer isn't the one this script replays"; }
lacks() { local c; c=$(conf "$1"); ! grep -qE "$2" <<<"$c" || die "/etc/calamares/modules/$1 sets /$2/: the installer isn't the one this script replays"; }
seq_got=$(exec_sequence "$CAL/settings.conf")
[[ $seq_got == "$EXEC_SEQUENCE" ]] || die "settings.conf's exec sequence is \"$seq_got\", not \"$EXEC_SEQUENCE\""
grep -qE '^branding:[[:space:]]*default[[:space:]]*$' "$CAL/settings.conf" || die "settings.conf's branding isn't default"
grep -qE '^dont-chroot:[[:space:]]*false' "$CAL/settings.conf" || die "settings.conf's dont-chroot isn't false"
brand=$(sed -n 's/^[[:space:]]*bootloaderEntryName:[[:space:]]*//p' "$BRAND" | sed 's/[[:space:]]*$//; s/^"\(.*\)"$/\1/')
[[ $brand == "$DISTRIBUTOR" ]] || die "the branding's bootloaderEntryName is \"$brand\", not \"$DISTRIBUTOR\""
for m in luksbootkeyfile.conf dracutlukscfg.conf hwclock.conf; do
    [[ ! -e $MODS/$m ]] || die "the live root has /etc/calamares/modules/$m: its settings aren't the defaults this script replays"
done
has partition.conf '^efiSystemPartition:[[:space:]]*"/boot/efi"'
has partition.conf '^initialSwapChoice:[[:space:]]*file'
has partition.conf '^defaultFileSystemType:[[:space:]]*"ext4"'
lacks partition.conf '^(luksGeneration|partitionLayout|efiSystemPartitionSize|efiSystemPartitionName|defaultPartitionTableType|efi):'
lacks mount.conf '^(mountOptions|btrfsSubvolumes):'
has mount.conf 'mountPoint:[[:space:]]*/run/lock'
has fstab.conf '^crypttabOptions:[[:space:]]*luks[[:space:]]*$'
lacks fstab.conf '^tmpOptions:'
has unpackfs.conf 'source:[[:space:]]*"/tmp/mnt/device/rootfs.squashfs"'
lacks unpackfs.conf '(exclude|excludeFile):'
has bootloader.conf '^efiBootLoader:[[:space:]]*"grub"'
lacks bootloader.conf '^(efiBootloaderId|installEFIFallback|installHybridGRUB):'
has grubcfg.conf '^overwrite:[[:space:]]*false'
lacks grubcfg.conf '^(prefer_grub_d|always_use_defaults|kernel_params|keep_distributor):'
has users.conf '^setRootPassword:[[:space:]]*true'
has users.conf '^doReusePassword:[[:space:]]*true'
has users.conf '^sudoersGroup:[[:space:]]*wheel'
has users.conf '^doAutologin:[[:space:]]*false'
lacks users.conf '^(userShell|home_permissions|home_umask|homePermissions|homeUMask|sudoersConfigureWithGroup|hostname|setHostname|passwordRequirements):'
groups_got=$(conf users.conf | awk '/^defaultGroups:/ { on = 1; next } /^[^ \t-]/ { on = 0 } on && /^[ \t]*- / { sub(/^[ \t]*- */, ""); printf "%s%s", s, $0; s = " " } END { print "" }')
[[ $groups_got == "$GROUPS_WANTED" ]] || die "users.conf's defaultGroups are \"$groups_got\", not \"$GROUPS_WANTED\""
has displaymanager.conf '^basicSetup:[[:space:]]*false'
lacks displaymanager.conf '^(defaultDesktopEnvironment|sysconfigSetup:[[:space:]]*true)'
has machineid.conf '^systemd:[[:space:]]*true'
has machineid.conf '^dbus:[[:space:]]*true'
has machineid.conf '^symlink:[[:space:]]*true'
has keyboard.conf '^writeEtcDefaultKeyboard:[[:space:]]*false'
has keyboard.conf '^xOrgConfFileName:[[:space:]]*"/etc/X11/xorg.conf.d/00-keyboard.conf"'
svc_got=$(conf services-systemd.conf | awk '/^units:/ { on = 1; next } /^[^ \t-]/ { on = 0 }
    on && /name:/ { n = $0; sub(/.*name:[ \t]*"?/, "", n); sub(/".*/, "", n) }
    on && /action:/ { a = $0; sub(/.*action:[ \t]*"?/, "", a); sub(/".*/, "", a); printf "%s%s:%s", s, a, n; s = " " }
    END { print "" }')
[[ $svc_got == "$SERVICES" ]] || die "services-systemd.conf's units are \"$svc_got\", not \"$SERVICES\""
# The mocaccino module's own steps, by the commands it runs.
for w in "mos config-update update --interactive=false -p /etc/luet/repos.conf.d" "'kernel/mocaccino-lts-initramfs'" \
    "'mocaccino-dracut', '--rebuild-all', '--force'" '"mocaccino/live-setup"' '"system/mocaccino-calamares"' \
    '"apps/calamares"' '"repository/livecd"' "'rm', '-rf', '/etc/skel/Desktop/Installer.desktop'" "['env-update']" \
    "'disable'" "'virtualbox-guest-additions.service'" 'locale_gen_path = os.path.join(install_path, "etc/locale.gen")' \
    'new_lines.append(f"{line_base}.UTF-8 UTF-8\n")' 'new_lines.append(f"# {line}")'; do
    grep -qF -- "$w" "$MOCMOD" || die "the mocaccino module (/usr/lib64/calamares/modules/mocaccino/main.py) has no $w: it isn't the one this script replays"
done
rm_got=$(sed -n '/^luet_packages2remove = \[/,/^\]/p' "$MOCMOD" | grep -oE '"[^"]+"' | tr -d '"' | paste -sd ' ' -)
[[ $rm_got == "$LUET_REMOVE" ]] || die "the mocaccino module's luet_packages2remove is \"$rm_got\", not \"$LUET_REMOVE\""
# VirtualBox's branch: the live session's systemd-detect-virt.
[[ $(systemd-detect-virt 2>/dev/null || true) != oracle ]] || die "this is VirtualBox: the mocaccino module would enable its guest additions"

# --- partition: erase, the table, LUKS1, the file systems ------------------------------
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
for n in $(lsblk -lnpo NAME "$DISK"); do swapoff "$n" 2>/dev/null || true; done
# What sits on $DISK's partitions, children first (each once: an md array on
# two partitions is listed under both).  Wiping one that also sits on
# another disk (an md array, an LV of a wider volume group) would write
# there too, so any such stops the run; the rest is taken down, and only
# then are the partitions and the disk wiped.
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
    crypt) cryptsetup close "$n" ;;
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
step "partitioning: ESP ${ESP_MIB} MiB at ${ESP_START_MIB} MiB, $ROOT_NAME the rest ($total sectors of $lss bytes)"
layout_sfdisk "$lss" "$total" | tee "$W/layout.sfdisk" | sed 's/^/    /'
live sfdisk --quiet --wipe always "$DISK" <"$W/layout.sfdisk"
udevadm settle
for _ in $(seq 20); do [[ -b $ESP && -b $ROOTP ]] && break; sleep 1; udevadm settle; done
[[ -b $ESP && -b $ROOTP ]] || die "no $ESP and $ROOTP after partitioning"
for p in "$ESP" "$ROOTP"; do dd if=/dev/zero of="$p" bs=1M count=4 conv=fsync status=none; done

step "file systems and LUKS1, with the live system's tools (kpmcore's commands)"
live mkfs.fat -F32 -I -v "$ESP" >/dev/null
live cryptsetup -s 512 --batch-mode --force-password --type luks1 luksFormat --key-file=- "$ROOTP" <"$KEY"
LUKS_UUID=$(live cryptsetup luksUUID "$ROOTP")
[[ $LUKS_UUID =~ ^[0-9a-f-]{36}$ ]] || die "$ROOTP's LUKS UUID is \"$LUKS_UUID\""
MAP=luks-$LUKS_UUID
live cryptsetup open --key-file=- "$ROOTP" "$MAP" <"$KEY"
live cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID|Cipher name|Cipher mode|Hash spec|MK bits):' || true
udevadm settle
live mkfs.ext4 -qF "/dev/mapper/$MAP"
udevadm settle
ESP_UUID=$(blkid -s UUID -o value "$ESP")
[[ -n $ESP_UUID ]] || die "no UUID for $ESP"

# --- mount ------------------------------------------------------------------------------
# The partitions and mount.conf's extraMounts, sorted by mount point; no
# mountOptions, so "defaults" for each (the extra mounts' own options for
# the binds).  The installer's mount point is tempfile.mkdtemp's.  Each
# mount point is the module's os.makedirs (umask 022: 755); unpackfs's rsync
# then skips /proc, /sys, /dev and /run (extraMounts' excludes) and deletes
# nothing, so the new system keeps these: /sys among them, though the
# squashfs has none.  (chcon --reference, which the module tries, isn't in
# the image: it only warns.)
TL=$(live mktemp -d /tmp/calamares-root-XXXXXXXX)
T=$L$TL
step "mounting the target at $TL"
mount -t ext4 -o defaults "/dev/mapper/$MAP" "$T"
mkdir -p "$T/boot/efi"; mount -t vfat -o defaults "$ESP" "$T/boot/efi"
mkdir -p "$T/dev"; mount --bind /dev "$T/dev"
mkdir -p "$T/proc"; mount -t proc -o defaults proc "$T/proc"
mkdir -p "$T/run"; mount -t tmpfs -o defaults tmpfs "$T/run"
mkdir -p "$T/run/lock"; mount --bind "$L/run/lock" "$T/run/lock"
if [[ -d /run/udev ]]; then mkdir -p "$T/run/udev"; mount --bind /run/udev "$T/run/udev"; fi
mkdir -p "$T/sys"; mount -t sysfs -o defaults sys "$T/sys"
mount -t efivarfs -o defaults efivarfs "$T/sys/firmware/efi/efivars"

# --- unpackfs ---------------------------------------------------------------------------
step "unpackfs: rsync of rootfs.squashfs to /"
mkdir -p "$L/tmp/bko-squashfs"; mount --bind "$SQ" "$L/tmp/bko-squashfs"
t0=$(date +%s)
set +e
live rsync -aHAXSr '--filter=-x trusted.overlay.*' --exclude /proc/ --exclude /sys/ --exclude /dev/ \
    --exclude /run/ --exclude /run/udev/ --exclude /run/lock/ --exclude /sys/firmware/efi/efivars/ \
    /tmp/bko-squashfs/ "$TL"
rc=$?
set -e
# 23: xattrs the ESP's FAT can't hold, which the installer lets pass.
[[ $rc -eq 0 || $rc -eq 23 ]] || die "rsync failed with $rc"
umount "$L/tmp/bko-squashfs"; rmdir "$L/tmp/bko-squashfs"
[[ $(stat -c %a "$T") != 777 ]] || chmod 755 "$T"
echo "copy took $(( $(date +%s) - t0 )) s (rsync $rc), $(du -sh -x "$T" | cut -f1) in /"
# Paths written below from outside the target (by this shell, or by the live
# root's tools, whose / isn't the target's): each must resolve inside the
# target, its parent directories' links and its own followed as this shell
# would follow them, so that no link (absolute, a relative one climbing out,
# or a linked parent directory) lands a write on the stick's or the live
# root's own files.  WRITE_DIRS are directories whose files are removed
# first and then written (the file itself may be a link in the image, as
# resolv.conf often is).  Checked here and again after the image's own
# tools have run (the mocaccino module), just before the last writes.
TR=$(realpath "$T")
WRITE_FILES="etc/fstab etc/crypttab etc/locale.gen etc/locale.conf etc/timezone etc/hostname etc/hosts etc/sddm.conf
    etc/vconsole.conf etc/X11/xorg.conf.d/00-keyboard.conf etc/dracut.conf.d/calamares-luks.conf etc/default/grub
    etc/sudoers.d/10-installer root/tester-password crypto_keyfile.bin swapfile etc/asound.state
    var/lib/alsa/asound.state root/.ssh/authorized_keys etc/ssh/sshd_config.d/10-backshot1.conf"
WRITE_DIRS="etc etc/default etc/ssh etc/ssh/sshd_config.d root/.ssh etc/NetworkManager/system-connections var/lib/dbus
    home/$USERNAME/Desktop"
check_writes() {
    local f r
    for f in $WRITE_FILES $WRITE_DIRS; do
        r=$(realpath -m -- "$T/$f") || die "the image's /$f doesn't resolve (a link loop?)"
        [[ $r == "$TR"/* ]] || die "the image's /$f resolves to $r, outside the target"
    done
}
check_writes
in_root() { chroot "$T" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root LANG=C.UTF-8 "$@"; }
for t in luet mocaccino-dracut dracut lsinitrd grub-install grub-mkconfig efibootmgr locale-gen env-update groupadd \
    useradd usermod chpasswd getent cryptsetup systemctl ssh-keygen sshd which; do
    in_root sh -c "command -v $t" >/dev/null || die "the image has no $t"
done
# The kernel luet installed: one, as mocaccino-dracut names it.
kernels=("$T"/boot/kernel-*-mocaccino)
[[ ${#kernels[@]} -eq 1 && -f ${kernels[0]} ]] || die "the image has ${#kernels[@]} /boot/kernel-*-mocaccino; this script knows one"
read -r ktype kv <<<"$(kernel_version "${kernels[0]##*/}")"
[[ $ktype == vanilla && -n $kv ]] || die "the image's kernel is ${kernels[0]##*/}: mocaccino-dracut --force names its initramfs as vanilla's"
kver=$kv-mocaccino
INITRAMFS=/boot/initramfs-vanilla-x86_64-$kver
[[ -d $T/usr/lib/modules/$kver || -d $T/lib/modules/$kver ]] || die "the image has no /usr/lib/modules/$kver"
echo "kernel: ${kernels[0]##*/} (modules $kver); live initramfs: $(ls "$T$INITRAMFS" "$T/boot/Initrd" 2>/dev/null | sed "s|^$T||" | paste -sd ' ' -)"
# The live initramfs has the very name mocaccino-dracut writes (/boot/Initrd
# links to it): its sum, to tell a rebuilt one from it.
live_initramfs=$(sha256sum 2>/dev/null <"$T$INITRAMFS" | cut -d' ' -f1) || live_initramfs=none
GRUB_DEFAULTS=$T/etc/default/grub
[[ -f $GRUB_DEFAULTS ]] || die "the image has no /etc/default/grub (grubcfg would write its own)"
[[ ! -e $T/etc/sddm.conf || -f $T/etc/sddm.conf ]] || die "the image's /etc/sddm.conf isn't a file"

# --- machineid --------------------------------------------------------------------------
step "machineid, fstab and the swap file, crypttab"
rm -f "$T/etc/machine-id" "$T/var/lib/dbus/machine-id"
live systemd-machine-id-setup --root="$TL" >/dev/null
[[ -s $T/etc/machine-id ]] || die "systemd-machine-id-setup made no /etc/machine-id"
mkdir -p "$T/var/lib/dbus"
in_root ln -sf /etc/machine-id /var/lib/dbus/machine-id

# --- fstab ------------------------------------------------------------------------------
fstab_ssd=$(disk_ssd /sys/block "$(fstab_module_disk "$ROOTP")")
echo "fstab module: $(fstab_module_disk "$ROOTP") ssd=$fstab_ssd"
fstab_text "$ESP_UUID" "$MAP" "$fstab_ssd" >"$T/etc/fstab"
crypttab_text "$MAP" "$LUKS_UUID" >"$T/etc/crypttab"
# create_swapfile: /swapfile (ext4: no subvolume), the zeros written out in
# full (16 KiB at a time), mode 600, mkswap.
: >"$T/swapfile"
dd if=/dev/zero of="$T/swapfile" bs=16384 count=$((SWAP_FILE_MIB * 64)) status=none
chmod 600 "$T/swapfile"
live mkswap "$TL/swapfile" >/dev/null
sed 's/^/    /' "$T/etc/fstab" | grep -v '^    #'
sed 's/^/    /' "$T/etc/crypttab" | grep -v '^    #'

# --- locale (the time zone), keyboard -------------------------------------------------------
step "time zone $TZONE, keyboard $KEYMAP"
[[ -e $T/usr/share/zoneinfo/$TZONE ]] || die "the image has no zoneinfo for $TZONE"
in_root rm -f /etc/localtime
in_root ln -s "/usr/share/zoneinfo/$TZONE" /etc/localtime
echo "$TZONE" >"$T/etc/timezone"
# keyboard: KEYMAP= in vconsole.conf (the "us" layout's console keymap is
# us, converted or legacy), the X11 file; /etc/default/keyboard not written.
vconsole_rewrite "$T/etc/vconsole.conf" "$KEYMAP" >"$W/vconsole.conf"
cat "$W/vconsole.conf" >"$T/etc/vconsole.conf"
mkdir -p "$T/etc/X11/xorg.conf.d"
x11_keyboard_text "$KEYMAP" "" >"$T/etc/X11/xorg.conf.d/00-keyboard.conf"

# --- luksbootkeyfile, dracutlukscfg -------------------------------------------------------
step "luksbootkeyfile: /crypto_keyfile.bin in a second key slot; dracutlukscfg"
(umask 077; head -c "$KEYFILE_BYTES" /dev/urandom >"$T/crypto_keyfile.bin")
[[ $(stat -c %s "$T/crypto_keyfile.bin") -eq $KEYFILE_BYTES ]] || die "/crypto_keyfile.bin isn't $KEYFILE_BYTES bytes"
dump=$(in_root cryptsetup luksDump "$ROOTP")
[[ $(sed -n 's/^Version:[[:space:]]*//p' <<<"$dump") == 1 ]] || die "$ROOTP isn't LUKS1"
in_root cryptsetup luksAddKey --key-file=- "$ROOTP" /crypto_keyfile.bin <"$KEY"
in_root cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin "$ROOTP" || die "/crypto_keyfile.bin doesn't open $ROOTP"
mkdir -p "$T/etc/dracut.conf.d"
dracut_luks_conf_text >"$T/etc/dracut.conf.d/calamares-luks.conf"

# --- users ------------------------------------------------------------------------------
step "users: $USERNAME, host name $HOST"
made=()
for g in $GROUPS_WANTED; do
    in_root getent group "$g" >/dev/null && continue
    in_root groupadd "$g" || die "groupadd $g failed"
    made+=("$g")
done
echo "groups made: ${made[*]:-none}"
in_root useradd -m -U -s /bin/bash -c "$USERNAME" "$USERNAME"
in_root usermod -aG "$(tr ' ' ',' <<<"$GROUPS_WANTED")" "$USERNAME"
in_root chown -R "$USERNAME:$USERNAME" "/home/$USERNAME"
printf '%%wheel ALL=(ALL) ALL\n' >"$T/etc/sudoers.d/10-installer"
chmod 440 "$T/etc/sudoers.d/10-installer"
# The password: one, for the user and for root (doReusePassword), hashed by
# libxcrypt's default method as SetPasswordJob's crypt_gensalt gives it
# (yescrypt); chpasswd -c YESCRYPT here.
umask 077
pw=$(head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20)
printf '%s\n' "$pw" >"$T/root/tester-password"
umask 022
chmod 600 "$T/root/tester-password"
printf '%s:%s\nroot:%s\n' "$USERNAME" "$pw" "$pw" | in_root chpasswd -c YESCRYPT ||
    die "chpasswd -c YESCRYPT failed: the image's shadow can't make the installer's yescrypt hash"
unset pw
for u in "$USERNAME" root; do
    [[ $(in_root getent shadow "$u" | cut -d: -f2) == '$y$'* ]] || die "$u's password isn't a yescrypt hash"
done
echo "$HOST" >"$T/etc/hostname"
hosts_text "$HOST" >"$T/etc/hosts"

# --- displaymanager, networkcfg, hwclock ----------------------------------------------
step "displaymanager (sddm), networkcfg, hwclock, services-systemd"
for dm in slim lightdm gdm lxdm; do
    [[ ! -e $T/usr/bin/$dm && ! -e $T/usr/sbin/$dm ]] || die "the image has $dm too: the displaymanager module would set it up as well"
done
[[ -e $T/usr/bin/sddm ]] || die "the image has no /usr/bin/sddm"
# The first of the module's desktop environments that is installed: Plasma,
# its plasma.desktop (X11's first, then Wayland's) and startplasma-x11 or
# the file's TryExec.
de=
for d in "$T/usr/share/xsessions/plasma.desktop" "$T/usr/share/wayland-sessions/plasma.desktop"; do
    [[ -f $d ]] || continue
    tryexec=$(sed -n 's/^TryExec=//p' "$d" | head -n 1)
    if [[ -e $T/usr/bin/startplasma-x11 ]]; then de=plasma
    elif [[ -n $tryexec ]]; then
        for b in /bin /usr/bin /sbin /usr/local/bin; do
            if [[ $tryexec == /* && -e $T$tryexec ]] || [[ $tryexec != /* && -e $T$b/$tryexec ]]; then de=plasma; fi
        done
    fi
    break
done
[[ $de == plasma ]] || die "the image's Plasma isn't found as the displaymanager module looks for it"
# set_autologin, as the module does it: configparser on /etc/sddm.conf, no
# autologin, Session=plasma.
live python3 -I - "$TL/etc/sddm.conf" "$de" <<'PY'
import configparser, os, sys
path, session = sys.argv[1], sys.argv[2]
c = configparser.ConfigParser(strict=False)
c.optionxform = str
if os.path.isfile(path):
    c.read(path)
if 'Autologin' not in c:
    c.add_section('Autologin')
if c.has_option('Autologin', 'User'):
    c.remove_option('Autologin', 'User')
c.set('Autologin', 'Session', session)
with open(path, 'w') as f:
    c.write(f, space_around_delimiters=False)
PY
# networkcfg: the live session's NetworkManager connections (none on the
# image) and its /etc/resolv.conf, copied without following a link.  The
# live session's is NetworkManager's, from its DHCP answer; here the image's
# own stands in for it.
if [[ -d $L/etc/NetworkManager/system-connections && -d $T/etc/NetworkManager/system-connections ]]; then
    for c in "$L"/etc/NetworkManager/system-connections/*; do
        [[ -e $c || -L $c ]] || continue
        [[ ${c##*/} != LTSP && ! -e $T/etc/NetworkManager/system-connections/${c##*/} ]] || continue
        cp -P --preserve=mode "$c" "$T/etc/NetworkManager/system-connections/"
    done
fi
if [[ -e $L/etc/resolv.conf || -L $L/etc/resolv.conf ]]; then
    rm -f "$T/etc/resolv.conf"
    cp -P --preserve=mode "$L/etc/resolv.conf" "$T/etc/resolv.conf"
fi
in_root hwclock --systohc --utc 2>/dev/null || in_root hwclock --systohc --utc --directisa 2>/dev/null ||
    echo "hwclock: neither the RTC nor the ISA method worked (the installer goes on too)"
# services-systemd: every unit non-mandatory, so a failure is only noted.
for s in $SERVICES; do
    if in_root systemctl "${s%%:*}" "${s#*:}" >/dev/null 2>&1; then echo "    systemctl ${s%%:*} ${s#*:}"
    else echo "    systemctl ${s%%:*} ${s#*:}: failed (not mandatory)"; fi
done

# --- mocaccino ----------------------------------------------------------------------------
step "the mocaccino module: locales, services, luet, mocaccino-dracut"
locale_conf_text "$LOCALE" >"$T/etc/locale.conf"
if [[ -e $T/etc/locale.gen ]]; then
    # shellcheck disable=SC2046
    mocaccino_locale_gen_rewrite "$T/etc/locale.gen" $(locale_conf_text "$LOCALE" | cut -d= -f2) >"$W/locale.gen"
    cat "$W/locale.gen" >"$T/etc/locale.gen"
    grep -v '^#' "$T/etc/locale.gen" | grep . | sed 's/^/    locale.gen: /'
fi
in_root locale-gen >"$W/locale-gen.log" 2>&1 || { tail -n 5 "$W/locale-gen.log"; echo "locale-gen failed (the installer goes on too)"; }
# setup_audio: the live session's /etc/asound.state (the image's, here).
if [[ -f $L/etc/asound.state ]]; then
    mkdir -p "$T/var/lib/alsa"
    cp --preserve=mode,timestamps "$L/etc/asound.state" "$T/etc/"
    cp --preserve=mode,timestamps "$L/etc/asound.state" "$T/var/lib/alsa/"
fi
in_root systemctl --no-reload disable virtualbox-guest-additions.service >/dev/null 2>&1 || true
in_root rm -rf /etc/xdg/autostart/vboxclient.desktop
rm -rf "$T/install-data"
if [[ -e $T/home/$USERNAME/Desktop/Installer.desktop || -L $T/home/$USERNAME/Desktop/Installer.desktop ]]; then
    rm -f "$T/home/$USERNAME/Desktop/Installer.desktop"
fi
# No netinstall choices: no luet install.  Each command's failure is only
# noted, as the module's target_env_call returns are; the initramfs is
# checked after.
in_root sh -c 'mos config-update update --interactive=false -p /etc/luet/repos.conf.d || true' >"$W/mos.log" 2>&1 || true
luet_rm() {
    if in_root luet uninstall -y "$1" >>"$W/luet.log" 2>&1; then echo "    luet uninstall $1"
    else echo "    luet uninstall $1: failed (the installer goes on)"; tail -n 3 "$W/luet.log" | sed 's/^/      /'; fi
}
luet_rm kernel/mocaccino-lts-initramfs
in_root mocaccino-dracut --rebuild-all --force >"$W/dracut.log" 2>&1 || true
grep -E '^(Building|Something|Error|No kernels)' "$W/dracut.log" | sed 's/^/    /' || true
for p in $LUET_REMOVE; do luet_rm "$p"; done
in_root rm -rf /etc/skel/Desktop/Installer.desktop
in_root env-update >/dev/null 2>&1 || echo "env-update failed (the installer goes on too)"
[[ -s $T$INITRAMFS ]] || { tail -n 20 "$W/dracut.log"; die "mocaccino-dracut made no $INITRAMFS: the system couldn't boot"; }
[[ $(sha256sum <"$T$INITRAMFS" | cut -d' ' -f1) != "$live_initramfs" ]] ||
    { tail -n 20 "$W/dracut.log"; die "$INITRAMFS is still the live initramfs: mocaccino-dracut didn't rebuild it"; }
in_root lsinitrd -m "$INITRAMFS" >"$W/initrd-modules.txt" 2>&1 || true
in_root lsinitrd "$INITRAMFS" >"$W/initrd-files.txt" 2>&1 || true
grep -qx crypt "$W/initrd-modules.txt" || die "the initramfs has no dracut crypt module: it couldn't open the root"
grep -qE '(^|[[:space:]])etc/crypttab$' "$W/initrd-files.txt" || die "the initramfs has no etc/crypttab"
echo "initramfs $INITRAMFS: crypt module; systemd module: $(grep -qx systemd "$W/initrd-modules.txt" && echo yes || echo no);" \
    "crypto_keyfile.bin: $(grep -qE '(^|[[:space:]])crypto_keyfile\.bin$' "$W/initrd-files.txt" && echo in it || echo not in it)"
check_writes
left=$(for f in /usr/bin/calamares /etc/calamares /boot/Initrd; do [[ ! -e $T$f && ! -L $T$f ]] || echo "$f"; done)
[[ -z $left ]] || echo "still there after the luet uninstalls (as the installer would leave them): $(paste -sd ' ' - <<<"$left")"

# --- grubcfg ----------------------------------------------------------------------------
step "grubcfg, the boot loader"
plymouth=no; in_root sh -c 'which plymouth' >/dev/null 2>&1 && plymouth=yes
sdnaming=no; in_root sh -c 'which dracut' >/dev/null 2>&1 && sdnaming=yes
if in_root sh -c 'grep -q "^HOOKS.*systemd" /etc/mkinitcpio.conf' 2>/dev/null; then sdnaming=yes; fi
[[ $sdnaming == yes ]] || die "the image has no dracut on PATH: grubcfg would write cryptdevice="
# shellcheck disable=SC2046
cmdline=$(grub_cmdline "$LUKS_UUID" "$MAP" "$plymouth" "$sdnaming" $(grub_default_params "$GRUB_DEFAULTS"))
grub_default_rewrite "$GRUB_DEFAULTS" "$cmdline" "$DISTRIBUTOR" yes >"$W/grub.default"
rm "$GRUB_DEFAULTS"
cat "$W/grub.default" >"$GRUB_DEFAULTS"
grep -E '^GRUB_(CMDLINE_LINUX_DEFAULT|DISTRIBUTOR|ENABLE_CRYPTODISK|SAVEDEFAULT|DISABLE_OS_PROBER)=' "$GRUB_DEFAULTS" | sed 's/^/    /'

# --- bootloader -------------------------------------------------------------------------
in_root grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=$EFI_ID --force
# installEFIFallback: EFI/Mocaccino_Linux/grubx64.efi copied (shutil.copy2)
# to bootx64.efi in the ESP's EFI/boot directory, in whatever case it has.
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
# GRUB's image opens the volume itself (GRUB_ENABLE_CRYPTODISK): its
# embedded configuration names it.
nodash=${LUKS_UUID//-/}
if grep -qaE "cryptomount -u ($nodash|$LUKS_UUID)" "$efi_dir/$EFI_ID/grubx64.efi"; then
    echo "GRUB's image: cryptomount -u $(grep -aoE "cryptomount -u ($nodash|$LUKS_UUID)" "$efi_dir/$EFI_ID/grubx64.efi" | head -n 1 | cut -d' ' -f3)"
else
    echo "GRUB's image: no cryptomount line found in EFI/$EFI_ID/grubx64.efi (unverified until rehearsal)"
fi
# grub-mkconfig with os-prober off: 30_os-prober not executable while it runs.
prober=$T/etc/grub.d/30_os-prober
if [[ -f $prober ]]; then OSPROBER_MODE=$(stat -c %a "$prober"); chmod a-x "$prober"; fi
in_root grub-mkconfig -o /boot/grub/grub.cfg 2>"$W/grub-mkconfig.log" || { tail -n 10 "$W/grub-mkconfig.log"; die "grub-mkconfig failed"; }
if [[ -n $OSPROBER_MODE ]]; then chmod "$OSPROBER_MODE" "$prober"; OSPROBER_MODE=""; fi
cfg=$T/boot/grub/grub.cfg
grep -qE "^[[:space:]]*linux[[:space:]]+/boot/${kernels[0]##*/}[[:space:]]" "$cfg" || die "/boot/grub/grub.cfg doesn't boot /boot/${kernels[0]##*/}"
grep -qE "^[[:space:]]*initrd[[:space:]](.*[[:space:]])?$INITRAMFS\$" "$cfg" || die "/boot/grub/grub.cfg doesn't load $INITRAMFS"
grep -qE "^[[:space:]]*cryptomount -u ($nodash|$LUKS_UUID)" "$cfg" || die "/boot/grub/grub.cfg has no cryptomount for the root's volume"
! grep -q '^[[:space:]]*menuentry .*(on /dev/' "$cfg" || die "/boot/grub/grub.cfg lists another disk's system (os-prober ran)"
partuuid=$(blkid -s PARTUUID -o value "$ESP")
nvram=$(in_root efibootmgr -v)
grep -iF "\\EFI\\$EFI_ID\\grubx64.efi" <<<"$nvram" | grep -i "$partuuid" >/dev/null ||
    die "grub-install made no NVRAM entry for EFI/$EFI_ID/grubx64.efi on $ESP ($partuuid)"

# umount copies no log: Calamares 3.4.2's C++ umount module ignores
# umount.conf's old srcLog/destLog keys, and preservefiles isn't in the
# exec sequence, so a stock install has no /var/log/Calamares.log either.

# --- BackShot1's SSH ---------------------------------------------------------------------
step "SSH for BackShot1: root by key only, the fixed host key"
for u in sshd avahi-daemon; do
    [[ -e $T/usr/lib/systemd/system/$u.service || -e $T/lib/systemd/system/$u.service ]] || die "the image has no $u.service"
done
# The image's line is Include "/etc/ssh/sshd_config.d/*.conf" (quoted), the
# only active line of its sshd_config: the drop-in's PermitRootLogin wins.
sshd_includes_dropins "$T/etc/ssh/sshd_config" || die "the image's /etc/ssh/sshd_config doesn't include sshd_config.d/*.conf"
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -d -m 755 "$T/etc/ssh/sshd_config.d"
printf '# BackShot1: root by key only (mocaccino-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
    >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_root ssh-keygen -A >/dev/null
in_root systemctl enable sshd.service >/dev/null 2>&1 || true
in_root systemctl enable avahi-daemon.service >/dev/null 2>&1 || true
for u in sshd avahi-daemon; do
    [[ $(in_root systemctl is-enabled "$u.service" 2>/dev/null) == enabled ]] || die "$u.service isn't enabled"
done

step "tidying and checking"
cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" &&
    cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
[[ $(stat -c %a "$T/crypto_keyfile.bin") == 600 ]] || die "/crypto_keyfile.bin isn't mode 600"
[[ -z $OSPROBER_MODE ]] || die "30_os-prober's mode wasn't put back"
# The passphrase in no file of the new system's /etc, /root or /boot (read
# by grep from the key file: never a command line).
leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" 2>/dev/null || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"

step "facts"
lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE "$DISK"
live cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID|Cipher name|Cipher mode|Hash spec|MK bits):|^Key Slot [0-9]: ENABLED' || true
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS -R "$T" | grep -vE " (proc|sysfs|tmpfs|efivarfs|devtmpfs) " | sed "s|^$T|/|; s|^//|/|"
grep -E '^GRUB_(DISTRIBUTOR|CMDLINE_LINUX_DEFAULT|CMDLINE_LINUX|ENABLE_CRYPTODISK)=' "$GRUB_DEFAULTS"
grep -m 3 -E '^\s*(cryptomount|linux|initrd)\s' "$cfg"
find "$T/boot/efi" -type f | sed "s|^$T||" | sort
cmp -s "$efi_dir/$EFI_ID/grubx64.efi" "$boot_dir/bootx64.efi" && echo "the fallback ${boot_dir#"$T"}/ holds GRUB (grubx64.efi)"
in_root efibootmgr -v | grep -Ev '^ +(dp|data):' || true
echo "default target: $(in_root systemctl get-default 2>&1 || true)"
for u in sshd avahi-daemon NetworkManager display-manager; do echo "$u: $(in_root systemctl is-enabled "$u" 2>&1 || true)"; done
in_root id "$USERNAME"
ls -l "$T/swapfile" "$T/crypto_keyfile.bin" "$T/root/tester-password" "$T$INITRAMFS"
ssh-keygen -lf "$T/etc/ssh/ssh_host_ed25519_key.pub" 2>/dev/null || cat "$T/etc/ssh/ssh_host_ed25519_key.pub"
df -h "$T" "$T/boot/efi"

step "unmounting"
sync
trap - EXIT
teardown
cryptsetup close "$MAP"
MAP=""
rmdir "$W"
sync
echo BKO-MOCACCINO-INSTALL-OK
