#!/bin/bash
# Install OpenMandriva Lx ROME 26.09 (x86_64, Plasma 6 Wayland: the rolling
# snapshot ISO of 2026-09-27, build 4765) on a real machine from another
# running Linux (the BackOtter rescue stick), the way OpenMandriva's own
# installer, Calamares 3.4.3 (calamares-3.4.3-3) with distro-release-installer
# 26.09, does "Erase disk" with "Encrypt system" ticked, for BackShot1
# (docs/design/openmandriva.md).  The installer's exec sequence
# (settings.conf) is replayed step by step: its Python modules as read from
# the ISO (their main.py checked by sha256), its C++ modules as read from
# Calamares 3.4.3's and kpmcore 26.08.1's sources, and its one process job
# (/usr/sbin/calamares-post-script, checked by sha256) run unchanged in the
# target, as the installer runs it.  The live system is the ISO's
# LiveOS/squashfs.img under a tmpfs overlay, chrooted into, the ISO at its
# /run/initramfs/omdv.  As root, on the rescue:
#
#   openmandriva-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       OpenMandrivaLx.rolling-snapshot.20260927.4765-plasma6wayland.x86_64.iso
#             (OpenMandriva publishes no signature for it); its sha256 is
#             checked here
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the volume's passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at the
#             installer's "Encrypt system" and at GRUB's prompt on each boot)
#
# The disk, as Calamares 3.4.3's doAutopartition and kpmcore 26.08.1's
# sfdisk backend make it (UEFI, GPT; partition.conf: efiSystemPartitionSize
# 300M, efiSystemPartitionName EFI, initialSwapChoice none, ext4, no
# luksGeneration, so LUKS1; no partitionLayout, so one "/" at 100%):
#   p1  at 2 MiB, 300 MiB, GPT name EFI, type EFI System, FAT32
#       (mkfs.fat -F32 -I -v), no label, /boot/efi
#   p2  the rest, up to the disk's last sector less GPT_TAIL, its end on a
#       4 KiB boundary (alignEndSectorTo4K), GPT name root (applyDefaultLabel),
#       type Linux filesystem: LUKS1 (kpmcore's luks create: -s 512
#       --batch-mode --force-password --type luks1, cryptsetup's other
#       defaults), opened as luks-<LUKS UUID>, holding ext4 (mkfs.ext4 -qF),
#       no label, /, /boot inside it
#   no swap (initialSwapChoice none)
# Mount options (mount.conf's mountOptions, which the fstab module copies):
# / defaults,noatime (and discard on an SSD), /boot/efi
# defaults,noatime,umask=0077,iocharset=iso8859-1; /tmp a tmpfs on an SSD.
# luksbootkeyfile: /crypto_keyfile.bin (2048 random bytes, mode 600) in a
# second key slot.  dracutlukscfg: /etc/dracut.conf.d/calamares-luks.conf
# puts crypttab and the key file in the initramfs.  crypttab: luks-<U>
# UUID=<U> /crypto_keyfile.bin luks.  dracut: the initramfs anew, opening
# root from the key file (systemd-cryptsetup), no prompt.  grubcfg
# (overwrite false: the image's /etc/default/grub edited in place):
# GRUB_CMDLINE_LINUX_DEFAULT 'quiet rd.luks.uuid=<U> splash' and the image's
# own words, GRUB_DISTRIBUTOR='openmandriva', GRUB_ENABLE_CRYPTODISK=y.  The
# bootloader module: grub2-install --target=x86_64-efi
# --efi-directory=/boot/efi --bootloader-id=OpenMandriva_Lx_[GRUB] --force
# (no shim: OpenMandriva's GRUB is unsigned), installEFIFallback's copy of
# grubx64.efi to EFI/BOOT/bootx64.efi, grub2-mkconfig.  The post script
# drops the locales but English, the live session's leftovers, kpat,
# VirtualBox's guest additions off VirtualBox, spice-vdagent off QEMU; the
# packages module removes calamares, console-setup, squashfs-tools and
# distro-release-installer (dnf5, offline).
#
# A stock installer-made system: GRUB asks for the passphrase at every boot
# (GRUB cryptodisk, /boot inside LUKS1), the initramfs opens the volume from
# the key file, no second prompt.  No BackShot1 hook: bs1-adopt can only
# record it attended (family A, bs1-luks's lk_grub_luks), as Q4OS's and
# Mocaccino's GRUB cryptodisk installs.  The user "tester" in users.conf's
# defaultGroups, a random password in /root/tester-password (mode 600,
# printed nowhere), root's password the same (typed apart in the installer:
# doReusePassword false; hashed apart here); the locale en_US.UTF-8, the time
# zone Europe/London, the US keyboard.  Then, for BackShot1 only: root by key
# only, the fixed host key (the ISO's shared host keys replaced),
# avahi-daemon enabled (HOSTNAME.local); sshd stays socket-activated, as the
# image has it.  Needs no network: everything comes from the ISO.  The
# passphrase is read only by cryptsetup, from KEYS_DIR on its stdin: never
# printed, logged, copied or put on a command line, and checked to be in no
# file of the new system.  Prints BKO-OPENMANDRIVA-INSTALL-OK.
#
# Where this is not the installer: the live session's state is stood in for
# (the live session's random seed is fresh random bytes; no GeoIP: the time
# zone is locale.conf's default; Calamares's own log and its settings dump,
# which preservefiles copies, are short stand-ins); dracut gets --kver (the
# rescue's kernel isn't the image's); grub2-mkconfig runs with
# GRUB_DISABLE_OS_PROBER=true in its environment (the file left as the
# installer leaves it), so the rescue stick and the backup drive aren't
# listed; the sfdisk commands are one script; the mount module's chcon is
# skipped (no SELinux).  Each is in docs/design/openmandriva.md.

