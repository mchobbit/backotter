#!/bin/bash
# Install KaOS 2026.11 on a real machine from another running Linux (the
# BackOtter rescue stick), the way KaOS's own installer, its Calamares fork,
# does "Erase disk" with "Encrypt system" and every other choice left at its
# default, for BackShot1 (docs/design/kaos.md).  The installer's exec
# sequence is replayed step by step from its settings and module code (read
# again from the ISO here, and the run stops where they differ from what
# this script knows), and the tools it runs on the live system (sfdisk,
# mkfs, cryptsetup, rsync, sgdisk, efibootmgr) are the live system's own: the
# ISO's root-image.sqfs with its other layers (10-overlay.sqfs) stacked on
# it under a tmpfs, as dracut-live's kaos-layers does, chrooted into.  As
# root, on the rescue:
#
#   kaos-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       KaOS-2026.11-x86_64.iso, its signature already checked (gpg,
#             KaOS.asc, on the build hosts); its sha256 is checked here
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the volume's passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at the
#             installer's "Encrypt system" and at each boot)
#
# The disk, as the partition module's doAutopartition makes it with KaOS's
# partition.conf (UEFI, GPT, no partitionLayout, so the default one):
#   p1  at 2 MiB, 512 MiB (efi.recommendedSize), FAT32 (mkfs.fat -F32 -I), GPT
#       name KaOS (efi.label), mounted at /boot (efi.mountPoint): the kernel,
#       both initramfs images and Limine live on the ESP
#   p2  the rest, no GPT name: LUKS1 (luksGeneration luks1; kpmcore's
#       luksFormat -s 512 --batch-mode --force-password --type luks1),
#       opened as luks-<LUKS UUID>, holding XFS (defaultFileSystemType;
#       mkfs.xfs -f), /.  No swap (initialSwapChoice none).
# Mount options are mount.conf's: the ESP's "efi" entry (defaults,umask=0077),
# / the "default" one (defaults); no ssdOptions.  /etc/fstab gets /tmp on a
# tmpfs when the root's disk is an SSD (fstab.conf's tmpOptions.ssd).
# crypttab: luks-<UUID> UUID=<UUID> none, no options (/boot is not
# encrypted: the fstab module drops crypttabOptions); luksbootkeyfile makes no
# /crypto_keyfile.bin; dracutlukscfg's calamares-luks.conf has dracut
# install /etc/crypttab.  The dracut module runs dracut -f --hostonly
# --no-hostonly-cmdline /boot/initramfs-linux.img --no-early-microcode
# --zstd; package_removal's pacman -R of init-live and dracut-live then fires
# linux's 99-linux.hook, whose dracut-install builds /boot/initramfs-linux.img
# and /boot/initramfs-linux-fallback.img again.  The limine module (bootchoice's
# default) runs sgdisk --typecode=1:EF00, efibootmgr --create (label "KaOS with
# Limine Bootloader", loader \limine\BOOTX64.EFI: no EFI/BOOT fallback) and
# writes /boot/limine/limine.conf, its kernel command line "quiet
# cryptdevice=UUID=<U>:luks-<U> root=/dev/mapper/luks-<U>
# resume=/dev/mapper/luks-<U> rw" (cryptdevice= is mkinitcpio's and nothing
# reads it).  That system does not boot: dracut without its systemd module
# starts cryptroot-ask only from rd.luks.uuid= (or rd.auto), --no-hostonly-
# cmdline keeps rd.luks.uuid out of both images and limine.conf has none, so
# no passphrase is asked and dracut gives up after rd.retry ("Could not boot",
# docs/design/kaos.md "The stock install does not unlock").
#
# The one deviation from the installer in the installed system (the user's
# decision, 2026-12-12, docs/design/kaos.md "The stock install does not
# unlock"): limine.conf's two entries (normal and fallback) get
# " rd.luks.uuid=luks-<U>" after the installer's "rw", so that dracut's crypt
# module queues cryptroot-ask and asks for the passphrase (proved to boot on
# rehearsal 5's disk).  Everything else on the line is the installer's.
#
# An installer-made system otherwise: unlocked at boot by the passphrase
# typed at dracut's prompt, no key file, nothing of BackShot1's in its
# unlock.  The
# user "tester" (usersq.conf's defaultGroups, groups it lacks made by
# groupadd), its password and root's (setRootPassword true, not reused) random,
# in /root/tester-password and /root/root-password (mode 600, printed
# nowhere); the locale en_US.UTF-8, the time zone Europe/Paris, the US
# keyboard.  Then, for BackShot1 only: root by key only, the fixed host key,
# and under dinit sshd, avahi-daemon and (if the image doesn't already)
# NetworkManager in /etc/dinit.d/boot.d (HOSTNAME.local).  Everything is in
# the image: no network is needed.  The passphrase is read only by
# cryptsetup, from KEYS_DIR on its stdin: never printed, logged, copied or
# put on a command line, and checked to be in no file of the new system.
# Prints BKO-KAOS-INSTALL-OK.
#
# Unknown until the ISO is read, so checked here, the run stopping with the
# reason rather than guessing, and all of it that the ISO alone can answer
# before the disk is erased: that root-image.sqfs has one kernel (in
# /lib/modules: KaOS isn't usr-merged; /usr/lib/modules is also looked in)
# and /boot/limine/BOOTX64.EFI (the loader efibootmgr names; the limine
# package installs it in /usr/share/limine); that the pacman hook's
# dracut-install builds for that kernel and makes
# initramfs-linux-fallback.img (Limine's second entry); that /sbin/init is
# dinit, with services for sshd, avahi-daemon and NetworkManager; that its
# kernel has the drivers of the disk and of each connected network
# interface; that the
# limine module writes the limine.conf this script knows; dracut's hostonly
# settings (printed); which layers besides root-image the ISO has
# (10-overlay.sqfs: the live /etc/skel userkf5 copies from); kpmcore's
# luksFormat arguments.  After the install: that the images hold crypt,
# cryptsetup, the installer's crypttab and the root disk's drivers.
#
# Where this is not the installer: dracut runs with --kver (the running
# kernel here is the stick's, the installer's was the target's); the live
# session's own state is stood in for where each module reads it
# (hardware-detection's /var/log/used_gfx by the stick's loaded DRM drivers,
# Xorg.0.log as naming no wacom, the live resolv.conf by the stick's, the
# ISO's label for userkf5's blkid, the session log by a note); passwords are
# hashed by chpasswd (yescrypt, as libxcrypt's crypt_gensalt default) rather
# than usermod -p; limine.conf has rd.luks.uuid= (above), is checked to the
# byte before the erase (on a made-up UUID) and after, and is written before
# the NVRAM entry, and before
# it is made the firmware entries labelled "KaOS with Limine Bootloader" or
# naming one of the erased disk's old partitions are deleted (a test machine
# is reinstalled again and again; NVRAM is small).

set -euo pipefail
USAGE="usage: kaos-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_NAME=KaOS-2026.11-x86_64.iso
ISO_SHA256=4d55b45c585e83e701be5ba2df0d7dfb0c501f62c4f46d07810497c8a6006757
# The installer's layout (partition.conf's efi section, doAutopartition's
# 2 MiB gap before the ESP on UEFI).
ESP_START_MIB=2
ESP_MIB=512
ESP_NAME=KaOS
GUID_ESP=C12A7328-F81F-11D2-BA4B-00A0C93EC93B
GUID_LINUX=0FC63DAF-8483-4772-8E79-3D69D8477DE4
# kpmcore's luks (LUKS1) class, as read for this script (unverified on the
# ISO's libkpmcore: checked below by its strings).
LUKS_FORMAT="-s 512 --batch-mode --force-password --type luks1"
# settings.conf's exec sequence (KaOS/calamares eae8e6e).
EXEC_SEQUENCE="partition zfs mount unpackfs machineid localeq keyboard localecfg luksbootkeyfile luksopenswaphookcfg dracutlukscfg fstab zfshostid dracut usersq networkcfg grubconf userkf5 driver_cleanup nonfree_drivers package_removal limine refind grub umount"
UNPACK_SOURCE=/run/initramfs/live/kdeos/x86_64/root-image.sqfs
INITRAMFS=/boot/initramfs-linux.img
FALLBACK=/boot/initramfs-linux-fallback.img
LIMINE_LABEL="KaOS with Limine Bootloader"
LIMINE_LOADER=/limine/BOOTX64.EFI
DEFAULT_GROUPS="users lp video network storage wheel audio lpadmin seat"
# What a person picks in the installer's pages (packagechooser's defaults:
# Limine, Calligra, the nonfree licence declined).
TZONE=Europe/Paris
LOCALE=en_US.UTF-8
KEYMAP=us
XKB_MODEL=pc105
USERNAME=tester
W=/run/bko-kaos
umask 022    # the installer's: the files written below get its modes

die() { echo "kaos-bootstrap: $*" >&2; exit 1; }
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

# layout_sfdisk SECTOR_BYTES: the partition table, as sfdisk input: the ESP
# named KaOS, then the root's partition to the end, unnamed.
layout_sfdisk() {
    local mib=$((1048576 / $1)) s1 s2
    s1=$((ESP_START_MIB * mib))
    s2=$((s1 + ESP_MIB * mib))
    echo "label: gpt"
    echo "start=$s1, size=$((ESP_MIB * mib)), type=$GUID_ESP, name=\"$ESP_NAME\""
    echo "start=$s2, type=$GUID_LINUX"
}