set -euo pipefail
USAGE="usage: openmandriva-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_SHA256=da25d092140288983a823e54666ae9649ea1306fb447d8d8302f000a00d9eb2a
ISO_NAME=OpenMandrivaLx.rolling-snapshot.20260927.4765-plasma6wayland.x86_64.iso
OMV_VERSION_ID=26.09
OMV_BUILD_ID=20260915.01
KVER=7.2.7-desktop-1omv2690
POST_SCRIPT_SHA256=e6aa3875da4bc86eca035ed1d61aae63bffab8b980fb42c11fdda40e3d7e5291
# The Python modules replayed below, as read (calamares-3.4.3-3).
MODULE_SUMS="fstab:d9f6e5f455c783f18d17ee07383807d41b5dc6a097b024d4c97ddc9c0ae51a17
grubcfg:612ea6295ff8ef486aae0cc8d137960d738c92cfb1f134155f0575f4c5707b12
bootloader:c3dc7f67c48efb6745caee9f5146fda1dc46f6b08520e5e9e34c6ac38f30b8a5
displaymanager:08f0c2faa2296ed0bcc93357998270843e9b019ae1bcf6cf85f1f4130f93ddf7
localecfg:f331943ac14fe90c51d9c1906de59f58760feaa51df5e143add4885aa068a5cc
mount:0e54cf5108591e6cc156c26678265314806d5d74a0cca5ac70aae49cf5c98aa7
unpackfs:32d4d724506271f519f004a8f23cd27ecb714216dfd39e31040ebe978aff4e26
packages:37533edd4defc8f16b23cdb6521061a85697b2b20c210189d0f3a4e82ac5248a
networkcfg:421d5ff47bb050e828fae449312e262c9f98b75de1b1c999b57fa5a41f7a926d
hwclock:b9821643c4e177741dd24a8663ec3dfd198d9d1e2ed0c0136afa16824d78aea0
dracut:587cb4dce75a544bf697c708a75255ef1ac6c880ea242b721c9c0134eaba05df"
# The installer's layout: Calamares's 2 MiB gap before the ESP on UEFI,
# partition.conf's efiSystemPartitionSize and efiSystemPartitionName, the
# root's default GPT name; doAutopartition's last sector on GPT (the disk's
# sectors less GPT_TAIL, then alignEndSectorTo4K); welcome.conf's
# requiredStorage (GiB).
ESP_START_MIB=2
ESP_MIB=300
ESP_NAME=EFI
ROOT_NAME=root
GPT_TAIL=67
REQUIRED_GIB=8
GUID_ESP=C12A7328-F81F-11D2-BA4B-00A0C93EC93B
GUID_LINUX=0FC63DAF-8483-4772-8E79-3D69D8477DE4
KEYFILE_BYTES=2048
# bootloader.conf's efiBootloaderId, and the EFI directory and NVRAM label
# the module makes of it (efi_label); the branding's bootloaderEntryName
# (GRUB_DISTRIBUTOR).
EFI_ID_CONF="OpenMandriva Lx [GRUB]"
EFI_ID='OpenMandriva_Lx_[GRUB]'
DISTRIBUTOR=openmandriva
ESP_OPTS=defaults,noatime,umask=0077,iocharset=iso8859-1
EXEC_SEQUENCE="partition mount unpackfs machineid locale keyboard localecfg luksbootkeyfile dracutlukscfg fstab users removeuser displaymanager networkcfg hwclock services-systemd dracut grubcfg bootloader shellprocess packages preservefiles umount"
GROUPS_WANTED="users lp lpadmin video network storage wheel audio sambashare pipewire render input kvm"
TRY_REMOVE="calamares console-setup squashfs-tools distro-release-installer"
# What a person picks in the installer's pages: the time zone (locale.conf's
# region and zone: GeoIP needs the network), the locale, the keyboard, the
# user.
TZONE=Europe/London
LOCALE=en_US.UTF-8
USERNAME=tester
LIVE_USER=live
SESSION=plasma
W=/run/bko-openmandriva
umask 022    # the installer's: the files written below get its modes