# fstab_module_disk PARTITION: the fstab module's disk_name_for_partition
# (NVMe and MMC right).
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
# mount_options FS: mount.conf's mountOptions (no ssdOptions or hddOptions
# keys outside comments): the ESP is "efi"; anything without an entry (xfs, vfat
# elsewhere) takes "default".
mount_options() {
    case $1 in
        efi) echo defaults,umask=0077 ;;
        btrfs) echo defaults,compress=zstd:1 ;;
        btrfs_swap) echo defaults,noatime ;;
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

# fstab_text ESP_UUID MAPPER ESP_OPTS ROOT_OPTS ROOT_SSD: /etc/fstab: the
# partitions in disk order (the ESP at /boot, check 2; the root's XFS,
# check 1), then /tmp on a tmpfs when the root's disk is an SSD.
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
    fstab_line "UUID=$1" /boot vfat "$3" 2
    fstab_line "/dev/mapper/$2" / xfs "$4" 1
    if [[ $5 == yes ]]; then fstab_line tmpfs /tmp tmpfs defaults,noatime,mode=1777 0; fi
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

# dracutlukscfg_text: dracutlukscfg's /etc/dracut.conf.d/calamares-luks.conf
# with an unencrypted /boot and no encrypted swap.
dracutlukscfg_text() {
    printf '%s\n' "# Configuration file automatically written by the Calamares system installer" \
        "# (This file is written once at install time and should be safe to edit.)" \
        "# Enables support for LUKS full disk encryption with single sign on from GRUB." \
        "" \
        "# force installing /etc/crypttab even if hostonly=\"no\"" \
        "install_items+=\" /etc/crypttab \""
}

# limine_cmdline LUKS_UUID MAPPER: the limine module's kernel_cmdline for an
# encrypted root, no swap, not btrfs or ZFS (create_conf adds " rw").
limine_cmdline() {
    printf 'quiet cryptdevice=UUID=%s:%s root=/dev/mapper/%s resume=/dev/mapper/%s\n' "$1" "$2" "$2" "$2"
}

# limine_disk_part ESP_DEVICE: "DISK PART" as the limine module takes them
# from the /boot partition's device: PART its last character, DISK the rest
# but that character (two for /dev/nvme*).
limine_disk_part() {
    local d=$1 p disk
    p=${d: -1}
    disk=${d%?}
    case $d in /dev/nvme*) disk=${d%??} ;; esac
    printf '%s %s\n' "$disk" "$p"
}

# limine_conf_text CMDLINE [EXTRA]: the limine module's limine.conf
# (create_conf's lines in KaOS/calamares eae8e6e), for CMDLINE
# (limine_cmdline's); EXTRA, if given, after each entry's "rw".
limine_conf_text() {
    printf '%s\n' "timeout 10" "default_entry: 1" "interface_branding_colour: c6a0f6" "interface_help_colour: c6a0f6" \
        "interface_help_colour_bright: c6a0f6" "remember_last_entry: yes" "term_background: CC000000" \
        "term_foreground: FFFFFF" "term_margin: 100" "wallpaper: boot():/limine/wallpaper.jpg" "" \
        "/KaOS 2026.11" "    comment: KaOS GNU/Linux, with Linux kernel" "    protocol: linux" \
        "    kernel_path: boot():/vmlinuz-linux" "    module_path: boot():/initramfs-linux.img" \
        "    kernel_cmdline: $1 rw${2:+ $2}" "" \
        "/KaOS 2026.11 Fallback" "    comment: KaOS GNU/Linux, with Linux kernel, fallback" "    protocol: linux" \
        "    kernel_path: boot():/vmlinuz-linux" "    module_path: boot():/initramfs-linux-fallback.img" \
        "    kernel_cmdline: $1 rw${2:+ $2}"
}