die() { echo "openmandriva-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# --- The installer's rules, as functions (the unit tests run them) -----------------------

# check_passphrase FILE: its shape, never its bytes: 8 to 254 of them,
# printable ASCII (typed at GRUB's prompt), no newline.  254 is all GRUB's
# cryptodisk prompt keeps: grub_password_get into a buffer of
# GRUB_CRYPTODISK_MAX_PASSPHRASE (256) stores a key only while
# cur_len + 2 < 256, and drops the rest silently, so a longer passphrase
# would be luksFormat's but never GRUB's.
check_passphrase() {
    local n
    n=$(wc -c <"$1" | tr -d ' ')
    (( n >= 8 && n <= 254 )) || die "$1 is $n bytes: 8 to 254 (GRUB's prompt keeps no more), please"
    [[ $(tail -c 1 "$1" | od -An -tx1 | tr -d ' ') != 0a ]] || die "$1 ends with a newline: it must be printf '%s' PASSPHRASE"
    [[ $(tr -dc '\r\n' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a newline or CR in it"
    ! LC_ALL=C grep -q '[^ -~]' "$1" || die "$1 has a character that isn't printable ASCII: it must be typeable at the boot prompt"
}

# align_end_4k SECTOR_BYTES SECTOR: Calamares's alignEndSectorTo4K: on 512 B
# sectors the last sector of a 4 KiB page at or before SECTOR; any other
# sector size, SECTOR.
# urandom_pool_size FILE: machineid's getUrandomPoolSize on FILE (the
# kernel's /proc/sys/kernel/random/poolsize): its number when it reads more
# than 2 bytes and parses, else 512; never below 512 (minimumPoolSize), so
# 512 on kernels 5.18 and later, whose poolsize is 256.
urandom_pool_size() {
    local v n=512
    if [[ -r $1 ]]; then
        v=$(head -c 16 "$1"; echo x); v=${v%x}
        if (( ${#v} > 2 )); then
            v=${v%$'\n'}
            if [[ $v =~ ^[0-9]{1,9}$ ]]; then n=$((10#$v)); fi
        fi
    fi
    (( n >= 512 )) || n=512
    echo "$n"
}

align_end_4k() {
    if (( $1 != 512 )); then echo "$2"; else echo $(( $2 - ($2 + 1) % 8 )); fi
}

# layout_sfdisk SECTOR_BYTES SECTORS: the partition table, as sfdisk input:
# the ESP, then the root up to doAutopartition's last usable sector.  Dies
# where the welcome page would stop the install (a disk under
# requiredStorage).
layout_sfdisk() {
    local lss=$1 n=$2 mib s1 n1 s2 last
    (( n * lss >= REQUIRED_GIB * 1073741824 )) || die "the disk has $((n * lss)) bytes, under the installer's requiredStorage ($REQUIRED_GIB GiB)"
    mib=$((1048576 / lss))
    s1=$((ESP_START_MIB * mib)) n1=$((ESP_MIB * mib))
    s2=$((s1 + n1))
    last=$(align_end_4k "$lss" $((n - GPT_TAIL)))
    echo "label: gpt"
    echo "start=$s1, size=$n1, type=$GUID_ESP, name=\"$ESP_NAME\""
    echo "start=$s2, size=$((last - s2 + 1)), type=$GUID_LINUX, name=\"$ROOT_NAME\""
}

# fstab_module_disk PARTITION: the disk whose rotational flag the mount and
# fstab modules read (they get NVMe and MMC right).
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
# root_opts SSD: the mount module's get_mount_options for the ext4 root:
# mount.conf's ext4 options, and its ssdOptions on an SSD (no hddOptions).
root_opts() { if [[ $1 == yes ]]; then echo defaults,noatime,discard; else echo defaults,noatime; fi; }

# mount_options_of FILE FS: mount.conf's mountOptions entry for FS, as
# "options=A,B ssd=C hdd=D" (the YAML flow lists joined with commas).
mount_options_of() {
    awk -v fs="$2" '
        function list(s) { sub(/^[^\[]*\[/, "", s); sub(/\].*$/, "", s); gsub(/[ \t]/, "", s); return s }
        /^[^ \t#]/ { inmo = ($0 ~ /^mountOptions:/); on = 0; next }
        !inmo { next }
        /^[ \t]*- filesystem:/ { v = $0; sub(/.*filesystem:[ \t]*/, "", v); sub(/[ \t]+$/, "", v); on = (v == fs); if (on) found = 1; next }
        on && /^[ \t]+options:/ { o = list($0) }
        on && /^[ \t]+ssdOptions:/ { s = list($0) }
        on && /^[ \t]+hddOptions:/ { h = list($0) }
        END { if (found) printf "options=%s ssd=%s hdd=%s\n", o, s, h }' "$1"
}

# fstab_line DEVICE MOUNTPOINT FS OPTIONS CHECK, crypttab_line NAME DEVICE
# PASSWORD OPTIONS: the fstab module's print_fstab_line and
# print_crypttab_line (Python's "{:41} {:<14} {:<7} {:<10} 0 {}" and
# "{:21} {:<45} {} {}").
fstab_line() { printf '%-41s %-14s %-7s %-10s 0 %s\n' "$1" "$2" "$3" "$4" "$5"; }
crypttab_line() { printf '%-21s %-45s %s %s\n' "$1" "$2" "$3" "$4"; }

# fstab_text ESP_UUID ROOT_MAPPER ROOT_OPTS ROOT_SSD: /etc/fstab: the
# partitions in disk order (the ESP, the root) with the mount module's
# options, and /tmp on a tmpfs (fstab.conf's tmpOptions ssd) when the root's
# disk is an SSD.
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
    fstab_line "UUID=$1" /boot/efi vfat "$ESP_OPTS" 2
    fstab_line "/dev/mapper/$2" / ext4 "$3" 1
    if [[ $4 == yes ]]; then fstab_line tmpfs /tmp tmpfs defaults,noatime,mode=1777 0; fi
}

# crypttab_text ROOT_MAPPER ROOT_UUID: /etc/crypttab: the root's line,
# /crypto_keyfile.bin (it exists when the fstab module runs) and
# crypttabOptions (luks).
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
    crypttab_line "$1" "UUID=$2" /crypto_keyfile.bin luks
}

# dracut_luks_text: dracutlukscfg's /etc/dracut.conf.d/calamares-luks.conf
# (/ encrypted, /boot not apart: the key file line; no encrypted swap).
dracut_luks_text() {
    printf '%s\n' "# Configuration file automatically written by the Calamares system installer" \
        "# (This file is written once at install time and should be safe to edit.)" \
        "# Enables support for LUKS full disk encryption with single sign on from GRUB." "" \
        "# force installing /etc/crypttab even if hostonly=\"no\", install the keyfile" \
        "install_items+=\" /etc/crypttab /crypto_keyfile.bin \""
}

# grub_cmdline ROOT_UUID ROOT_MAPPER PLYMOUTH SYSTEMD_NAMING [EXISTING...]:
# the grubcfg module's kernel parameters: kernel_params (quiet), the root's
# LUKS parameters (systemd naming, with dracut: rd.luks.uuid; else
# cryptdevice= and root=), splash with Plymouth, then each existing
# GRUB_CMDLINE_LINUX_DEFAULT parameter whose name isn't there yet, nor
# quiet, resume or splash.  (No swap.)
grub_cmdline() {
    local ru=$1 rmap=$2 ply=$3 sd=$4 p q n have out
    local params=(quiet)
    shift 4
    if [[ $sd == yes ]]; then
        params+=("rd.luks.uuid=$ru")
    else
        params+=("cryptdevice=UUID=$ru:$rmap" "root=/dev/mapper/$rmap")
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

# x11_keyboard_text LAYOUT: the keyboard module's writeX11Data (3.4.3) for
# LAYOUT, no variant (its line written empty), no additional layout (so no
# XkbOptions line), no XkbModel line.
x11_keyboard_text() {
    printf '%s\n' "# Read and parsed by systemd-localed. It's probably wise not to edit this file" \
        "# manually too freely." 'Section "InputClass"' '        Identifier "system-keyboard"' \
        '        MatchIsKeyboard "on"' "        Option \"XkbLayout\" \"$1\"" '        Option "XkbVariant" ""' 'EndSection'
}

# default_keyboard_text MODEL LAYOUT: the keyboard module's
# writeDefaultKeyboardData (3.4.3) for MODEL and LAYOUT, no variant, no
# additional layout (so no XKBOPTIONS line).
default_keyboard_text() {
    printf '# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\n'
    printf 'XKBMODEL="%s"\nXKBLAYOUT="%s"\nXKBVARIANT=""\nBACKSPACE="guess"\n' "$1" "$2"
}

# hosts_text HOSTNAME: the users module's /etc/hosts (writeHostsFile).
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

# efi_label ID: the bootloader module's efi_label: str.maketrans(" /()",
# "_-__") (the brackets stay).
efi_label() { printf '%s\n' "$1" | sed 'y| /()|_-__|'; }

# default_groups FILE: users.conf's defaultGroups names, in order, on one
# line (an entry is "- NAME" or "- name: NAME" with more keys under it).
default_groups() {
    awk '/^[^ \t#]/ { on = ($0 ~ /^defaultGroups:/); next }
         on && /^[ \t]*-[ \t]/ { s = $0; sub(/^[ \t]*-[ \t]*/, "", s); sub(/^name:[ \t]*/, "", s); sub(/[ \t]*(#.*)?$/, "", s); printf "%s%s", sep, s; sep = " " }
         END { print "" }' "$1"
}

# try_remove_list FILE: packages.conf's try_remove names, in order, on one
# line.
try_remove_list() {
    awk '/try_remove:/ { on = 1; next } on && /^[ \t]*-[ \t].*:/ { on = 0; next } on && /^[ \t]*-[ \t]/ { s = $0; sub(/^[ \t]*-[ \t]*/, "", s); sub(/[ \t]*(#.*)?$/, "", s); gsub(/["\047]/, "", s); printf "%s%s", sep, s; sep = " "; next }
         on && /[^ \t]/ { on = 0 }
         END { print "" }' "$1"
}

# The initramfs, read with the target's own tools.  dracut 112's lsinitrd
# takes files out with `cpio --extract --to-stdout` (-f's files, -m's
# modules.txt, the version, the command line), which only GNU cpio has
# (or 3cpio, which lsinitrd prefers).  The target's cpio is libarchive's
# bsdcpio (cpio-3.8.9; the image has no GNU cpio), which has no
# --to-stdout: lsinitrd lists the files, reads none and exits non-zero
# (the first rehearsal, 2026-12-11).  So, unless the target has GNU cpio
# or 3cpio, the image is read as lsinitrd reads it, with the target's
# bsdtar (libarchive: every compression dracut uses): an early cpio
# (uncompressed, with early_cpio or microcode in it) first, then, past it
# (dracut's skipcpio), the main archive.

# initrd_lsinitrd: the target's lsinitrd can read images (GNU cpio, or
# 3cpio).
initrd_lsinitrd() {
    in_root sh -c 'command -v 3cpio || cpio --version 2>/dev/null | grep "GNU cpio"' >/dev/null 2>&1
}

# initrd_skip IMG: the target's skipcpio when IMG (the target's path)
# starts with an early cpio, else nothing.
initrd_skip() {
    local early s
    [[ $(head -c 6 -- "$T$1" | tr -d '\000') == 07070[12] ]] || return 0
    early=$(in_root bsdtar -tf "$1") || { echo "the target's bsdtar can't read $1" >&2; return 1; }
    grep -Eqx '(\./)?(early_cpio|kernel/[^/]+/microcode/[^/]+\.bin)' <<<"$early" || return 0
    for s in /usr/lib/dracut/src/skipcpio/skipcpio /usr/lib/dracut/skipcpio; do
        if [[ -x $T$s ]]; then echo "$s"; return 0; fi
    done
    echo "$1 starts with an early cpio, but the target has no /usr/lib/dracut/skipcpio to read past it" >&2
    return 1
}

# initrd_main IMG SKIP: IMG's main archive (still compressed).
initrd_main() { if [[ -n $2 ]]; then in_root "$2" "$1"; else in_root cat -- "$1"; fi; }

# initrd_read ls IMG / modules IMG / cat IMG FILE: the image's paths (no
# leading ./), its dracut modules (modules.txt, or lsinitrd -m's lines), or
# FILE's bytes (from the main archive).  Non-zero, with a message, when the
# target's tools can't read the image.
initrd_read() {
    local how=$1 img=$2 skip list d
    if initrd_lsinitrd; then
        case $how in
        ls) in_root lsinitrd "$img" | sed -E 's/ -> .*//; s/.* //; s|^\./||' ;;
        modules) in_root lsinitrd -m "$img" ;;
        cat) in_root lsinitrd -f "$3" "$img" ;;
        esac
        return
    fi
    skip=$(initrd_skip "$img") || return 1
    list=$(initrd_main "$img" "$skip" | in_root bsdtar -tf -) || { echo "the target's bsdtar can't list $img" >&2; return 1; }
    case $how in
    ls)
        { if [[ -n $skip ]]; then in_root bsdtar -tf "$img" || return 1; fi
          printf '%s\n' "$list"; } | sed 's|^\./||'
        ;;
    modules)
        for d in lib64/dracut lib/dracut usr/lib64/dracut usr/lib/dracut; do
            if grep -Eqx "(\./)?$d/modules\.txt" <<<"$list"; then
                initrd_main "$img" "$skip" | in_root bsdtar -xOf - "$d/modules.txt"
                return
            fi
        done
        ;;
    cat) initrd_main "$img" "$skip" | in_root bsdtar -xOf - "$3" ;;
    esac
}

# SDDM_PY (run by the live system's python3, FILE SESSION): the
# displaymanager module's DMsddm.set_autologin with no autologin user:
# configparser (strict=False, case kept) reads sddm.conf, [Autologin] made
# if missing, its User dropped, its Session set; written with no spaces
# around "=" (the comments are lost, as the installer loses them).
SDDM_PY='import configparser, os, sys
path, session = sys.argv[1], sys.argv[2]
c = configparser.ConfigParser(strict=False)
c.optionxform = str
if os.path.isfile(path):
    c.read(path)
if "Autologin" not in c:
    c.add_section("Autologin")
if c.has_option("Autologin", "User"):
    c.remove_option("Autologin", "User")
c.set("Autologin", "Session", session)
with open(path, "w") as f:
    c.write(f, space_around_delimiters=False)'

# HASH_PY (run by the live system's python3, the password on its stdin):
# the users module's SetPasswordJob hash: crypt(password,
# crypt_gensalt(NULL, 0, NULL, 0)), libxcrypt's default method and a random
# salt, as the installer's process computes it on the live system.
HASH_PY='import ctypes, sys
lc = ctypes.CDLL("libcrypt.so.2")
lc.crypt_gensalt.restype = ctypes.c_char_p
lc.crypt_gensalt.argtypes = [ctypes.c_char_p, ctypes.c_ulong, ctypes.c_char_p, ctypes.c_int]
lc.crypt.restype = ctypes.c_char_p
lc.crypt.argtypes = [ctypes.c_char_p, ctypes.c_char_p]
pw = sys.stdin.buffer.readline().rstrip(b"\n")
salt = lc.crypt_gensalt(None, 0, None, 0)
h = lc.crypt(pw, salt) if salt else None
if not h or h.startswith(b"*"):
    sys.exit("crypt failed")
sys.stdout.write(h.decode("ascii") + "\n")'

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
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot losetup cryptsetup find realpath cmp od tac swapoff timeout; do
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
ESP=$(part 1) ROOTP=$(part 2)
# The welcome page's storage check, before anything is erased.
(( $(blockdev --getsize64 "$DISK") >= REQUIRED_GIB * 1073741824 )) || die "$DISK is under the installer's requiredStorage ($REQUIRED_GIB GiB)"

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
        echo "openmandriva-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-openmandriva "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
SQFS=$W/iso/LiveOS/squashfs.img
[[ -f $SQFS ]] || die "$ISO has no LiveOS/squashfs.img"
mount -t squashfs -o loop,ro "$SQFS" "$W/lower"
SQ=$W/lower L=$W/live
[[ -f $SQ/usr/lib/os-release && -d $SQ/etc/calamares ]] || die "the ISO's squashfs isn't a live root with Calamares (a nested rootfs image?)"
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
osr=$L/usr/lib/os-release
grep -qx 'ID="openmandriva"' "$osr" && grep -qx "VERSION_ID=\"$OMV_VERSION_ID\"" "$osr" && grep -qx "BUILD_ID=\"$OMV_BUILD_ID\"" "$osr" ||
    die "the ISO's live root isn't OpenMandriva Lx $OMV_VERSION_ID build $OMV_BUILD_ID (/usr/lib/os-release)"
CAL=$L/etc/calamares
MODS=$CAL/modules
BRAND=$CAL/branding/auto/branding.desc
PYMODS=$SQ/usr/lib64/calamares/modules
for f in "$CAL/settings.conf" "$BRAND" "$SQ/usr/bin/calamares-post-script"; do [[ -f $f ]] || die "the live root has no ${f#"$W"/*/}"; done
# shellcheck source=/dev/null
echo "image: $(. "$osr" && echo "$PRETTY_NAME, build $BUILD_ID")"
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
# The live session's boot medium, where unpackfs.conf's source is.
mkdir -p "$L/run/initramfs/omdv"; mount --bind "$W/iso" "$L/run/initramfs/omdv"
live() { chroot "$L" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
for t in sfdisk wipefs mkfs.fat mkfs.ext4 cryptsetup rsync systemd-machine-id-setup mktemp python3; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done

# --- What only the ISO can tell: its installer's settings, as replayed below -----------
# Each one stops the run when the ISO differs from what
# docs/design/openmandriva.md was written from.
step "checking the installer's settings against what this script replays"
conf() { [[ -f $MODS/$1 ]] || die "the live root has no /etc/calamares/modules/$1"; grep -v '^[[:space:]]*#' "$MODS/$1"; }
has() { local c; c=$(conf "$1"); grep -qE "$2" <<<"$c" || die "/etc/calamares/modules/$1 has no line like /$2/: the installer isn't the one this script replays"; }
lacks() { local c; c=$(conf "$1"); ! grep -qE "$2" <<<"$c" || die "/etc/calamares/modules/$1 sets /$2/: the installer isn't the one this script replays"; }
seq_got=$(exec_sequence "$CAL/settings.conf")
[[ $seq_got == "$EXEC_SEQUENCE" ]] || die "settings.conf's exec sequence is \"$seq_got\", not \"$EXEC_SEQUENCE\""
grep -qE '^branding:[[:space:]]*auto[[:space:]]*$' "$CAL/settings.conf" || die "settings.conf's branding isn't auto"
grep -qE '^dont-chroot:[[:space:]]*false' "$CAL/settings.conf" || die "settings.conf's dont-chroot isn't false"
grep -qE '^oem-setup:[[:space:]]*false' "$CAL/settings.conf" || die "settings.conf's oem-setup isn't false"
brand=$(sed -n 's/^[[:space:]]*bootloaderEntryName:[[:space:]]*//p' "$BRAND" | sed 's/[[:space:]]*$//; s/^"\(.*\)"$/\1/')
[[ $brand == "$DISTRIBUTOR" ]] || die "the branding's bootloaderEntryName is \"$brand\", not \"$DISTRIBUTOR\""
while IFS=: read -r m s; do
    got=$(sha256sum "$PYMODS/$m/main.py" 2>/dev/null | awk '{ print $1 }')
    [[ $got == "$s" ]] || die "the live root's calamares module $m (main.py) isn't the one this script replays (sha256 ${got:-none})"
done <<<"$MODULE_SUMS"
got=$(sha256sum "$SQ/usr/bin/calamares-post-script" | awk '{ print $1 }')
[[ $got == "$POST_SCRIPT_SHA256" ]] || die "the live root's calamares-post-script isn't the one this script was written for (sha256 $got)"
[[ $(readlink "$SQ/usr/sbin") == bin ]] || die "the live root's /usr/sbin isn't a link to bin (shellprocess runs /usr/sbin/calamares-post-script)"
for m in luksbootkeyfile.conf dracutlukscfg.conf localecfg.conf networkcfg.conf hwclock.conf dracut.conf; do
    [[ ! -e $MODS/$m ]] || die "the live root has /etc/calamares/modules/$m: its settings aren't the defaults this script replays"
done
has partition.conf '^efiSystemPartition:[[:space:]]*"/boot/efi"'
has partition.conf '^efiSystemPartitionSize:[[:space:]]*300M[[:space:]]*$'
has partition.conf '^efiSystemPartitionName:[[:space:]]*EFI[[:space:]]*$'
has partition.conf '^initialSwapChoice:[[:space:]]*none'
has partition.conf '^defaultPartitionTableType:[[:space:]]*gpt'
has partition.conf '^defaultFileSystemType:[[:space:]]*"ext4"'
lacks partition.conf '^(luksGeneration|partitionLayout|efi|enableLuksAutomatedPartitioning):'
[[ $(mount_options_of "$MODS/mount.conf" default) == "options=defaults,noatime ssd= hdd=" ]] || die "mount.conf's default mountOptions aren't defaults,noatime"
[[ $(mount_options_of "$MODS/mount.conf" efi) == "options=$ESP_OPTS ssd= hdd=" ]] || die "mount.conf's efi mountOptions aren't $ESP_OPTS"
[[ $(mount_options_of "$MODS/mount.conf" ext4) == "options=defaults,noatime ssd=discard hdd=" ]] || die "mount.conf's ext4 mountOptions aren't defaults,noatime (discard on an SSD)"
has mount.conf '^[[:space:]]+mountPoint:[[:space:]]*/sys/firmware/efi/efivars'
has fstab.conf '^crypttabOptions:[[:space:]]*luks[[:space:]]*$'
has fstab.conf '^[[:space:]]+options:[[:space:]]*"defaults,noatime,mode=1777"'
has unpackfs.conf 'source:[[:space:]]*"/run/initramfs/omdv/LiveOS/squashfs.img"'
lacks unpackfs.conf '(exclude|excludeFile):'
has bootloader.conf '^efiBootLoader:[[:space:]]*"grub"'
has bootloader.conf '^installEFIFallback:[[:space:]]*true'
has bootloader.conf '^grubInstall:[[:space:]]*"grub2-install"'
has bootloader.conf '^grubMkconfig:[[:space:]]*"grub2-mkconfig"'
has bootloader.conf '^grubCfg:[[:space:]]*"/boot/grub2/grub.cfg"'
[[ $(conf bootloader.conf | sed -n 's/^efiBootloaderId:[[:space:]]*//p' | sed 's/[[:space:]]*$//') == "\"$EFI_ID_CONF\"" ]] ||
    die "bootloader.conf's efiBootloaderId isn't \"$EFI_ID_CONF\""
lacks bootloader.conf '^(installHybridGRUB|efiBootLoaderVar):'
[[ $(efi_label "$EFI_ID_CONF") == "$EFI_ID" ]] || die "efi_label of \"$EFI_ID_CONF\" isn't $EFI_ID"
has grubcfg.conf '^overwrite:[[:space:]]*false'
has grubcfg.conf '^prefer_grub_d:[[:space:]]*false'
lacks grubcfg.conf '^(keep_distributor|always_use_defaults|kernel_params):'
has users.conf '^setRootPassword:[[:space:]]*true'
has users.conf '^doReusePassword:[[:space:]]*false'
has users.conf '^doAutologin:[[:space:]]*false'
has users.conf '^sudoersGroup:[[:space:]]*wheel'
has users.conf '^sudoersConfigureWithGroup:[[:space:]]*false'
has users.conf '^setHostname:[[:space:]]*EtcFile'
has users.conf '^writeHostsFile:[[:space:]]*true'
lacks users.conf '^(userShell|home_permissions|home_umask):|^[[:space:]]+(shell|home_umask):'
groups_got=$(default_groups "$MODS/users.conf")
[[ $groups_got == "$GROUPS_WANTED" ]] || die "users.conf's defaultGroups are \"$groups_got\", not \"$GROUPS_WANTED\""
has removeuser.conf "^username:[[:space:]]*${LIVE_USER}[[:space:]]*$"
has displaymanager.conf '^basicSetup:[[:space:]]*false'
has displaymanager.conf '^sysconfigSetup:[[:space:]]*false'
has displaymanager.conf "^[[:space:]]+desktopFile:[[:space:]]*${SESSION}[[:space:]]*$"
for k in systemd dbus dbus-symlink entropy-copy; do has machineid.conf "^$k:[[:space:]]*true"; done
has machineid.conf '^[[:space:]]+- /var/lib/urandom/random-seed'
has packages.conf '^backend:[[:space:]]*dnf5'
has packages.conf '^update_db:[[:space:]]*false'
has packages.conf '^update_system:[[:space:]]*false'
rm_got=$(try_remove_list "$MODS/packages.conf")
[[ $rm_got == "$TRY_REMOVE" ]] || die "packages.conf's try_remove is \"$rm_got\", not \"$TRY_REMOVE\""
has shellprocess.conf '^dontChroot:[[:space:]]*false'
has shellprocess.conf '^[[:space:]]+- command:[[:space:]]*"/usr/sbin/calamares-post-script"'
[[ $(conf shellprocess.conf | grep -c 'command:') == 1 ]] || die "shellprocess.conf runs more than the post script"
has preservefiles.conf 'dest:[[:space:]]*/var/log/Calamares.log'
has preservefiles.conf 'dest:[[:space:]]*/var/log/Calamares-install.json'
has locale.conf '^region:[[:space:]]*"Europe"'
has locale.conf '^zone:[[:space:]]*"London"'
has keyboard.conf '^xOrgConfFileName:[[:space:]]*"/etc/X11/xorg.conf.d/00-keyboard.conf"'
has keyboard.conf '^convertedKeymapPath:[[:space:]]*"/usr/lib/kbd/keymaps/xkb"'
lacks keyboard.conf '^(useLocale1|writeEtcDefaultKeyboard):'
lacks services-systemd.conf '^units:'
# What the installer's live session would find: no locale.gen (localecfg
# runs no locale-gen), no converted keymaps (the legacy keymap us).
[[ ! -e $L/etc/locale.gen ]] || die "the live root has an /etc/locale.gen: localecfg would rewrite it"
[[ ! -e $L/usr/lib/kbd/keymaps/xkb ]] || die "the live root has converted keymaps: the keyboard module might take one"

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
step "partitioning: ESP ${ESP_MIB} MiB at ${ESP_START_MIB} MiB, the root ($total sectors of $lss bytes)"
layout_sfdisk "$lss" "$total" >"$W/layout.sfdisk"
sed 's/^/    /' "$W/layout.sfdisk"
live sfdisk --quiet --wipe always "$DISK" <"$W/layout.sfdisk"
udevadm settle
for _ in $(seq 20); do [[ -b $ESP && -b $ROOTP ]] && break; sleep 1; udevadm settle; done
[[ -b $ESP && -b $ROOTP ]] || die "no $ESP and $ROOTP after partitioning"
# kpmcore's clobberFileSystem before each new file system.
for p in "$ESP" "$ROOTP"; do live wipefs --all -q "$p"; done

step "file systems and LUKS1, with the live system's tools (kpmcore's commands)"
live mkfs.fat -F32 -I -v "$ESP" >/dev/null
# kpmcore's luks create (luksFormat, the passphrase on stdin) and open as
# luks-<LUKS UUID>.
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
# The partitions and mount.conf's extraMounts, sorted by mount point, each
# with the options the mount module gives it (mount.conf's mountOptions:
# the ESP's "efi", the root's ext4 with discard on an SSD, the extra mounts'
# "default"; the binds "bind").  The mount point is tempfile.mkdtemp's.
ssd=$(disk_ssd /sys/block "$(fstab_module_disk "$ROOTP")")
ROOT_OPTS=$(root_opts "$ssd")
echo "mount module: $(fstab_module_disk "$ROOTP") ssd=$ssd: / $ROOT_OPTS, /boot/efi $ESP_OPTS"
TL=$(live mktemp -d /tmp/calamares-root-XXXXXXXX)
T=$L$TL
step "mounting the target at $TL"
mount -t ext4 -o "$ROOT_OPTS" "/dev/mapper/$MAP" "$T"
mkdir -p "$T/boot/efi"
mount -t vfat -o "$ESP_OPTS" "$ESP" "$T/boot/efi" ||
    die "can't mount the ESP with the installer's options ($ESP_OPTS): does this kernel have nls_iso8859-1?"
mkdir -p "$T/dev"; mount -o bind /dev "$T/dev"
mkdir -p "$T/proc"; mount -t proc -o defaults,noatime proc "$T/proc"
mkdir -p "$T/run"; mount -t tmpfs -o defaults,noatime tmpfs "$T/run"
if [[ -d /run/udev ]]; then mkdir -p "$T/run/udev"; mount -o bind /run/udev "$T/run/udev"; fi
mkdir -p "$T/sys"; mount -t sysfs -o defaults,noatime sys "$T/sys"
mount -t efivarfs -o defaults,noatime efivarfs "$T/sys/firmware/efi/efivars"

# --- unpackfs ---------------------------------------------------------------------------
step "unpackfs: rsync of LiveOS/squashfs.img to /"
mkdir -p "$L/tmp/bko-squashfs"; mount --bind "$SQ" "$L/tmp/bko-squashfs"
t0=$(date +%s)
set +e
live rsync -aHAXSr '--filter=-x trusted.overlay.*' --exclude /proc/ --exclude /sys/ --exclude /dev/ \
    --exclude /run/ --exclude /run/udev/ --exclude /sys/firmware/efi/efivars/ \
    /tmp/bko-squashfs/ "$TL"
rc=$?
set -e
# 23: xattrs the ESP's FAT can't hold, which the installer lets pass.
[[ $rc -eq 0 || $rc -eq 23 ]] || die "rsync failed with $rc"
umount "$L/tmp/bko-squashfs"; rmdir "$L/tmp/bko-squashfs"
echo "copy took $(( $(date +%s) - t0 )) s (rsync $rc), $(du -sh -x "$T" | cut -f1) in /"
# Paths written below from outside the target (by this shell): each must
# resolve inside the target, its parent directories' links and its own
# followed as this shell would follow them.  Checked here and again after
# the post script and the packages module have run.
TR=$(realpath "$T")
WRITE_FILES="etc/fstab etc/crypttab etc/locale.conf etc/default/locale etc/timezone etc/hostname etc/hosts etc/sddm.conf
    etc/vconsole.conf etc/X11/xorg.conf.d/00-keyboard.conf etc/default/keyboard etc/default/grub etc/sudoers.d/10-installer
    etc/dracut.conf.d/calamares-luks.conf root/tester-password crypto_keyfile.bin var/lib/systemd/random-seed
    var/lib/urandom/random-seed var/log/Calamares.log var/log/Calamares-install.json
    root/.ssh/authorized_keys etc/ssh/sshd_config.d/10-backshot1.conf etc/ssh/ssh_host_ed25519_key etc/ssh/ssh_host_ed25519_key.pub"
WRITE_DIRS="etc etc/default etc/ssh etc/ssh/sshd_config.d root root/.ssh etc/X11/xorg.conf.d etc/dracut.conf.d etc/sudoers.d
    var/lib var/lib/dbus var/lib/systemd var/lib/urandom var/log boot boot/efi"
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
kvers=("$T"/usr/lib/modules/*/)
[[ ${#kvers[@]} -eq 1 && ${kvers[0]} == "$T/usr/lib/modules/$KVER/" ]] || die "the image's kernels in /usr/lib/modules aren't just $KVER"
[[ -s $T/boot/vmlinuz-$KVER ]] || die "the image's /boot has no vmlinuz-$KVER"
[[ -f $T/etc/default/grub ]] || die "the image has no /etc/default/grub (grubcfg would write its own)"
grep -q '^GRUB_CMDLINE_LINUX_DEFAULT=' "$T/etc/default/grub" || die "the image's /etc/default/grub has no GRUB_CMDLINE_LINUX_DEFAULT"
! grep -qE '^[[:space:]]*#?[[:space:]]*GRUB_(DISABLE_OS_PROBER|ENABLE_CRYPTODISK)=' "$T/etc/default/grub" ||
    die "the image's /etc/default/grub sets GRUB_DISABLE_OS_PROBER or GRUB_ENABLE_CRYPTODISK: not the file this script was written for"
grep -qx 'User=live' "$T/etc/sddm.conf" || die "the image's /etc/sddm.conf has no [Autologin] User=live for the displaymanager module to drop"
[[ $(readlink "$T/etc/resolv.conf") == /run/systemd/resolve/stub-resolv.conf ]] || die "the image's /etc/resolv.conf isn't the link to systemd-resolved's stub"
[[ -d $T/boot/efi/EFI/BOOT && -s $T/boot/efi/EFI/openmandriva/grub.efi ]] || die "unpackfs put no EFI/BOOT and EFI/openmandriva/grub.efi on the ESP (the image's /boot/efi)"
[[ -x $T/usr/bin/sddm && ! -e $T/usr/bin/lightdm && ! -e $T/usr/bin/gdm ]] || die "the image's display managers aren't sddm alone"
[[ -f $T/usr/share/wayland-sessions/$SESSION.desktop ]] || die "the image has no $SESSION.desktop session (the displaymanager module's)"

# --- machineid --------------------------------------------------------------------------
step "machineid, the time zone, the keyboard, the locale"
# The module's removals, then each entropy file anew (entropy-copy: the
# live session's /var/lib/systemd/random-seed, stood in for by fresh bytes
# of the image's own seed's size, mode 600 as QFile::copy keeps it; the live
# system has no /var/lib/urandom/random-seed, so a new one of the kernel's
# poolsize bytes, at least 512: urandom_pool_size), systemd-machine-id-setup
# on the live system, then the
# D-Bus link in the target.
seed_size=$(stat -c %s "$T/var/lib/systemd/random-seed" 2>/dev/null || echo 512)
rm -f "$T/var/lib/systemd/random-seed" "$T/var/lib/urandom/random-seed" "$T/var/lib/dbus/machine-id" "$T/etc/machine-id"
mkdir -p "$T/var/lib/systemd" "$T/var/lib/urandom"
(umask 077; head -c "$seed_size" /dev/urandom >"$T/var/lib/systemd/random-seed")
pool=$(urandom_pool_size /proc/sys/kernel/random/poolsize)
head -c "$pool" /dev/urandom >"$T/var/lib/urandom/random-seed"
live systemd-machine-id-setup --root="$TL" >/dev/null
[[ -s $T/etc/machine-id ]] || die "systemd-machine-id-setup made no /etc/machine-id"
mkdir -p "$T/var/lib/dbus"
in_root ln -sf /etc/machine-id /var/lib/dbus/machine-id

# --- locale (the time zone), keyboard, localecfg -----------------------------------------------
[[ -e $T/usr/share/zoneinfo/$TZONE ]] || die "the image has no zoneinfo for $TZONE"
in_root rm -f /etc/localtime
in_root ln -s "/usr/share/zoneinfo/$TZONE" /etc/localtime
echo "$TZONE" >"$T/etc/timezone"
# keyboard: the module's three writes, in its order: vconsole.conf (the
# image's own file; its KEYMAP line rewritten), the X.org file, then
# /etc/default/keyboard from its template (the image's unquoted file
# replaced).  The model is pc105, the keyboard page's default (the live
# session's pc105+inet isn't in its list).
vconsole_rewrite "$T/etc/vconsole.conf" us >"$W/vconsole.conf"
cat "$W/vconsole.conf" >"$T/etc/vconsole.conf"
mkdir -p "$T/etc/X11/xorg.conf.d"
x11_keyboard_text us >"$T/etc/X11/xorg.conf.d/00-keyboard.conf"
default_keyboard_text pc105 us >"$T/etc/default/keyboard"
# localecfg: no /etc/locale.gen on the live system, so no locale-gen; then
# /etc/locale.conf and, /etc/default being there, /etc/default/locale.
locale_conf_text "$LOCALE" >"$T/etc/locale.conf"
locale_conf_text "$LOCALE" >"$T/etc/default/locale"

# --- luksbootkeyfile, dracutlukscfg -------------------------------------------------------
step "luksbootkeyfile: /crypto_keyfile.bin in a second key slot; dracutlukscfg"
(umask 077; head -c "$KEYFILE_BYTES" /dev/urandom >"$T/crypto_keyfile.bin")
[[ $(stat -c %a.%s "$T/crypto_keyfile.bin") == 600.$KEYFILE_BYTES ]] || die "/crypto_keyfile.bin isn't mode 600, $KEYFILE_BYTES bytes"
in_root cryptsetup luksAddKey --key-file=- "$ROOTP" /crypto_keyfile.bin <"$KEY"
in_root cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin "$ROOTP" || die "/crypto_keyfile.bin doesn't open $ROOTP"
mkdir -p "$T/etc/dracut.conf.d"
dracut_luks_text >"$T/etc/dracut.conf.d/calamares-luks.conf"

# --- fstab ------------------------------------------------------------------------------
step "fstab, crypttab"
fstab_text "$ESP_UUID" "$MAP" "$ROOT_OPTS" "$ssd" >"$T/etc/fstab"
crypttab_text "$MAP" "$LUKS_UUID" >"$T/etc/crypttab"
sed 's/^/    /' "$T/etc/fstab" | grep -v '^    #'
sed 's/^/    /' "$T/etc/crypttab" | grep -v '^    #'

# --- users, removeuser ------------------------------------------------------------------
step "users: $USERNAME (root the same password, hashed apart), host name $HOST; removeuser $LIVE_USER"
# SetupSudoJob, SetupGroupsJob (plain groupadd for each missing group: none
# of the list's plain names is a system group, and users exists),
# CreateUserJob, SetPasswordJob for the user and for root, SetHostNameJob.
printf '%%wheel ALL=(ALL) ALL\n' >"$T/etc/sudoers.d/10-installer"
chmod 440 "$T/etc/sudoers.d/10-installer"
for g in $GROUPS_WANTED; do in_root getent group "$g" >/dev/null || in_root groupadd "$g"; done
in_root useradd -m -U -s /bin/bash -c "$USERNAME" "$USERNAME"
in_root usermod -aG "$(tr ' ' ',' <<<"$GROUPS_WANTED")" "$USERNAME"
in_root chown -R "$USERNAME:$USERNAME" "/home/$USERNAME"
umask 077
pw=$(head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20)
printf '%s\n' "$pw" >"$T/root/tester-password"
umask 022
chmod 600 "$T/root/tester-password"
for u in "$USERNAME" root; do
    h=$(printf '%s\n' "$pw" | live python3 -I -c "$HASH_PY") || die "the live system's libcrypt hashed no password"
    [[ $h == \$* ]] || die "the live system's libcrypt gave no hash"
    in_root usermod -p "$h" "$u"
done
unset pw h
echo "$HOST" >"$T/etc/hostname"
hosts_text "$HOST" >"$T/etc/hosts"
in_root userdel -f -r "$LIVE_USER" || echo "userdel $LIVE_USER failed (the installer warns and goes on)"

# --- displaymanager, networkcfg, hwclock, services-systemd ----------------------------------
step "displaymanager (sddm), networkcfg, hwclock"
live python3 -I -c "$SDDM_PY" "$TL/etc/sddm.conf" "$SESSION"
grep -E '^(\[Autologin\]|Session=|User=)' "$T/etc/sddm.conf" | sed 's/^/    /'
# networkcfg: the live session's NetworkManager connections (none in the
# image); its resolv.conf, the same link to systemd-resolved's stub, copied
# as a link.
mkdir -p "$T/etc/NetworkManager/system-connections"
for f in "$L"/etc/NetworkManager/system-connections/*; do if [[ -f $f ]]; then cp -p "$f" "$T/etc/NetworkManager/system-connections/"; fi; done
rm -f "$T/etc/resolv.conf"
ln -s "$(readlink "$L/etc/resolv.conf")" "$T/etc/resolv.conf"
in_root hwclock --systohc --utc 2>/dev/null || in_root hwclock --systohc --utc --directisa 2>/dev/null ||
    echo "hwclock: neither the RTC nor the ISA method worked (the installer goes on too)"
# services-systemd: services-systemd.conf has no units: list, so nothing.

# --- dracut -----------------------------------------------------------------------------
step "dracut -f --kver $KVER"
in_root dracut -f --kver "$KVER"
IMG=/boot/initrd-$KVER.img
[[ -s $T$IMG ]] || die "dracut made no $IMG"
initrd_list=$(initrd_read ls "$IMG") || die "the target's tools can't list $IMG"
grep -qE '(^|[[:space:]])crypto_keyfile\.bin$' <<<"$initrd_list" || die "the initramfs has no crypto_keyfile.bin (calamares-luks.conf)"
grep -qE '(^|[[:space:]])etc/crypttab$' <<<"$initrd_list" || die "the initramfs has no etc/crypttab (calamares-luks.conf)"
initrd_mods=$(initrd_read modules "$IMG") || die "the target's tools can't read $IMG's dracut modules"
grep -qx systemd <<<"$initrd_mods" || die "the initramfs has no systemd module"
ict=$(initrd_read cat "$IMG" etc/crypttab) || die "the target's tools can't read etc/crypttab from $IMG"
grep -qE "^$MAP +UUID=$LUKS_UUID +/crypto_keyfile\.bin +luks$" <<<"$ict" ||
    die "the initramfs's etc/crypttab doesn't open $MAP with the key file"
echo "initramfs: $IMG opens $MAP with /crypto_keyfile.bin ($(stat -c %a "$T$IMG"))"

# --- grubcfg ----------------------------------------------------------------------------
step "grubcfg, the boot loader"
plymouth=no; in_root sh -c 'which plymouth' >/dev/null 2>&1 && plymouth=yes
sdnaming=no; in_root sh -c 'which dracut' >/dev/null 2>&1 && sdnaming=yes
if in_root sh -c 'grep -q "^HOOKS.*systemd" /etc/mkinitcpio.conf' 2>/dev/null; then die "the target has a systemd mkinitcpio.conf: grubcfg would add a key file parameter"; fi
# shellcheck disable=SC2046
cmdline=$(grub_cmdline "$LUKS_UUID" "$MAP" "$plymouth" "$sdnaming" $(grub_default_params "$T/etc/default/grub"))
grub_default_rewrite "$T/etc/default/grub" "$cmdline" "$DISTRIBUTOR" yes >"$W/grub.default"
rm "$T/etc/default/grub"
cat "$W/grub.default" >"$T/etc/default/grub"
grep -E '^GRUB_(CMDLINE_LINUX_DEFAULT|DISTRIBUTOR|ENABLE_CRYPTODISK|SAVEDEFAULT)=' "$T/etc/default/grub" | sed 's/^/    /'

# --- bootloader -------------------------------------------------------------------------
in_root grub2-install --target=x86_64-efi --efi-directory=/boot/efi "--bootloader-id=$EFI_ID" --force
# installEFIFallback: EFI/<id>/grubx64.efi copied (shutil.copy2) to
# bootx64.efi in the ESP's EFI/boot directory, in whatever case it has
# (unpackfs copied the image's EFI/BOOT).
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
[[ -s $efi_dir/$EFI_ID/grubx64.efi ]] || die "grub2-install put no EFI/$EFI_ID/grubx64.efi on the ESP"
cp --preserve=mode,timestamps "$efi_dir/$EFI_ID/grubx64.efi" "$boot_dir/bootx64.efi"
# grub2-mkconfig, with os-prober kept from the rescue's disks (the
# environment's GRUB_DISABLE_OS_PROBER; /etc/default/grub doesn't set it).
in_root env GRUB_DISABLE_OS_PROBER=true grub2-mkconfig -o /boot/grub2/grub.cfg 2>/dev/null
nodash=${LUKS_UUID//-/}
grep -aqE "cryptomount -u ($nodash|$LUKS_UUID)" "$efi_dir/$EFI_ID/grubx64.efi" ||
    die "EFI/$EFI_ID/grubx64.efi (grub2-install's image) doesn't open the root's volume (cryptomount -u)"
partuuid=$(blkid -s PARTUUID -o value "$ESP")
in_root efibootmgr -v | grep -iF "\\EFI\\$EFI_ID\\grubx64.efi" | grep -qi "$partuuid" ||
    die "grub2-install made no NVRAM entry for EFI/$EFI_ID/grubx64.efi on $ESP ($partuuid)"
grep -q '^[[:space:]]*linux[[:space:]]' "$T/boot/grub2/grub.cfg" || die "/boot/grub2/grub.cfg boots no kernel"
grep -qE "^[[:space:]]*cryptomount -u ($nodash|$LUKS_UUID)" "$T/boot/grub2/grub.cfg" || die "/boot/grub2/grub.cfg has no cryptomount for the root's volume"
! grep -q '^[[:space:]]*menuentry .*(on /dev/' "$T/boot/grub2/grub.cfg" ||
    die "/boot/grub2/grub.cfg lists another disk's system (os-prober ran)"

# --- shellprocess, packages, preservefiles ---------------------------------------------
step "shellprocess (calamares-post-script), packages (try_remove), preservefiles"
set +e
timeout 600 chroot "$T" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin HOME=/root \
    LANG=C.UTF-8 /bin/sh -c /usr/sbin/calamares-post-script </dev/null >"$W/post-script.out" 2>&1
rc=$?
set -e
grep -E '^(Removing|Nothing|Cleaning|We are|Looks like|Warning|Error)' "$W/post-script.out" | sed 's/^/    /' || true
if [[ $rc -ne 0 ]]; then tail -n 40 "$W/post-script.out" >&2; die "calamares-post-script failed with $rc"; fi
for p in $TRY_REMOVE; do
    in_root dnf5 '--disablerepo=*' -C -y remove "$p" </dev/null >"$W/remove-$p.out" 2>&1 ||
        echo "try_remove $p failed (ignored, as the installer does)"
done
# preservefiles: the installer's log and its settings, root:wheel 644, here
# stand-ins (no Calamares ran).
printf '%s\n' "openmandriva-bootstrap.sh stood in for Calamares 3.4.3 on $(date -u +%FT%TZ); its log is the rescue's console" \
    >"$T/var/log/Calamares.log"
printf '{"bko": "stand-in written by openmandriva-bootstrap.sh for Calamares 3.4.3 preservefiles (config)"}\n' \
    >"$T/var/log/Calamares-install.json"
in_root chown root:wheel /var/log/Calamares.log /var/log/Calamares-install.json
chmod 644 "$T/var/log/Calamares.log" "$T/var/log/Calamares-install.json"
check_writes

# --- BackShot1's SSH ---------------------------------------------------------------------
step "SSH for BackShot1: root by key only, the fixed host key, avahi-daemon"
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -d -m 755 "$T/etc/ssh/sshd_config.d"
printf '# BackShot1: root by key only (openmandriva-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
    >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_root ssh-keygen -A >/dev/null
in_root systemctl is-enabled -q sshd.socket || die "the target's sshd.socket isn't enabled (the image's is)"
in_root systemctl enable avahi-daemon.service >/dev/null 2>&1 || die "can't enable avahi-daemon.service"

step "checks"
cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" &&
    cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
[[ $(stat -c %a.%s "$T/crypto_keyfile.bin") == 600.$KEYFILE_BYTES ]] || die "/crypto_keyfile.bin isn't mode 600, $KEYFILE_BYTES bytes"
# The passphrase in no file of the new system's /etc, /root, /boot or
# /var/log (read by grep from the key file: never a command line).
leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" "$T/var/log" 2>/dev/null || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"
left=$(in_root rpm -q calamares distro-release-installer squashfs-tools kpat 2>/dev/null | grep -v 'is not installed' || true)
[[ -z $left ]] || die "the installer's packages are still installed: $(paste -sd ' ' - <<<"$left")"
[[ ! -e $T/etc/ssh/sshd_config.d/50-live-iso.conf && ! -e $T/home/$LIVE_USER ]] ||
    die "the live session's sshd file or home is still there (the post script, removeuser)"
! in_root getent passwd "$LIVE_USER" >/dev/null || die "the live user $LIVE_USER is still there"
grep -qx "Session=$SESSION" "$T/etc/sddm.conf" && grep -qx "DefaultSession=$SESSION" "$T/etc/sddm.conf" &&
    ! grep -q '^User=' "$T/etc/sddm.conf" || die "/etc/sddm.conf isn't [Autologin] Session=$SESSION with DefaultSession=$SESSION and no User"

step "facts"
lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL,PARTTYPE "$DISK"
live cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID|Hash spec|MK bits):|^Key Slot [0-7]: ENABLED' | sort -u
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS -R "$T" | grep -vE " (proc|sysfs|tmpfs|efivarfs|devtmpfs|devpts) " | sed "s|^$T|/|; s|^//|/|"
grep -E '^GRUB_(DISTRIBUTOR|CMDLINE_LINUX_DEFAULT|CMDLINE_LINUX|ENABLE_CRYPTODISK|SAVEDEFAULT)=' "$T/etc/default/grub"
grep -m 3 -E '^\s*(cryptomount|linux|initrd)\s' "$T/boot/grub2/grub.cfg"
find "$T/boot/efi" -type f | sed "s|^$T||" | sort
in_root efibootmgr -v | grep -Ev '^ +(dp|data):' || true
echo "default target: $(in_root systemctl get-default 2>&1 || true)"
for u in sshd.socket sshd.service avahi-daemon.service avahi-daemon.socket NetworkManager.service sddm.service \
    calamares-locale.service vboxadd.service spice-vdagentd.service; do
    echo "$u: $(in_root systemctl is-enabled "$u" 2>&1 || true)"
done
in_root id "$USERNAME"
for u in "$USERNAME" root; do echo "$u's hash: $(in_root getent shadow "$u" | cut -d: -f2 | cut -c 1-4)..."; done
ls -l "$T/crypto_keyfile.bin" "$T/root/tester-password" "$T$IMG"
# grub2-efi (the image's EFI/openmandriva/grub.efi) goes with calamares, its
# only dependent, as an unused dependency: expected "not installed".
in_root rpm -q spice-vdagent virtualbox-guest-additions console-setup grub2-efi 2>&1 || true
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
echo BKO-OPENMANDRIVA-INSTALL-OK