# limine_rd_luks FILE LUKS_UUID: not the installer's (the user's decision,
# 2026-12-12; the header): " rd.luks.uuid=luks-LUKS_UUID" added, in place, to
# the end of each "    kernel_cmdline: " line of the limine.conf FILE that
# lacks it.  There must be two such lines (the normal and the fallback
# entry), each naming root=/dev/mapper/luks-LUKS_UUID and each either ending
# in the installer's " rw" or carrying the token already (run again, it
# changes nothing); otherwise FILE is left as it was and the run stops.
limine_rd_luks() {
    local f=$1 err
    err=$(awk -v tok="rd.luks.uuid=luks-$2" -v root="root=/dev/mapper/luks-$2" '
        /^    kernel_cmdline: / {
            n++
            if (!index($0 " ", " " root " ")) { bad = bad "; entry " n " has no " root }
            else if (index($0 " ", " " tok " ")) { }
            else if ($0 ~ / rw$/) { $0 = $0 " " tok }
            else { bad = bad "; entry " n " does not end in \" rw\"" }
        }
        { print }
        END {
            if (n != 2) bad = bad "; " n + 0 " kernel_cmdline lines, not 2 (normal and fallback)"
            if (bad != "") { print substr(bad, 3) >"/dev/stderr"; exit 1 }
        }' "$f" 2>&1 >"$f.rd-luks") || { rm -f "$f.rd-luks"; die "can't add rd.luks.uuid= to $f: $err"; }
    mv -f "$f.rd-luks" "$f"
}

# limine_conf_py MODULE CMDLINE PYTHON...: the limine.conf MODULE (the ISO's
# limine/main.py) writes for CMDLINE, by evaluating create_conf's "lines"
# list from its syntax tree: each element a string, or a string's .format()
# of the one joined command line.  Anything else stops it.
limine_conf_py() {
    local m=$1 c=$2
    shift 2
    "$@" - "$m" "$c" <<'PY'
import ast, sys
tree = ast.parse(open(sys.argv[1]).read())
fns = [n for n in ast.walk(tree) if isinstance(n, ast.FunctionDef) and n.name == "create_conf"]
if len(fns) != 1:
    sys.exit("limine module: not one create_conf")
assigns = [n for n in ast.walk(fns[0]) if isinstance(n, ast.Assign)
           and any(isinstance(t, ast.Name) and t.id == "lines" for t in n.targets)]
if len(assigns) != 1 or not isinstance(assigns[0].value, ast.List):
    sys.exit("limine module: create_conf has not one lines = [...]")
out = []
for e in assigns[0].value.elts:
    if isinstance(e, ast.Constant) and isinstance(e.value, str):
        out.append(e.value)
    elif (isinstance(e, ast.Call) and isinstance(e.func, ast.Attribute) and e.func.attr == "format"
          and isinstance(e.func.value, ast.Constant) and isinstance(e.func.value.value, str)
          and len(e.args) == 1 and not e.keywords):
        out.append(e.func.value.value.format(sys.argv[2]))
    else:
        sys.exit("limine module: a line of create_conf's this can't evaluate: " + ast.dump(e))
sys.stdout.write("".join(out))
PY
}

# userkf5_py MODULE PYTHON...: the ISO's userkf5/main.py's common_dirs (one
# "dir DIR" line each) and distro_settings ("file FILE DIR" each), from its
# syntax tree.
userkf5_py() {
    local m=$1
    shift
    "$@" - "$m" <<'PY'
import ast, sys
tree = ast.parse(open(sys.argv[1]).read())
found = {}
for n in ast.walk(tree):
    if isinstance(n, ast.Assign) and len(n.targets) == 1 and isinstance(n.targets[0], ast.Name):
        if n.targets[0].id in ("common_dirs", "distro_settings"):
            found[n.targets[0].id] = ast.literal_eval(n.value)
if set(found) != {"common_dirs", "distro_settings"}:
    sys.exit("userkf5 module: no common_dirs or distro_settings")
for d in found["common_dirs"]:
    print("dir", d)
for f, d in found["distro_settings"]:
    print("file", f, d if d else ".")
PY
}

# settings_exec SETTINGS_CONF: the exec steps of settings.conf's sequence,
# one a line.
settings_exec() {
    awk '/^- exec:/ { e = 1; next }
         e && /^[^ \t#]/ { e = 0 }
         e && /^[ \t]+- / { s = $0; sub(/^[ \t]+- [ \t]*/, "", s); sub(/[ \t]*#.*$/, "", s); print s }' "$1"
}

# yaml_get FILE SECTION KEY: KEY's scalar, top-level (SECTION empty) or in
# the top-level map SECTION; its quotes and a trailing comment dropped.
# Fails if there is none.
yaml_get() {
    awk -v sec="$2" -v key="$3" '
        function out(v) { sub(/[ \t]+#.*$/, "", v); sub(/[ \t]+$/, "", v); gsub(/^["\047]|["\047]$/, "", v); print v; found = 1; exit }
        /^[ \t]*(#|$)/ { next }
        /^[^ \t]/ { insec = (sec != "" && $0 ~ "^" sec ":[ \t]*$") }
        sec == "" && $0 ~ "^" key ":" { v = $0; sub("^" key ":[ \t]*", "", v); out(v) }
        sec != "" && insec && $0 ~ "^[ \t]+" key ":" { v = $0; sub("^[ \t]+" key ":[ \t]*", "", v); out(v) }
        END { exit !found }' "$1"
}

# yaml_list FILE KEY: the items of the top-level list KEY, one a line.
yaml_list() {
    awk -v key="$2" '/^[ \t]*#/ { next }
        /^[^ \t]/ { inl = ($0 ~ "^" key ":[ \t]*$"); next }
        inl && /^[ \t]+- / { v = $0; sub(/^[ \t]+- [ \t]*/, "", v); sub(/[ \t]+#.*$/, "", v); gsub(/^["\047]|["\047]$/, "", v); print v }' "$1"
}

# yaml_mentions FILE ERE: true when ERE matches a line of FILE's YAML
# outside its comments (a comment line, or a trailing " #..."): the stock
# configs explain unused keys in comments.
yaml_mentions() {
    awk -v re="$2" '/^[ \t]*#/ { next } { sub(/[ \t]+#.*$/, "") } $0 ~ re { f = 1 } END { exit !f }' "$1"
}

# mount_conf_options MOUNT_CONF: "FILESYSTEM OPTIONS" for each of
# mountOptions' entries, OPTIONS comma-joined.
mount_conf_options() {
    awk '/^[ \t]*#/ { next }
         { sub(/[ \t]+#.*$/, "") }
         /^[^ \t]/ { inm = ($0 ~ /^mountOptions:/); next }
         inm && /filesystem:/ { fs = $0; sub(/.*filesystem:[ \t]*/, "", fs); gsub(/["\047 \t]/, "", fs) }
         inm && /^[ \t]+(- )?options:/ { o = $0; sub(/.*options:[ \t]*/, "", o); gsub(/[][ \t"\047]/, "", o); print fs, o }' "$1"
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

# vconsole_rewrite FILE KEYMAP: FILE as the keyboard module's
# writeVConsoleData leaves it: each line kept, a KEYMAP= one replaced, and
# KEYMAP=KEYMAP added at the end if there was none (FILE may be missing).
vconsole_rewrite() {
    { [[ ! -e $1 ]] || cat "$1"; } | awk -v k="$2" '
        { l = $0; sub(/^[ \t]+/, "", l) }
        l ~ /^KEYMAP=/ { print "KEYMAP=" k; f = 1; next }
        { print }
        END { if (!f) print "KEYMAP=" k }'
}

# x11_keyboard_text LAYOUT VARIANT, default_keyboard_text MODEL LAYOUT
# VARIANT: the keyboard module's 00-keyboard.conf and /etc/default/keyboard
# (no additional layout).
x11_keyboard_text() {
    printf '%s\n' "# Read and parsed by systemd-localed. It's probably wise not to edit this file" "# manually too freely." \
        'Section "InputClass"' '        Identifier "system-keyboard"' '        MatchIsKeyboard "on"' \
        "        Option \"XkbLayout\" \"$1\"" "        Option \"XkbVariant\" \"$2\"" "EndSection"
}
default_keyboard_text() {
    printf '%s\n' "# KEYBOARD CONFIGURATION FILE" "" "# Consult the keyboard(5) manual page." "" \
        "XKBMODEL=\"$1\"" "XKBLAYOUT=\"$2\"" "XKBVARIANT=\"$3\"" 'BACKSPACE="guess"'
}

# hosts_text HOSTNAME: the users module's /etc/hosts.
hosts_text() {
    printf '# Standard host addresses\n127.0.0.1  localhost\n::1        localhost ip6-localhost ip6-loopback\nff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n'
    printf '# This host address\n127.0.1.1  %s\n' "$1"
}

# used_gfx_removals USED_GFX: the xf86-video packages driver_cleanup removes
# when /var/log/used_gfx holds USED_GFX (its substring tests, in its order).
used_gfx_removals() {
    case $1 in *i915*) ;; *) echo xf86-video-intel ;; esac
    case $1 in *nouveau*) ;; *) echo xf86-video-nouveau ;; esac
    case $1 in *amdgpu*) ;; *) echo xf86-video-amdgpu ;; esac
    case $1 in *ati*|*radeon*) ;; *) echo xf86-video-ati ;; esac
    case $1 in *vmware*|*vmwgfx*) ;; *) echo xf86-video-vmware ;; esac
}

# disk_modules SYS_DEVICE [own]: the kernel modules bound to SYS_DEVICE (a
# /sys/block/DISK/device, resolved) and each device above it: what a
# hostonly initramfs needs to see the disk.  "own": no further up than the
# first PCI device, the disk's controller (above it are bridges).
disk_modules() {
    local p
    p=$(cd -P "$1" && pwd)
    while [[ $p == /*/* ]]; do
        if [[ -e $p/driver/module ]]; then basename "$(cd -P "$p/driver/module" && pwd)"; fi
        if [[ ${2:-} == own && $(readlink "$p/subsystem" 2>/dev/null) == */pci ]]; then break; fi
        p=${p%/*}
    done
}

# image_kernels ROOT: "MODDIR KVER" for each kernel ROOT has (a
# MODDIR/KVER/kernel directory), MODDIR the first of lib/modules (KaOS's:
# not usr-merged, linux's modules_install) and usr/lib/modules that holds one.
image_kernels() {
    local m d found
    for m in lib/modules usr/lib/modules; do
        found=""
        for d in "$1/$m"/*/; do
            [[ -d ${d}kernel ]] || continue
            d=${d%/}
            echo "$m ${d##*/}"
            found=1
        done
        [[ -z $found ]] || return 0
    done
    return 0
}

# builtin_module MODULES_BUILTIN NAME: true when the kernel has NAME built
# in (its modules.builtin, - and _ alike).
builtin_module() {
    local re=${2//[-_]/[-_]}
    grep -qE "(^|/)$re\.ko$" "$1"
}

# has_module DIR NAME: true when the kernel whose modules directory is DIR
# has NAME, built in or as a .ko (any compression, - and _ alike).
has_module() {
    local g=${2//[-_]/[-_]}
    [[ -f $1/modules.builtin ]] || die "no $1/modules.builtin"
    builtin_module "$1/modules.builtin" "$2" && return 0
    [[ -n $(find "$1/" \( -name "$g.ko" -o -name "$g.ko.*" \) -print -quit) ]]
}

# disk_need SYS_DEVICE DIR: the disk's modules (disk_modules) that the
# kernel of DIR has under that name.  The names come from the stick's kernel,
# and some built-in drivers have neither a .ko nor a modules.builtin line
# (pcieport, a PCIe root port's: module pcieportdrv): those are dropped, and
# said on stderr.  The disk's own driver and its controller's never are.
disk_need() {
    local all own m need=""
    all=$(disk_modules "$1" | sort -u)
    own=$(disk_modules "$1" own)
    for m in $all; do
        if has_module "$2" "$m"; then
            need+="$m "
        elif grep -qxF -- "$m" <<<"$own"; then
            die "the kernel of $2 has no $m, the disk's own driver: the installed system could not read its disk"
        else
            echo "disk driver $m: its kernel has no module of that name, so the images aren't asked for it" >&2
        fi
    done
    [[ -n $need ]] || die "no driver is known for the disk ($1) that the kernel of $2 has"
    # shellcheck disable=SC2086  # need's words
    printf '%s\n' $need
}

# net_modules SYS_NET: "INTERFACE MODULE" for each interface that has a
# device and a carrier ("-": a driver that names no module).
net_modules() {
    local d m
    for d in "$1"/*; do
        [[ -e $d/device && $(cat "$d/carrier" 2>/dev/null) == 1 ]] || continue
        m=-
        if [[ -e $d/device/driver/module ]]; then m=$(basename "$(cd -P "$d/device/driver/module" && pwd)"); fi
        echo "${d##*/} $m"
    done
}

# net_check SYS_NET DIR: stop unless the kernel of DIR has the driver of
# every interface net_modules lists.
net_check() {
    local list i m
    list=$(net_modules "$1")
    [[ -n $list ]] || { echo "network: no interface has a carrier, so no driver was checked"; return 0; }
    while read -r i m; do
        if [[ $m == - ]]; then
            echo "network: $i's driver names no module: not checked"
        elif has_module "$2" "$m"; then
            echo "network: $i's driver $m is in the installed system's kernel"
        else
            die "the kernel of $2 has no $m, the driver of $i, which is connected: the installed system could never be reached over SSH through it"
        fi
    done <<<"$list"
}

# initramfs_lacks LIST MODS CRYPTTAB MAP UUID MODULES_BUILTIN MODULE...: what
# a boot of the LUKS root MAP (UUID) needs that an image lacks, one per line,
# nothing when it has it all.  LIST is `lsinitrd IMG` (cpio -tv's lines: the
# mode, owner, size and date first, the path, with no leading /, last), MODS
# `lsinitrd -m IMG`, CRYPTTAB `lsinitrd -f etc/crypttab IMG`.  The
# host-only image's crypttab is dracut's: 70crypt keeps the host's LUKS
# entries and writes UUID= as /dev/disk/by-uuid/; the --no-hostonly one
# keeps the installer's file.  Modules built in (MODULES_BUILTIN) need no .ko.
initramfs_lacks() {
    local list=$1 mods=$2 itab=$3 map=$4 uuid=$5 builtin=$6 m re
    shift 6
    grep -qx crypt <<<"$mods" || echo "dracut's crypt module"
    grep -qE '(^|[[:space:]])/?usr/s?bin/cryptsetup$' <<<"$list" || echo cryptsetup
    grep -qE "^${map}[[:space:]]+(UUID=|/dev/disk/by-uuid/)${uuid}[[:space:]]+none([[:space:]]|\$)" <<<"$itab" ||
        echo "the installer's crypttab entry"
    for m in "$@"; do
        builtin_module "$builtin" "$m" && continue
        re=${m//_/[-_]}
        grep -qE "/$re\.ko(\.[a-z]+)?$" <<<"$list" || echo "$m.ko"
    done
    return 0
}

# dinit_service ROOT NAME...: the first NAME ROOT has a dinit service for.
dinit_service() {
    local r=$1 n
    shift
    for n in "$@"; do [[ -f $r/etc/dinit.d/$n || -f $r/usr/lib/dinit.d/$n ]] && { echo "$n"; return 0; }; done
    return 1
}

# sshd_option KEYWORD <SSHD_T: the value(s) `sshd -T` prints for KEYWORD,
# one a line, lower-cased.  The keyword is matched in any case: KaOS's
# OpenSSH 10.6p2 prints it as sshd_config spells it ("PermitRootLogin
# prohibit-password"), where older ones print it lower-cased.  A CR is
# dropped; a line that isn't KEYWORD VALUE (a warning, by 2>&1) matches no
# keyword.
sshd_option() {
    awk -v k="$1" '{ sub(/\r$/, "") } tolower($1) == tolower(k) && NF > 1 { sub(/^[^ \t]+[ \t]+/, ""); print tolower($0) }'
}

# inside ROOT PATH...: stop unless each ROOT/PATH, every link on the way
# followed (absolute ones against this system's /), stays under ROOT: the
# files written into the target from out here.
inside() {
    local r f p
    r=$(realpath -e "$1") || die "no $1"
    shift
    for f in "$@"; do
        p=$(realpath -m "$r/$f") || die "can't resolve the target's /$f"
        [[ $p == "$r"/* ]] || die "the image's /$f leads out of the target, to $p"
    done
}

# stale_entries LABEL PARTUUID...: from efibootmgr -v on stdin,
# "NUM<tab>LABEL" for each Boot#### labelled exactly LABEL or naming one of
# the PARTUUIDs (any case).
stale_entries() {
    local want=$1
    shift
    awk -v want="$want" -v uu="$(printf '%s ' "$@" | tr 'A-F' 'a-f')" '
        BEGIN { n = split(uu, u, " ") }
        /^Boot[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f]/ {
            num = substr($1, 5, 4); line = $0
            sub(/^Boot[0-9A-Fa-f]+\*? ?/, "", line)
            t = index(line, "\t"); lbl = t ? substr(line, 1, t - 1) : line
            del = (lbl == want || index(line, want " HD(") == 1)
            low = tolower(line)
            for (i = 1; i <= n; i++) if (index(low, u[i])) del = 1
            if (del) printf "%s\t%s\n", num, lbl
        }'
}

# still_mounted DEV...: the mount points, in any process's mount namespace,
# of the block devices DEV (by MAJ:MIN in /proc/*/mountinfo).
still_mounted() {
    local d mm
    for d in "$@"; do
        [[ -b $d ]] || continue
        mm=$(lsblk -dnro MAJ:MIN "$d" 2>/dev/null | tr -d ' ')
        [[ -n $mm ]] || continue
        cat /proc/[0-9]*/mountinfo 2>/dev/null | awk -v m="$mm" '$3 == m { print $5 }'
    done | sort -u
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
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot losetup cryptsetup find cmp od realpath; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true

step "checking $(basename "$ISO")"
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256 ($ISO_NAME)"
ISO_LABEL=$(blkid -p -s LABEL -o value "$ISO" 2>/dev/null || blkid -s LABEL -o value "$ISO" 2>/dev/null || true)
[[ $ISO_LABEL =~ ^KAOS_[0-9]{8}$ ]] || die "$ISO's label is \"$ISO_LABEL\", not KAOS_YYYYMMDD (userkf5 writes it to /etc/KaOS-release)"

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
ESP=$(part 1) ROOTP=$(part 2)

# --- The live system: root-image.sqfs and its layers under a tmpfs, chrooted into ------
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
    local left
    set +e
    teardown
    if [[ -n $MAP && -e /dev/mapper/$MAP ]]; then
        left=$(still_mounted "/dev/mapper/$MAP")
        if [[ -n $left ]]; then
            echo "kaos-bootstrap: /dev/mapper/$MAP is still mounted ($(paste -sd ' ' - <<<"$left")): LUKS $MAP left open" >&2
        else
            cryptsetup close "$MAP" || echo "kaos-bootstrap: cryptsetup close $MAP failed: LUKS $MAP left open" >&2
        fi
    fi
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "kaos-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-kaos "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,layers,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
LIVEDIR=$W/iso/kdeos/x86_64
[[ -f $LIVEDIR/root-image.sqfs && -f $W/iso/kdeos/isomounts ]] || die "$ISO has no kdeos/x86_64/root-image.sqfs or kdeos/isomounts"
mount -t squashfs -o loop,ro "$LIVEDIR/root-image.sqfs" "$W/lower"
SQ=$W/lower L=$W/live
# kaos-layers (dracut-live's mount-layers.sh): every other .sqfs, in ls
# order, the later ones on top.
lowers=$SQ layers=""
for f in "$LIVEDIR"/*.sqfs; do
    n=$(basename "$f" .sqfs)
    [[ $n != root-image ]] || continue
    mkdir -p "$W/layers/$n"
    mount -t squashfs -o loop,ro "$f" "$W/layers/$n"
    lowers=$W/layers/$n:$lowers layers+=" $n.sqfs"
done
echo "live layers: root-image.sqfs${layers:- (no other layer)}"
mount -t overlay overlay -o "lowerdir=$lowers,upperdir=$W/upper,workdir=$W/work" "$L"
grep -qx 'ID=kaos' "$SQ/etc/os-release" 2>/dev/null || grep -qx 'ID=kaos' "$SQ/usr/lib/os-release" 2>/dev/null ||
    die "the ISO's root-image isn't KaOS (os-release ID)"
echo "image: $ISO_LABEL, $(. "$SQ/etc/os-release" && echo "$PRETTY_NAME")"
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
# dmsquash-live's mount of the medium, where unpackfs.conf names the image.
mkdir -p "$L/run/initramfs/live"; mount --bind "$W/iso" "$L/run/initramfs/live"
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
live() { chroot "$L" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
for t in sfdisk mkfs.fat cryptsetup mkfs.xfs rsync sgdisk efibootmgr python3 strings mktemp; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done

# --- The ISO's own installer settings, against what this script replays --------------
step "the ISO's Calamares settings and modules"
CAL=""
for d in /etc/calamares /usr/share/calamares; do [[ -f $L$d/settings.conf ]] && { CAL=$d; break; }; done
[[ -n $CAL ]] || die "the live root has no /etc/calamares or /usr/share/calamares settings.conf"
MODS=""
for d in /usr/lib/calamares/modules /usr/lib64/calamares/modules /usr/lib/x86_64-linux-gnu/calamares/modules; do
    [[ -d $L$d/limine ]] && { MODS=$d; break; }
done
[[ -n $MODS ]] || die "the live root has no calamares/modules/limine"
# conf NAME: the live root's path of module config NAME.conf (Calamares
# reads <config dir>/modules first, then /usr/share/calamares/modules).
conf() {
    local d
    for d in "$CAL/modules" /etc/calamares/modules /usr/share/calamares/modules; do
        [[ -f $L$d/$1.conf ]] && { echo "$L$d/$1.conf"; return 0; }
    done
    die "the live root has no $1.conf"
}
# want WHAT GOT EXPECTED: stop unless GOT is EXPECTED.
want() { [[ $2 == "$3" ]] || die "$1 is \"$2\", not \"$3\" as this script replays: read the ISO's module again"; }
want "settings.conf's exec sequence" "$(settings_exec "$L$CAL/settings.conf" | paste -sd ' ' -)" "$EXEC_SEQUENCE"
c=$(conf partition)
want "partition.conf efi.mountPoint" "$(yaml_get "$c" efi mountPoint)" /boot
want "partition.conf efi.recommendedSize" "$(yaml_get "$c" efi recommendedSize)" ${ESP_MIB}MiB
want "partition.conf efi.label" "$(yaml_get "$c" efi label)" "$ESP_NAME"
want "partition.conf luksGeneration" "$(yaml_get "$c" "" luksGeneration)" luks1
want "partition.conf defaultFileSystemType" "$(yaml_get "$c" "" defaultFileSystemType)" xfs
want "partition.conf initialSwapChoice" "$(yaml_get "$c" "" initialSwapChoice)" none
! yaml_mentions "$c" '^(partitionLayout|defaultPartitionTableType)[ \t]*:' || die "partition.conf has a partitionLayout or defaultPartitionTableType this script doesn't replay"
c=$(conf unpackfs)
want "unpackfs.conf's sources" "$(grep -E '^[[:space:]]*-?[[:space:]]*source:' "$c" | sed 's/[[:space:]][[:space:]]*#.*$//; s/.*source:[[:space:]]*//; s/"//g' | paste -sd ' ' -)" "$UNPACK_SOURCE"
c=$(conf mount)
! yaml_mentions "$c" '(^|[^A-Za-z0-9_])(ssdOptions|hddOptions)[ \t]*:' || die "mount.conf has ssdOptions or hddOptions this script doesn't replay"
mo=$(mount_conf_options "$c")
want "mount.conf's efi options" "$(awk '$1 == "efi" { print $2 }' <<<"$mo")" "$(mount_options efi)"
want "mount.conf's default options" "$(awk '$1 == "default" { print $2 }' <<<"$mo")" "$(mount_options xfs)"
want "mount.conf's options for xfs or vfat" "$(awk '$1 == "xfs" || $1 == "vfat" || $1 == "fat32"' <<<"$mo")" ""
c=$(conf fstab)
want "fstab.conf crypttabOptions" "$(yaml_get "$c" "" crypttabOptions)" luks
want "fstab.conf tmpOptions.ssd" "$(awk '/^[ \t]*(#|$)/ { next } { sub(/[ \t]+#.*$/, "") } /^[^ \t]/ { t = ($0 ~ /^tmpOptions:/) } t && /^[ \t]+ssd:/ { s = 1; next } t && s && /^[ \t]+[a-z]+:[ \t]*$/ { s = 0 } t && s { gsub(/[ \t"]/, ""); print }' "$c" | paste -sd ' ' -)" "tmpfs:true options:defaults,noatime,mode=1777"
want "dracut.conf kernelName" "$(yaml_get "$(conf dracut)" "" kernelName)" "$INITRAMFS"
c=$(conf usersq)
want "usersq.conf defaultGroups" "$(yaml_list "$c" defaultGroups | paste -sd ' ' -)" "$DEFAULT_GROUPS"
want "usersq.conf sudoersGroup" "$(yaml_get "$c" "" sudoersGroup)" wheel
want "usersq.conf sudoersConfigureWithGroup" "$(yaml_get "$c" "" sudoersConfigureWithGroup)" false
want "usersq.conf setRootPassword" "$(yaml_get "$c" "" setRootPassword)" true
want "usersq.conf doReusePassword" "$(yaml_get "$c" "" doReusePassword)" false
want "usersq.conf doAutologin" "$(yaml_get "$c" "" doAutologin)" false
want "usersq.conf user.shell" "$(yaml_get "$c" user shell)" /bin/bash
want "usersq.conf hostname.location" "$(yaml_get "$c" hostname location)" EtcFile
! yaml_get "$c" user home_permissions >/dev/null || die "usersq.conf sets user.home_permissions (useradd -K UMASK=): not replayed"
c=$(conf machineid)
want "machineid.conf dbus" "$(yaml_get "$c" "" dbus)" true
want "machineid.conf entropy-copy" "$(yaml_get "$c" "" entropy-copy)" false
want "machineid.conf entropy-files" "$(yaml_list "$c" entropy-files | paste -sd ' ' -)" /var/lib/urandom/random-seed
! yaml_get "$c" "" systemd >/dev/null || want "machineid.conf systemd" "$(yaml_get "$c" "" systemd)" false
c=$(conf keyboard)
! yaml_get "$c" "" writeEtcDefaultKeyboard >/dev/null || die "keyboard.conf sets writeEtcDefaultKeyboard: not replayed"
want "keyboard.conf xOrgConfFileName" "$(yaml_get "$c" "" xOrgConfFileName)" /etc/X11/xorg.conf.d/00-keyboard.conf
KBD_CONVERTED=$(yaml_get "$c" "" convertedKeymapPath)
want "bootchoice.conf packageChoice" "$(yaml_get "$(conf bootchoice)" "" packageChoice)" limine
want "licenseq.conf packageChoice" "$(yaml_get "$(conf licenseq)" "" packageChoice)" disagree
want "packagechooserq.conf packageChoice" "$(yaml_get "$(conf packagechooserq)" "" packageChoice)" calligra
want "umount.conf srcLog" "$(yaml_get "$(conf umount)" "" srcLog)" /home/live/installation.log
want "umount.conf destLog" "$(yaml_get "$(conf umount)" "" destLog)" /var/log/installation.log
# The modules' code: the commands replayed below, word for word.
# Python comment lines don't count (ENVIRON: awk -v would eat the backslashes).
has() { S=$2 awk 'index($0, ENVIRON["S"]) && $0 !~ /^[ \t]*#/ { f = 1 } END { exit !f }' "$L$MODS/$1/main.py" || die "the ISO's $1 module has no $2: read it again"; }
has dracut "'--hostonly', '--no-hostonly-cmdline'"
has dracut "'--no-early-microcode', '--zstd'"
has package_removal "['pacman', '-Rns', '--noconfirm', 'calamares', 'calamares-debug', 'console-setup']"
has package_removal "['pacman', '-Rns', '--noconfirm', 'welcome']"
has package_removal "['pacman', '-Rns', '--noconfirm', 'hardware-detection']"
has package_removal "['pacman', '-R', '--noconfirm', 'init-live', 'dracut-live']"
has package_removal "['pacman', '-Rncs', '--noconfirm', 'grub']"
has package_removal "['pacman', '-Rns', '--noconfirm', 'refind-efi']"
has package_removal "['pacman', '-R', '--noconfirm', 'virtualbox-guest-utils']"
has package_removal "['pacman', '-Rns', '--noconfirm', 'zfs-kmod']"
has package_removal "['pacman', '-Rns', '--noconfirm', 'libreoffice']"
has limine 'kernel_cmdline = ["quiet"]'
has limine '"cryptdevice=UUID={!s}:{!s}".format(partition["luksUuid"],'
has limine '"root=/dev/mapper/{!s}".format(partition["luksMapperName"])'
has limine '"resume=/dev/mapper/{!s}".format(partition["luksMapperName"])'
has limine '"--label", "KaOS with Limine Bootloader"'
has limine '"--loader", "/limine/BOOTX64.EFI"'
has limine '["sgdisk", "--typecode={!s}:EF00".format(boot_p), "{!s}".format(device)]'
has limine 'install_path, "boot", "limine", "limine.conf")'
has userkf5 "['setcap', 'cap_net_raw=ep', '/usr/bin/ping']"
has userkf5 "['chown', '-R', '%s:users' % user, \"/home/%s\" % user]"
has userkf5 'm = re.search("KAOS_\d{8}", label);'
has networkcfg 'source_resolv = "/etc/resolv.conf"'
userkf5_py "$MODS/userkf5/main.py" live python3 -W ignore >"$W/userkf5.txt" || die "couldn't read the ISO's userkf5 module"
while read -r kind f d; do
    [[ $kind == file ]] || continue
    [[ -f $L/etc/skel/$f ]] || die "the live system has no /etc/skel/$f, which userkf5 copies (live layers:${layers:- none})"
done <"$W/userkf5.txt"
# kpmcore's LUKS arguments: its strings (QStringLiteral, UTF-16).
kpm=$(cd "$L" && find usr/lib usr/lib64 -maxdepth 1 -name 'libkpmcore.so.*' -type f 2>/dev/null | head -n 1 || true)
[[ -n $kpm ]] || die "the live root has no libkpmcore.so"
kstr=$(live strings -a -el "/$kpm")
grep -qx 'luks1' <<<"$kstr" && grep -qx -- '--force-password' <<<"$kstr" || die "/$kpm has no luks1 or --force-password: its luks class isn't what this script replays"
# The literals of one function sit together: those just before "luks1".
kluks=$(grep -B 10 -A 2 -x 'luks1' <<<"$kstr" | paste -sd ' ' -)
echo "kpmcore's strings by luks1: $kluks"
! grep -qwE -- '--use-random|--key-size|--hash|--pbkdf' <<<"$kluks" ||
    die "kpmcore's strings by luks1 have --use-random, --key-size, --hash or --pbkdf: read its luks (LUKS1) class and set LUKS_FORMAT"
echo "settings: $CAL, modules: $MODS, kpmcore: /$kpm"
# limine_conf LUKS_UUID MAPPER: the ISO's limine module's limine.conf for the
# volume LUKS_UUID opened as MAPPER, in $W/limine.conf; stops unless it is
# the one this script knows.  Then rd.luks.uuid= is added to both entries
# (limine_rd_luks; not the installer's, the header) and the result is checked
# to the byte too.
limine_conf() {
    local cmd
    cmd=$(limine_cmdline "$1" "$2")
    limine_conf_py "$MODS/limine/main.py" "$cmd" live python3 -W ignore >"$W/limine.conf" || die "couldn't read the ISO's limine module"
    limine_conf_text "$cmd" >"$W/limine.conf.known"
    cmp -s "$W/limine.conf" "$W/limine.conf.known" || { diff "$W/limine.conf.known" "$W/limine.conf" >&2 || true; die "the ISO's limine module writes another limine.conf than this script knows"; }
    limine_rd_luks "$W/limine.conf" "$1"
    limine_conf_text "$cmd" "rd.luks.uuid=luks-$1" >"$W/limine.conf.known"
    cmp -s "$W/limine.conf" "$W/limine.conf.known" || { diff "$W/limine.conf.known" "$W/limine.conf" >&2 || true; die "limine.conf with rd.luks.uuid= added isn't the one this script knows"; }
}
limine_conf 00000000-0000-4000-8000-000000000000 luks-00000000-0000-4000-8000-000000000000

# --- The image the target gets, before anything is erased -------------------------------
# unpackfs copies root-image.sqfs alone ($SQ): what the install needs of it,
# and what only the ISO can tell, is checked here, with the disk untouched.
step "root-image: its tools, kernel, initramfs hook, loader, init, sshd and dinit services"
in_sq() { chroot "$SQ" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
for t in dracut lsinitrd pacman dbus-uuidgen locale-gen groupadd useradd usermod chpasswd setcap ssh-keygen sshd; do
    in_sq sh -c "command -v $t" >/dev/null || die "root-image has no $t"
done
kern=$(image_kernels "$SQ")
[[ -n $kern && $(wc -l <<<"$kern") -eq 1 ]] ||
    die "root-image has $(grep -c . <<<"$kern" || true) kernels in /lib/modules or /usr/lib/modules ($(cut -d ' ' -f 2 <<<"${kern:-none}" | paste -sd ' ' -)); KaOS's has one"
read -r MODDIR kver <<<"$kern"
[[ -s $SQ/boot/vmlinuz-linux ]] || die "root-image's /boot has no vmlinuz-linux (limine.conf's kernel_path)"
[[ -f $SQ/$MODDIR/$kver/modules.builtin ]] || die "root-image has no /$MODDIR/$kver/modules.builtin (which disk drivers are built in)"
if [[ ! -s $SQ/boot/limine/BOOTX64.EFI ]]; then
    die "root-image.sqfs has no /boot/limine/BOOTX64.EFI, the loader the limine module's NVRAM entry names (/usr/share/limine/BOOTX64.EFI: $([[ -s $SQ/usr/share/limine/BOOTX64.EFI ]] && echo present || echo absent)); the installer would leave an entry that boots nothing: read the ISO's limine hook"
fi
HOOK=usr/share/libalpm/scripts/dracut-install
[[ -f $SQ/usr/share/libalpm/hooks/99-linux.hook && -f $SQ/$HOOK ]] || die "root-image has no linux 99-linux.hook or its dracut-install"
hk=$(sed -n 's/^KERNEL_VERSION=//p' "$SQ/$HOOK")
[[ $hk == "$kver" ]] || die "the pacman hook's dracut-install builds for $hk, the image's kernel is $kver"
S=$FALLBACK awk 'index($0, ENVIRON["S"]) && $0 !~ /^[ \t]*#/ { f = 1 } END { exit !f }' "$SQ/$HOOK" ||
    die "the pacman hook's dracut-install makes no $FALLBACK, which Limine's second entry names"
init=$(readlink "$SQ/usr/sbin/init" 2>/dev/null || readlink "$SQ/sbin/init" 2>/dev/null || true)
[[ $init == */dinit ]] || die "root-image's /sbin/init is \"${init:-not a link}\", not dinit"
[[ -f $SQ/etc/ssh/sshd_config ]] || die "root-image has no /etc/ssh/sshd_config"
if ! grep -qiE '^[[:space:]]*Include[[:space:]]+/etc/ssh/sshd_config\.d/' "$SQ/etc/ssh/sshd_config"; then
    prl=$(grep -iE '^[[:space:]]*PermitRootLogin[[:space:]]' "$SQ/etc/ssh/sshd_config" | grep -viE 'prohibit-password|without-password' || true)
    [[ -z $prl ]] || die "root-image's sshd_config has no Include of sshd_config.d and says \"$prl\": set root by key only another way"
fi
[[ -d $SQ/etc/dinit.d/boot.d ]] || die "root-image has no /etc/dinit.d/boot.d"
dinit_service "$SQ" sshd >/dev/null || die "root-image has no dinit service for sshd"
dinit_service "$SQ" avahi-daemon avahi >/dev/null || die "root-image has no dinit service for avahi-daemon (BackShot1 reaches the host as $HOST.local)"
dinit_service "$SQ" NetworkManager networkmanager >/dev/null || die "root-image has no dinit service for NetworkManager: nothing would bring the network up for sshd"
[[ -e $SQ/usr/share/zoneinfo/$TZONE ]] || die "root-image has no zoneinfo for $TZONE"
# The drivers: the images are checked for the disk's after the erase, and a
# connected network interface without one would leave no SSH.
need=$(disk_need "/sys/block/${DISK##*/}/device" "$SQ/$MODDIR/$kver")
for m in dm_crypt xfs; do
    has_module "$SQ/$MODDIR/$kver" "$m" || die "root-image's kernel $kver has no $m, which its root needs"
done
echo "disk drivers, all in kernel $kver: $(paste -sd ' ' - <<<"$need") (and dm_crypt, xfs)"
net_check /sys/class/net "$SQ/$MODDIR/$kver"
[[ -f $L/etc/locale.gen ]] || die "the live system has no /etc/locale.gen (localecfg would skip locale-gen)"
echo "kernel $kver (modules in /$MODDIR), init $init"
echo "dracut's hostonly settings: $(cat "$SQ"/etc/dracut.conf "$SQ"/etc/dracut.conf.d/*.conf "$SQ"/usr/lib/dracut/dracut.conf.d/*.conf 2>/dev/null |
    grep -E '^[[:space:]]*hostonly' | paste -sd ';' - || true) (none: dracut's own default, host-only unless hostonly=\"no\")"

# --- partition: erase, the table, the file systems, LUKS1 ------------------------------
# The old partitions' GUIDs: the firmware entries naming them go at the limine step.
old_partuuids=$(lsblk -rno PARTUUID "$DISK" 2>/dev/null | tr 'A-F' 'a-f' | grep -E '^[0-9a-f-]+$' | sort -u | paste -sd ' ' - || true)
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

step "partitioning: ESP $ESP_NAME ${ESP_MIB} MiB at ${ESP_START_MIB} MiB, LUKS1 the rest"
lss=$(blockdev --getss "$DISK")
layout_sfdisk "$lss" | live sfdisk --quiet --wipe always "$DISK"
udevadm settle
for _ in $(seq 20); do [[ -b $ESP && -b $ROOTP ]] && break; sleep 1; udevadm settle; done
[[ -b $ESP && -b $ROOTP ]] || die "no $ESP and $ROOTP after partitioning"
for p in "$ESP" "$ROOTP"; do dd if=/dev/zero of="$p" bs=1M count=4 conv=fsync status=none; done

step "file systems and LUKS1, with the live system's tools (kpmcore's commands)"
live mkfs.fat -F32 -I "$ESP" >/dev/null
# shellcheck disable=SC2086  # LUKS_FORMAT's words
live cryptsetup $LUKS_FORMAT luksFormat --key-file=- "$ROOTP" <"$KEY"
LUKS_UUID=$(live cryptsetup luksUUID "$ROOTP")
[[ $LUKS_UUID =~ ^[0-9a-f-]{36}$ ]] || die "$ROOTP's LUKS UUID is \"$LUKS_UUID\""
MAP=luks-$LUKS_UUID
live cryptsetup open --key-file=- "$ROOTP" "$MAP" <"$KEY"
live cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID|Cipher name|Cipher mode|Hash spec|MK bits):' || true
udevadm settle
live mkfs.xfs -f "/dev/mapper/$MAP" >/dev/null
udevadm settle
ESP_UUID=$(blkid -s UUID -o value "$ESP")
[[ -n $ESP_UUID ]] || die "no UUID for $ESP"

# --- mount ------------------------------------------------------------------------------
ESP_OPTS=$(mount_options efi) ROOT_OPTS=$(mount_options xfs)
root_ssd=$(disk_ssd /sys/block "$(fstab_module_disk "$ROOTP")")
TL=$(live mktemp -d /tmp/calamares-root-XXXXXXXX)
T=$L$TL
step "mounting the target at $TL (/ xfs $ROOT_OPTS, the ESP at /boot $ESP_OPTS)"
mount -t xfs -o "$ROOT_OPTS" "/dev/mapper/$MAP" "$T"
mkdir -p "$T/boot"; mount -t vfat -o "$ESP_OPTS" "$ESP" "$T/boot"
# mount.conf's extraMounts, in the module's order (by mount point).
mkdir -p "$T/dev"; mount --bind /dev "$T/dev"
mkdir -p "$T/proc"; mount -t proc proc "$T/proc"
mkdir -p "$T/run"; mount -t tmpfs tmpfs "$T/run"
if [[ -d /run/udev ]]; then mkdir -p "$T/run/udev"; mount --bind /run/udev "$T/run/udev"; fi
mkdir -p "$T/sys"; mount -t sysfs sysfs "$T/sys"
mount -t efivarfs efivarfs "$T/sys/firmware/efi/efivars"

# --- unpackfs ---------------------------------------------------------------------------
step "unpackfs: rsync of $UNPACK_SOURCE to /"
mkdir -p "$L/tmp/bko-squashfs"; mount --bind "$SQ" "$L/tmp/bko-squashfs"
t0=$(date +%s)
set +e
live rsync -aHAXSr '--filter=-x trusted.overlay.*' --exclude /proc/ --exclude /sys/ --exclude /dev/ \
    --exclude /run/ --exclude /run/udev/ --exclude /sys/firmware/efi/efivars/ /tmp/bko-squashfs/ "$TL"
rc=$?
set -e
# 23: what the ESP's FAT can't hold (owners, xattrs), which the installer lets pass.
[[ $rc -eq 0 || $rc -eq 23 ]] || die "rsync failed with $rc"
umount "$L/tmp/bko-squashfs"; rmdir "$L/tmp/bko-squashfs"
echo "copy took $(( $(date +%s) - t0 )) s (rsync $rc), $(du -sh -x "$T" | cut -f1) in /, $(du -sh -x "$T/boot" | cut -f1) on the ESP"
# Files written below from outside the target: none may lead out of it
# through a link (an absolute one, or enough ../, would land on the stick's
# own file).  Those removed before they are written (resolv.conf, the host
# keys) count by their directories; tester's home is checked once useradd
# has made it.
inside "$T" etc/fstab etc/crypttab etc/locale.gen etc/locale.conf etc/default/locale etc/timezone etc/hostname \
    etc/hosts etc/vconsole.conf etc/X11/xorg.conf.d/00-keyboard.conf etc/default/keyboard etc/. \
    etc/sudoers.d/10-installer etc/dracut.conf.d/calamares-luks.conf etc/KaOS-release var/lib/urandom/random-seed \
    var/lib/dbus/machine-id var/log/installation.log root/tester-password root/root-password boot/limine/limine.conf \
    root/.ssh/authorized_keys etc/ssh/. etc/ssh/sshd_config.d/10-backshot1.conf etc/dinit.d/boot.d/. \
    var/cache/pacman/pkg/.
in_root() { chroot "$T" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root LANG=C "$@"; }
# The copy is root-image's: what was checked before the erase, asserted.
[[ $(image_kernels "$T") == "$kern" ]] || die "the target's kernels ($(image_kernels "$T" | paste -sd ' ' -)) aren't root-image's ($kern)"
[[ -s $T/boot/vmlinuz-linux && -s $T/boot$LIMINE_LOADER ]] || die "the ESP has no vmlinuz-linux or $LIMINE_LOADER after unpackfs"
[[ -f $T/$HOOK ]] || die "the target has no /$HOOK after unpackfs"
echo "the ESP's /boot: $(cd "$T/boot" && ls | paste -sd ' ' -)"

# --- machineid --------------------------------------------------------------------------
step "machineid, the time zone, keyboard, localecfg"
rm -f "$T/var/lib/urandom/random-seed" "$T/var/lib/dbus/machine-id"
mkdir -p "$T/var/lib/urandom"
head -c 512 /dev/urandom >"$T/var/lib/urandom/random-seed"
mkdir -p "$T/var/lib/dbus"
in_root dbus-uuidgen --ensure
[[ -s $T/var/lib/dbus/machine-id ]] || die "dbus-uuidgen made no /var/lib/dbus/machine-id"

# --- localeq (the time zone), keyboard, localecfg ---------------------------------------
[[ -e $T/usr/share/zoneinfo/$TZONE ]] || die "the image has no zoneinfo for $TZONE"
in_root rm -f /etc/localtime
in_root ln -s "/usr/share/zoneinfo/$TZONE" /etc/localtime
echo "$TZONE" >"$T/etc/timezone"
# keyboard: the converted keymap (convertedKeymapPath/us.map*) or the
# legacy one: us either way.
ls "$T${KBD_CONVERTED}/$KEYMAP".map* >/dev/null 2>&1 || echo "no converted keymap $KBD_CONVERTED/$KEYMAP.map*: the legacy map's, also $KEYMAP"
vconsole_rewrite "$T/etc/vconsole.conf" "$KEYMAP" >"$W/vconsole.conf"
cat "$W/vconsole.conf" >"$T/etc/vconsole.conf"
mkdir -p "$T/etc/X11/xorg.conf.d"
x11_keyboard_text "$KEYMAP" "" >"$T/etc/X11/xorg.conf.d/00-keyboard.conf"
if [[ -d $T/etc/default ]]; then default_keyboard_text "$XKB_MODEL" "$KEYMAP" "" >"$T/etc/default/keyboard"; fi
# localecfg: locale.gen.bak back first, if the image has one.
[[ ! -f $T/etc/locale.gen.bak ]] || cp --preserve=mode,timestamps "$T/etc/locale.gen.bak" "$T/etc/locale.gen"
locale_gen_rewrite "$T/etc/locale.gen" "$LOCALE" >"$W/locale.gen"
cat "$W/locale.gen" >"$T/etc/locale.gen"
in_root locale-gen >/dev/null
locale_conf_text "$LOCALE" >"$T/etc/locale.conf"
if [[ -d $T/etc/default ]]; then locale_conf_text "$LOCALE" >"$T/etc/default/locale"; fi
# luksbootkeyfile: "/boot partition is not encrypted, skipping keyfile
# creation."  luksopenswaphookcfg: no encrypted swap, nothing written.

# --- dracutlukscfg, fstab, dracut -------------------------------------------------------
step "dracutlukscfg, fstab and crypttab, dracut"
mkdir -p "$T/etc/dracut.conf.d"
dracutlukscfg_text >"$T/etc/dracut.conf.d/calamares-luks.conf"
fstab_text "$ESP_UUID" "$MAP" "$ESP_OPTS" "$ROOT_OPTS" "$root_ssd" >"$W/fstab"
cat "$W/fstab" >"$T/etc/fstab"
crypttab_text "$MAP" "$LUKS_UUID" >"$W/crypttab"
cat "$W/crypttab" >"$T/etc/crypttab"
sed 's/^/    /' "$T/etc/fstab" | grep -v '^    #'
sed 's/^/    /' "$T/etc/crypttab" | grep -v '^    #'
# The dracut module (zfshostid before it: no ZFS, nothing).  --kver: the
# installer's dracut took the running kernel, the target's own; here it
# is the stick's.
in_root dracut -f --hostonly --no-hostonly-cmdline "$INITRAMFS" --no-early-microcode --zstd --kver "$kver"
[[ -s $T$INITRAMFS ]] || die "dracut made no $INITRAMFS"

# --- usersq -----------------------------------------------------------------------------
step "users: $USERNAME, root's password, host name $HOST"
mkdir -p "$T/etc/sudoers.d"
printf '%%wheel ALL=(ALL) ALL\n' >"$T/etc/sudoers.d/10-installer"
chmod 440 "$T/etc/sudoers.d/10-installer"
for g in $DEFAULT_GROUPS; do
    grep -q "^$g:" "$T/etc/group" || { echo "groupadd $g"; in_root groupadd "$g"; }
done
in_root useradd -m -U -s /bin/bash -c "$USERNAME" "$USERNAME"
in_root usermod -aG "$(tr ' ' , <<<"$DEFAULT_GROUPS")" "$USERNAME"
in_root chown -R "$USERNAME:$USERNAME" "/home/$USERNAME"
# set_password NAME FILE: a random password for NAME, kept in FILE (600).
set_password() {
    local pw
    umask 077
    pw=$(head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20)
    printf '%s\n' "$pw" >"$T/root/$2"
    umask 022
    chmod 600 "$T/root/$2"
    printf '%s:%s\n' "$1" "$pw" | in_root chpasswd -c YESCRYPT 2>/dev/null || {
        echo "chpasswd has no YESCRYPT here: SHA512"
        printf '%s:%s\n' "$1" "$pw" | in_root chpasswd -c SHA512; }
}
set_password "$USERNAME" tester-password
set_password root root-password
echo "$HOST" >"$T/etc/hostname"
hosts_text "$HOST" >"$T/etc/hosts"

# --- networkcfg, grubconf (EFI: nothing), userkf5 ---------------------------------------
step "networkcfg, userkf5, driver_cleanup"
# No NetworkManager connections saved in the live session; its resolv.conf
# (here the stick's) over the image's.
rm -f "$T/etc/resolv.conf"
cp -L /etc/resolv.conf "$T/etc/resolv.conf"
chmod 644 "$T/etc/resolv.conf"
inside "$T" "home/$USERNAME/."
while read -r kind f d; do
    case $kind in
        dir) in_root /usr/bin/mkdir -p "/home/$USERNAME/$f" ;;
        file) [[ $d == . ]] && d=""
              inside "$T" "home/$USERNAME/$d$f"
              cp --preserve=mode,timestamps "$L/etc/skel/$f" "$T/home/$USERNAME/$d$f" ;;
    esac
done <"$W/userkf5.txt"
in_root chown -R "$USERNAME:users" "/home/$USERNAME"
in_root setcap cap_net_raw=ep /usr/bin/ping
if [[ -e $T/etc/KaOS-release ]]; then printf '%s' "$ISO_LABEL" >"$T/etc/KaOS-release"; fi

# --- driver_cleanup, nonfree_drivers (licence declined: nothing) ------------------------
# remove PKG...: the module's target_env_call, its exit status ignored.
remove() { in_root pacman "$@" 2>&1 | tail -n 2 || true; }
# hardware-detection's /var/log/used_gfx, stood in for by the DRM drivers the
# stick has loaded.
gfx=$(awk '$1 ~ /^(i915|xe|nouveau|amdgpu|radeon|vmwgfx)$/ { print $1 }' /proc/modules | paste -sd ' ' -)
echo "used_gfx (the stick's DRM drivers): ${gfx:-none}"
for p in $(used_gfx_removals "$gfx"); do remove -R --noconfirm "$p"; done
# The live session's Xorg.0.log names no wacom.
remove -Rncs --noconfirm xf86-input-wacom

# --- package_removal ----------------------------------------------------------------------
step "package_removal (its pacman hooks remake the initramfs images)"
[[ ! -e $T/var/lib/pacman/db.lck ]] || die "the image has /var/lib/pacman/db.lck (the module's own removal of it fails: misc isn't imported)"
: >"$W/before-removal"
sleep 2    # the ESP's FAT keeps times to 2 s
[[ ! -e $T/usr/bin/calamares ]] || remove -Rns --noconfirm calamares calamares-debug console-setup
[[ ! -e $T/usr/bin/welcome ]] || remove -Rns --noconfirm welcome
[[ ! -e $T/etc/kdeos-hwdetect.conf ]] || remove -Rns --noconfirm hardware-detection
[[ ! -e $T/etc/live ]] || in_root pacman -R --noconfirm init-live dracut-live || echo "pacman -R init-live dracut-live: exit $? (the installer goes on)"
remove -Rncs --noconfirm grub
remove -Rns --noconfirm refind-efi
if [[ -e $T/usr/bin/VBoxClient ]]; then
    virt=""
    if grep -qw hypervisor /proc/cpuinfo; then
        live sh -c 'command -v systemd-detect-virt' >/dev/null || die "a virtual machine, and the live root has no systemd-detect-virt: the installer's package_removal would fail here"
        virt=$(live systemd-detect-virt || true)
    fi
    [[ $virt == *oracle* ]] || remove -R --noconfirm virtualbox-guest-utils
fi
remove -Rns --noconfirm zfs-kmod
remove -Rns --noconfirm libreoffice
for img in "$INITRAMFS" "$FALLBACK"; do
    [[ -s $T$img ]] || die "no $img after package_removal: the pacman hook (99-linux.hook's dracut-install) didn't make it, and Limine's entries name both"
    [[ $T$img -nt $W/before-removal ]] || die "$img wasn't remade by package_removal's pacman hook (did dracut-live go?)"
done
# What a boot needs from each image: dracut's crypt module, cryptsetup, the
# installer's crypttab, XFS, dm-crypt and the root disk's drivers (the
# stick's sysfs tells which; built-in ones need nothing, and a name this
# kernel doesn't know was dropped, as before the erase).
builtin=$T/$MODDIR/$kver/modules.builtin
need=$(disk_need "/sys/block/${DISK##*/}/device" "$T/$MODDIR/$kver")
need=$(printf '%s\n' $need dm_crypt xfs | sort -u)
for img in "$INITRAMFS" "$FALLBACK"; do
    list=$(in_root lsinitrd "$img") || die "lsinitrd $img failed"
    mods=$(in_root lsinitrd -m "$img") || die "lsinitrd -m $img failed"
    itab=$(in_root lsinitrd -f etc/crypttab "$img" || true)
    # shellcheck disable=SC2086  # need's words
    lacks=$(initramfs_lacks "$list" "$mods" "$itab" "$MAP" "$LUKS_UUID" "$builtin" $need)
    [[ -z $lacks ]] || die "$img lacks what a boot of $DISK's root needs: $(paste -sd ';' - <<<"$lacks")$(grep -q '\.ko$' <<<"$lacks" && echo ' (dracut hostonly from the stick?)')"
    echo "$img: $(du -h "$T$img" | cut -f1), crypt, cryptsetup, crypttab, $(paste -sd ' ' - <<<"$need")"
done

# --- limine (refind and grub: not the choice) ---------------------------------------------
# limine.conf first and the firmware's entry last (the module does it the
# other way round), so that nothing stops the run with an entry for a loader
# that has no configuration.
step "limine: limine.conf, sgdisk, the NVRAM entry"
read -r ldisk lpart <<<"$(limine_disk_part "$ESP")"
[[ $ldisk == "$DISK" && $lpart == 1 ]] || die "the limine module would take $ESP as disk $ldisk, partition $lpart"
[[ -d $T/boot/limine ]] || die "the ESP has no /limine for limine.conf"
limine_conf "$LUKS_UUID" "$MAP"
cat "$W/limine.conf" >"$T/boot/limine/limine.conf"
cmp -s "$W/limine.conf" "$T/boot/limine/limine.conf" || die "/boot/limine/limine.conf isn't the one just written"
[[ $(grep -cxE "    kernel_cmdline: .* rw rd\.luks\.uuid=$MAP" "$T/boot/limine/limine.conf") == 2 ]] ||
    die "/boot/limine/limine.conf hasn't rd.luks.uuid=$MAP in both entries"
echo "limine.conf: both entries with rd.luks.uuid=$MAP (not the installer's: docs/design/kaos.md)"
partuuid=$(blkid -s PARTUUID -o value "$ESP")
[[ -n $partuuid ]] || die "no PARTUUID for $ESP"
live sgdisk "--typecode=$lpart:EF00" "$ldisk" >/dev/null
# Not the installer's: earlier runs' entries and the erased partitions' go.
nvram=$(live efibootmgr -v) || die "efibootmgr -v failed"
# shellcheck disable=SC2086  # old_partuuids' words
while IFS=$'\t' read -r n lbl; do
    echo "NVRAM: deleting Boot$n ($lbl)"
    live efibootmgr -q -b "$n" -B || die "can't delete Boot$n"
done < <(stale_entries "$LIMINE_LABEL" $old_partuuids <<<"$nvram")
live efibootmgr --create --disk "$ldisk" --part "$lpart" --label "$LIMINE_LABEL" --loader "$LIMINE_LOADER" >/dev/null
nvram=$(live efibootmgr -v)
grep -F "$LIMINE_LABEL" <<<"$nvram" | grep -qi "$partuuid" ||
    die "efibootmgr made no NVRAM entry \"$LIMINE_LABEL\" on $ESP ($partuuid)"
# umount: the session's log, which doesn't exist here.
echo "kaos-bootstrap.sh (BackOtter) installed this system from the rescue stick" >"$T/var/log/installation.log"

# --- BackShot1's SSH, under dinit ----------------------------------------------------------
step "SSH for BackShot1: root by key only, the fixed host key, sshd, avahi and the network under dinit"
[[ $(readlink "$T/usr/sbin/init" 2>/dev/null || readlink "$T/sbin/init" 2>/dev/null) == */dinit ]] || die "/sbin/init isn't dinit after package_removal"
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
if grep -qiE '^[[:space:]]*Include[[:space:]]+/etc/ssh/sshd_config\.d/' "$T/etc/ssh/sshd_config"; then
    install -d -m 755 "$T/etc/ssh/sshd_config.d"
    printf '# BackShot1: root by key only (kaos-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
        >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
fi
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_root ssh-keygen -A >/dev/null
sshd_t=$(in_root /usr/sbin/sshd -T 2>&1) || die "sshd -T fails on the new system: $(tail -n 3 <<<"$sshd_t")"
# One value each, or the check refuses (none: sshd -T printed no such line).
prl=$(sshd_option PermitRootLogin <<<"$sshd_t")
[[ $prl == prohibit-password || $prl == without-password ]] ||
    die "sshd -T says PermitRootLogin \"$(paste -sd ' ' - <<<"$prl")\" (root by key only is prohibit-password): set root by key only another way"
pka=$(sshd_option PubkeyAuthentication <<<"$sshd_t")
[[ $pka == yes ]] || die "sshd -T says PubkeyAuthentication \"$(paste -sd ' ' - <<<"$pka")\", not yes: public keys are off"
echo "sshd -T: PermitRootLogin $prl, PubkeyAuthentication $pka"
# dinit_enable NAME: NAME in boot.d (the dependency's name is all dinit reads).
dinit_enable() {
    if [[ -e $T/etc/dinit.d/boot.d/$1 || -L $T/etc/dinit.d/boot.d/$1 ]]; then echo "dinit: $1 was enabled already"
    else ln -s "../$1" "$T/etc/dinit.d/boot.d/$1"; echo "dinit: $1 enabled (BackShot1)"; fi
}
[[ -d $T/etc/dinit.d/boot.d ]] || die "the image has no /etc/dinit.d/boot.d"
s=$(dinit_service "$T" sshd) || die "the image has no dinit service for sshd"
dinit_enable "$s"
s=$(dinit_service "$T" avahi-daemon avahi) || die "the image has no dinit service for avahi-daemon (BackShot1 reaches the host as $HOST.local)"
dinit_enable "$s"
s=$(dinit_service "$T" NetworkManager networkmanager) || die "the image has no dinit service for NetworkManager: nothing would bring the network up for sshd"
dinit_enable "$s"

step "tidying and checks"
cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" &&
    cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
[[ ! -e $T/crypto_keyfile.bin ]] || die "the system has /crypto_keyfile.bin"
# The passphrase in no file of the new system's /etc, /root or /boot (read
# by grep from the key file: never a command line).
leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" 2>/dev/null || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"
rm -f "$T"/var/cache/pacman/pkg/*.pkg.tar.* 2>/dev/null || true

step "facts"
lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL,PARTTYPE "$DISK"
live cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID|Cipher name|Cipher mode|Hash spec|MK bits):'
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS -R "$T" | grep -vE " (proc|sysfs|tmpfs|efivarfs|devtmpfs) " | sed "s|^$T|/|; s|^//|/|"
sed 's/^/    /' "$T/boot/limine/limine.conf"
find "$T/boot" -type f -not -path '*/limine/*.jpg' | sed "s|^$T||" | sort
live efibootmgr -v | grep -Ev '^ +(dp|data):' || true
echo "installed of the live packages: $(in_root pacman -Q calamares welcome hardware-detection init-live dracut-live grub refind-efi zfs-kmod libreoffice 2>/dev/null | paste -sd ' ' - || true)"
echo "dinit boot.d: $(ls "$T/etc/dinit.d/boot.d" | paste -sd ' ' -)"
in_root id "$USERNAME"
ls -l "$T/root/tester-password" "$T/root/root-password"
ssh-keygen -lf "$T/etc/ssh/ssh_host_ed25519_key.pub" 2>/dev/null || cat "$T/etc/ssh/ssh_host_ed25519_key.pub"
df -h "$T" "$T/boot"

step "unmounting"
sync
teardown
left=$(still_mounted "/dev/mapper/$MAP" "$ESP")
[[ -z $left ]] || die "the new system is left mounted ($(paste -sd ' ' - <<<"$left")), in this or another mount namespace: LUKS $MAP left open"
cryptsetup close "$MAP" || die "cryptsetup close $MAP failed: LUKS $MAP left open"
MAP=""
trap - EXIT
rmdir "$W"
sync
echo BKO-KAOS-INSTALL-OK
