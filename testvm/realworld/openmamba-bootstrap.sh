#!/bin/bash
# Install openmamba 2026.11 (rolling; x86_64, KDE Plasma: the live CD
# snapshot of 2026-12-10) on a real machine from another running Linux (the
# BackOtter rescue stick), the way openmamba's own installer, Calamares 3.4.3
# with kpmcore 26.08.3, does "Erase disk" with "Encrypt system" ticked and
# every other choice left at its default, for BackShot1
# (docs/design/openmamba.md).  The installer's exec sequence (settings.conf)
# is replayed step by step: its Python modules as read from the ISO (their
# main.py checked by sha256, openmamba's own openmamba-postinstall among
# them), its C++ modules as read from Calamares 3.4.3's and kpmcore
# 26.08.3's sources.  The live system is the ISO's LiveOS/squashfs.img under
# a tmpfs overlay, chrooted into, the ISO at its /run/initramfs/live; the
# tools the installer runs on the live system are the live system's own.
# Where the ISO differs from what this script knows, the run stops and says
# why.  As root, on the rescue:
#
#   openmamba-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's; any bus (NVMe on the testbeds, virtio-blk for
#             HoltTest's guest): dracut -H's initramfs has only that disk's
#             drivers, so the image's kernel must have them (checked before
#             the erase, as the stick's sysfs names them, with dm_crypt and
#             btrfs) and the initramfs must hold those not built in
#   ISO       openmamba-livecd-en-snapshot-20261210.x86_64.iso (openmamba
#             publishes no signature for it); its sha256 is checked here
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the volume's passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at the
#             installer's "Encrypt system" and at each boot's prompts)
#
# The disk, as Calamares 3.4.3's doAutopartition and kpmcore 26.08.3's sfdisk
# backend make it (UEFI, GPT; partition.conf: efi recommendedSize 300MiB,
# label EFI, luksGeneration luks1, btrfs, initialSwapChoice file; no
# partitionLayout, so one "/" at 100%):
#   p1  at 2 MiB, 300 MiB, GPT name EFI, type EFI System, FAT32
#       (mkfs.fat -F32 -I -v), no label, /boot/efi
#   p2  the rest, up to the disk's last sector less GPT_TAIL, its end on a
#       4 KiB boundary (alignEndSectorTo4K), GPT name root (applyDefaultLabel),
#       type Linux filesystem: LUKS1 (kpmcore's luks create: -s 512
#       --batch-mode --force-password --type luks1, cryptsetup's other
#       defaults), opened as luks-<LUKS UUID>, holding btrfs (mkfs.btrfs
#       --force), no label; /boot inside it
# The mount module: subvolumes @ (/), @home, @cache (/var/cache), @log
# (/var/log), @snapshots (/.snapshots) and, for the swap file, @swap (/swap),
# each mounted subvol=/@X,defaults,compress=zstd:1 (@swap defaults,noatime);
# the ESP defaults,umask=0077.  The fstab module: a 512 MiB /swap/swapfile
# (chattr +C +m, mkswap), fstab's lines, /tmp a tmpfs on an SSD, and
# crypttab's luks-<U> UUID=<U> none luks: "none", because the key file
# doesn't exist yet when the fstab module runs (it runs before
# luksbootkeyfile).  luksbootkeyfile: /crypto_keyfile.bin (2048 random
# bytes, mode 600) in a second key slot; dracutlukscfg's install_items puts
# it and crypttab in the initramfs.  dracut -f -H: its crypt module
# (host-only) then rewrites the initramfs's crypttab to the root's line,
# UUID= turned into /dev/disk/by-uuid/, still none, so the initramfs asks
# for the passphrase again.  The packages module removes livecd-tools,
# live-user-environment (whose scriptlet removes the live user) and calamares
# (dnf5, offline).  grubcfg (overwrite false: the image's /etc/default/grub
# edited in place): GRUB_SAVEDEFAULT=false (btrfs root),
# GRUB_CMDLINE_LINUX_DEFAULT 'quiet rd.luks.uuid=<U> splash',
# GRUB_DISTRIBUTOR='openmamba', GRUB_ENABLE_CRYPTODISK=y.  The bootloader
# module: grub-install --target=x86_64-efi --efi-directory=/boot/efi
# --bootloader-id=openmamba --force (no shim), installEFIFallback's copy of
# grubx64.efi to EFI/boot/bootx64.efi, grub-mkconfig.  openmamba-postinstall:
# / mode 755, sb-setup (Secure Boot off: it does nothing), the user's home
# (/etc/skel again, mode 711, the mambabase autostart link, owner
# tester:users), then snapper (configs/root from its template, SNAPPER_CONFIGS
# "root", /.snapshots 750, snapper-cleanup.timer, snapshot 1 "after
# installation") and update-grub.
#
# A stock installer-made system: GRUB asks for the passphrase at every boot
# (GRUB cryptodisk, /boot inside LUKS1), then the initramfs asks again
# (its crypttab's none; no rd.luks.key; Plymouth's prompt on the screen).  No BackShot1 hook:
# bs1-adopt can only record it attended (family A, bs1-luks's lk_grub_luks),
# as OpenMandriva's and Parrot's GRUB cryptodisk installs.  The user "tester"
# in users.conf's defaultGroups, a random password in /root/tester-password
# (mode 600, printed nowhere), root's password the same (users.conf's
# doReusePassword; hashed apart, as the installer does); sddm logs tester in
# (doAutologin true); the locale en_US.UTF-8, the time zone Europe/London,
# the US keyboard.  Then, for BackShot1 only: root by key
# (PermitRootLogin prohibit-password at the top of sshd_config, which has no
# Include), the fixed host key, ufw letting in 22/tcp (the image's ufw is
# on, input policy DROP); sshd.socket, avahi-daemon and NetworkManager stay
# enabled as the image has them.  Needs no network: everything comes from the
# ISO.  The passphrase is read only by cryptsetup, from KEYS_DIR on its
# stdin: never printed, logged, copied or put on a command line, and checked
# to be in no file of the new system.  Prints BKO-OPENMAMBA-INSTALL-OK.
#
# Where this is not the installer (docs/design/openmamba.md, "Where the
# script differs from the installer"): the live session's state is stood in
# for (no GeoIP: the time zone is locale.conf's default; the live session's
# LANG, en_US.UTF-8, as the installer's commands get it); dracut gets --kver
# (the rescue's kernel isn't the image's); os-prober is a no-op while
# grub-mkconfig and update-grub run (a bind mount over the target's
# /usr/bin/os-prober; /etc/default/grub's GRUB_DISABLE_OS_PROBER=false would
# list the rescue stick and the backup drive); the NVRAM's entries of earlier
# runs and of the erased partitions are deleted before grub-install; the
# sfdisk commands are one script; the mount module's chcon is skipped (no
# SELinux: openmamba's is disabled).

set -euo pipefail
USAGE="usage: openmamba-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_SHA256=55cc6dc84812819c03700fdd5baf7b6a2e76c210c38b947cbd652405511fe556
ISO_NAME=openmamba-livecd-en-snapshot-20261210.x86_64.iso
OS_VERSION_ID=2026.11
KVER=6.18.67-1mamba-x86_64
# The Python modules replayed below, as read (Calamares 3.4.3 and
# openmamba's openmamba-postinstall).
MODULE_SUMS="mount:0e54cf5108591e6cc156c26678265314806d5d74a0cca5ac70aae49cf5c98aa7
unpackfs:32d4d724506271f519f004a8f23cd27ecb714216dfd39e31040ebe978aff4e26
fstab:d9f6e5f455c783f18d17ee07383807d41b5dc6a097b024d4c97ddc9c0ae51a17
localecfg:f331943ac14fe90c51d9c1906de59f58760feaa51df5e143add4885aa068a5cc
plymouthcfg:63064802793fd9b0aa19ce6864b153527552fc605a22dacd68bdbccc7a95a703
displaymanager:50691353b6b1cb1cf0fa7bd63fcaf70353cf3a1e5a99b7f154c1ab05d26056d9
networkcfg:421d5ff47bb050e828fae449312e262c9f98b75de1b1c999b57fa5a41f7a926d
hwclock:b9821643c4e177741dd24a8663ec3dfd198d9d1e2ed0c0136afa16824d78aea0
services-systemd:e76df75df3e2693d97986dca6fddb5eb6584312a56f4a11092fe6eb957102718
dracut:587cb4dce75a544bf697c708a75255ef1ac6c880ea242b721c9c0134eaba05df
packages:37533edd4defc8f16b23cdb6521061a85697b2b20c210189d0f3a4e82ac5248a
grubcfg:612ea6295ff8ef486aae0cc8d137960d738c92cfb1f134155f0575f4c5707b12
bootloader:c3dc7f67c48efb6745caee9f5146fda1dc46f6b08520e5e9e34c6ac38f30b8a5
openmamba-postinstall:13c2c6dafa0d351210b5cc7e6223087c6416a89719eb9b756dcf28b9a39cf429"
# The image's files this script's replay depends on, as read: the scripts
# openmamba-postinstall runs, the files it edits or BackShot1 adds to, and
# libkpmcore, whose LUKS1 commands are replayed below.
IMAGE_SUMS="usr/bin/sb-setup:98e729d6eac19d804291981f9feb2930705b03c4b20a86f0846342172d5850a5
usr/bin/update-grub:984164dc118df1a354891337d84a3953fe1e595962719d40080a6279917b2924
etc/default/grub:6161eb2fbdc5396bc18b105ee574656ac94662e1cc6c07ac66dc55ddc83005cd
etc/sddm.conf:89dc15bbad33515b0b1c3525fbc72236e3e313dd3da038970a921ecd311a7da7
etc/ssh/sshd_config:fcedd2eb406e442ec604482fbb0788cc75b6d2ee8c0be5915d22b33e4e73df81
etc/ufw/ufw.conf:0017389c2ea1b4e6774165dea25515c4ba00ebc9b85f9f559c588f569b773149
etc/ufw/user.rules:320f53e1ee90a7fd92f17b67f50b06b51cb20998cd52f01dbcb52e24160618bf
etc/ufw/user6.rules:f6696cd7741aada36ab2055dd1a9d098e23e0290ca3a67dafbbad2920e5fdf60
usr/lib64/libkpmcore.so.26.08.3:d9b2ca85b6b5ad9fe531e2828e0bbaf77a5fb60658b7f99459d1b229800d7e8d"
# libkpmcore's UTF-16 strings from --batch-mode to --pbkdf, as read from
# the image's library (the LUKS check below).
KPM_LUKS_STRINGS="--batch-mode luks1 luksFormat --use-random --sector-size 4096 --key-size --hash sha512 luks2 --pbkdf"
# The installer's layout: Calamares's 2 MiB gap before the ESP on UEFI,
# partition.conf's efi recommendedSize and label, the root's default GPT
# name; doAutopartition's last sector on GPT (the disk's sectors less
# GPT_TAIL, then alignEndSectorTo4K).  REQUIRED_GIB is partition.conf's
# requiredStorage, which the installer's Erase doesn't check (welcome.conf's
# 5.5 GiB only warns): this script's own floor.
ESP_START_MIB=2
ESP_MIB=300
ESP_NAME=EFI
ROOT_NAME=root
GPT_TAIL=67
REQUIRED_GIB=10
GUID_ESP=C12A7328-F81F-11D2-BA4B-00A0C93EC93B
GUID_LINUX=0FC63DAF-8483-4772-8E79-3D69D8477DE4
KEYFILE_BYTES=2048
SWAP_MIB=512
# mount.conf's btrfsSubvolumes (MOUNTPOINT:SUBVOLUME) and btrfsSwapSubvol,
# which the mount module appends for the swap file; mountOptions' entries.
SUBVOLS="/:/@ /home:/@home /var/cache:/@cache /var/log:/@log /.snapshots:/@snapshots"
SWAP_SUBVOL=/@swap
BTRFS_OPTS=defaults,compress=zstd:1
SWAP_OPTS=defaults,noatime
ESP_OPTS=defaults,umask=0077
# The branding's bootloaderEntryName: the bootloader module's EFI directory
# and NVRAM label (efi_label of it; no efiBootloaderId), GRUB_DISTRIBUTOR.
EFI_ID=openmamba
DISTRIBUTOR=openmamba
EXEC_SEQUENCE="partition mount unpackfs machineid fstab locale keyboard localecfg luksbootkeyfile luksopenswaphookcfg dracutlukscfg plymouthcfg users displaymanager networkcfg hwclock services-systemd dracut packages grubcfg bootloader openmamba-postinstall umount"
GROUPS_WANTED="users lp video filesharing sysadmin lpadmin audio systemd-journal"
REMOVE="livecd-tools live-user-environment calamares"
# What a person picks in the installer's pages: the time zone (locale.conf's
# region and zone: its GeoIP needs the network), the locale, the keyboard,
# the user.  SESSION_LANG: the live session's LANG (its locale.conf), which
# pkexec passes on to Calamares and Calamares to the commands it runs, with
# LC_ALL=C (grub-mkconfig's 00_header reads LANG).
TZONE=Europe/London
LOCALE=en_US.UTF-8
SESSION_LANG=en_US.UTF-8
USERNAME=tester
LIVE_USER=liveuser
SESSION=plasma
W=/run/bko-openmamba
SB_VAR=/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c
umask 022    # the installer's: the files written below get its modes

die() { echo "openmamba-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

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

# --- The installer's rules, as functions (the unit tests run them) -----------------------

# check_passphrase FILE: its shape, never its bytes: 8 to 254 of them,
# printable ASCII (typed at GRUB's prompt and Plymouth's), no newline.  254
# is all GRUB's cryptodisk prompt keeps: grub_password_get into a buffer of
# GRUB_CRYPTODISK_MAX_PASSPHRASE (256) stores a key only while
# cur_len + 2 < 256, and drops the rest silently.
check_passphrase() {
    local n
    n=$(wc -c <"$1" | tr -d ' ')
    (( n >= 8 && n <= 254 )) || die "$1 is $n bytes: 8 to 254 (GRUB's prompt keeps no more), please"
    [[ $(tail -c 1 "$1" | od -An -tx1 | tr -d ' ') != 0a ]] || die "$1 ends with a newline: it must be printf '%s' PASSPHRASE"
    [[ $(tr -dc '\r\n' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a newline or CR in it"
    [[ $(LC_ALL=C tr -d ' -~' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a character that isn't printable ASCII: it must be typeable at the boot prompts"
}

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

# align_end_4k SECTOR_BYTES SECTOR: Calamares's alignEndSectorTo4K: on 512 B
# sectors the last sector of a 4 KiB page at or before SECTOR; any other
# sector size, SECTOR.
align_end_4k() {
    if (( $1 != 512 )); then echo "$2"; else echo $(( $2 - ($2 + 1) % 8 )); fi
}

# layout_sfdisk SECTOR_BYTES SECTORS: the partition table, as sfdisk input:
# the ESP, then the root up to doAutopartition's last usable sector.  Dies
# under this script's floor (REQUIRED_GIB).
layout_sfdisk() {
    local lss=$1 n=$2 mib s1 n1 s2 last
    (( n * lss >= REQUIRED_GIB * 1073741824 )) || die "the disk has $((n * lss)) bytes, under partition.conf's requiredStorage ($REQUIRED_GIB GiB)"
    mib=$((1048576 / lss))
    s1=$((ESP_START_MIB * mib)) n1=$((ESP_MIB * mib))
    s2=$((s1 + n1))
    last=$(align_end_4k "$lss" $((n - GPT_TAIL)))
    echo "label: gpt"
    echo "start=$s1, size=$n1, type=$GUID_ESP, name=\"$ESP_NAME\""
    echo "start=$s2, size=$((last - s2 + 1)), type=$GUID_LINUX, name=\"$ROOT_NAME\""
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

# The disk's drivers (kaos-bootstrap.sh's functions).  dracut -H puts in
# the initramfs only the drivers of the disks it runs on, so an install on
# NVMe has no virtio_blk and one on virtio-blk no nvme: each image is
# checked for the drivers of the disk it was made on, as the stick's sysfs
# names them.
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
# alias_modules DIR MODALIAS: the modules of the kernel whose modules
# directory is DIR that claim MODALIAS (a device's sysfs modalias), by its
# modules.alias, modules.builtin.alias and modules.builtin.modinfo (fnmatch
# patterns: * and ?), as modprobe and dracut -H's module search resolve it.
# A built-in driver's aliases are in modules.builtin.modinfo (NUL-separated
# "MODULE.alias=PATTERN", the kernel build's own file); depmod's text
# modules.builtin.alias is made from it, and openmamba's 6.18.67 ships only
# its .bin (g3, 2026-12-15: sd_mod is built in there, so its
# scsi:t-0x00* is in neither text file but modinfo).
alias_modules() {
    local f
    {
        for f in "$1/modules.alias" "$1/modules.builtin.alias"; do
            [[ -f $f ]] && cat -- "$f"
        done
        if [[ -f $1/modules.builtin.modinfo ]]; then
            tr '\0' '\n' <"$1/modules.builtin.modinfo" |
                sed -n 's/^\([^.=[:space:]]*\)\.alias=\([^[:space:]]*\)$/alias \2 \1/p'
        fi
    } | awk -v s="$2" '$1 == "alias" && NF >= 3 {
            re = $2; gsub(/[.+^$(){}|\\]/, "\\\\&", re); gsub(/\*/, ".*", re); gsub(/\?/, ".", re); gsub(/\[!/, "[^", re)
            if (s ~ ("^" re "$")) print $3 }' | sort -u
}
# device_modules SYS_DEV DIR: the module of the driver bound to the sysfs
# device SYS_DEV (resolved), nothing if none is.  Its driver's module link
# names it when the stick has the driver as a module, or built in on a bus
# that registers built-in drivers under their module's name (PCI: nvme,
# virtio_pci, pcieportdrv).  A built-in driver of another bus has no link
# (the stick's Ubuntu kernel has virtio_blk built in: its virtio1 has a
# driver, virtio_blk, and no driver/module; SCSI's sd likewise), so
# SYS_DEV's modalias names it in the kernel of DIR (alias_modules); failing
# that, the driver's own name.
device_modules() {
    local m
    [[ -e $1/driver ]] || return 0
    if [[ -e $1/driver/module ]]; then basename "$(cd -P "$1/driver/module" && pwd)"; return 0; fi
    if [[ -r $1/modalias ]]; then
        m=$(alias_modules "$2" "$(<"$1/modalias")")
        if [[ -n $m ]]; then printf '%s\n' "$m"; return 0; fi
    fi
    basename "$(cd -P "$1/driver" && pwd)"
}
# disk_modules SYS_DEVICE DIR [own]: the kernel modules bound to SYS_DEVICE
# (a /sys/block/DISK/device, resolved) and each device above it
# (device_modules, against the kernel of DIR): what a host-only initramfs
# needs to see the disk.  "own": no further up than the first PCI device,
# the disk's controller (above it are bridges).
disk_modules() {
    local p
    p=$(cd -P "$1" && pwd)
    while [[ $p == /*/* ]]; do
        device_modules "$p" "$2"
        if [[ ${3:-} == own && $(readlink "$p/subsystem" 2>/dev/null) == */pci ]]; then break; fi
        p=${p%/*}
    done
}
# disk_need SYS_DEVICE DIR: the disk's modules (disk_modules) that the
# kernel of DIR has under that name.  The names come from the stick's
# kernel, and some built-in drivers have neither a .ko nor a modules.builtin
# line (pcieport, a PCIe root port's: module pcieportdrv): those are
# dropped, and said on stderr.  The disk's own driver and its controller's
# never are.
disk_need() {
    local all own m need=""
    all=$(disk_modules "$1" "$2" | sort -u)
    own=$(disk_modules "$1" "$2" own)
    for m in $all; do
        if has_module "$2" "$m"; then
            need+="$m "
        elif grep -qxF -- "$m" <<<"$own"; then
            die "the kernel of $2 has no $m, the disk's own driver: the installed system could not read its disk"
        else
            echo "disk driver $m: its kernel has no module of that name, so the image isn't asked for it" >&2
        fi
    done
    [[ -n $need ]] || die "no driver is known for the disk ($1) that the kernel of $2 has"
    # shellcheck disable=SC2086  # need's words
    printf '%s\n' $need
}
# initramfs_lacks_modules LIST MODULES_BUILTIN MODULE...: each MODULE that
# is neither built in nor a .ko (any compression, - and _ alike) in LIST,
# an initramfs's file list (lsinitrd's paths), as "MODULE.ko".
initramfs_lacks_modules() {
    local list=$1 builtin=$2 m re
    shift 2
    for m in "$@"; do
        builtin_module "$builtin" "$m" && continue
        re=${m//[-_]/[-_]}
        grep -qE "(^|/)$re\.ko(\.[a-z]+)?$" <<<"$list" || echo "$m.ko"
    done
    return 0
}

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

# btrfs_subvolumes FILE: mount.conf's btrfsSubvolumes as MOUNTPOINT:SUBVOLUME
# words, in order, on one line.
btrfs_subvolumes() {
    awk '
        function val(s) { sub(/^[^:]*:[ \t]*/, "", s); sub(/[ \t\r]+$/, "", s); return s }
        /^[^ \t#]/ { on = ($0 ~ /^btrfsSubvolumes:/); next }
        on && /^[ \t]*- mountPoint:/ { mp = val($0); next }
        on && /^[ \t]+subvolume:/ { printf "%s%s:%s", sep, mp, val($0); sep = " " }
        END { print "" }' "$1"
}

# extra_mounts FILE: mount.conf's extraMounts, one per line:
# DEVICE|FS|MOUNTPOINT|OPTIONS|EFI (OPTIONS the flow list joined).
extra_mounts() {
    awk '
        function val(s) { sub(/^[^:]*:[ \t]*/, "", s); sub(/[ \t\r]+$/, "", s); return s }
        function flush() { if (have) printf "%s|%s|%s|%s|%s\n", dev, fs, mp, opt, efi; have = 0; dev = fs = mp = opt = efi = "" }
        /^[^ \t#]/ { flush(); on = ($0 ~ /^extraMounts:/); next }
        !on { next }
        /^[ \t]*- device:/ { flush(); have = 1; dev = val($0); next }
        /^[ \t]+fs:/ { fs = val($0) }
        /^[ \t]+mountPoint:/ { mp = val($0) }
        /^[ \t]+options:/ { o = $0; sub(/^[^\[]*\[/, "", o); sub(/\].*$/, "", o); gsub(/[ \t]/, "", o); opt = o }
        /^[ \t]+efi:/ { efi = val($0) }
        END { flush() }' "$1"
}

# fstab_line DEVICE MOUNTPOINT FS OPTIONS CHECK, crypttab_line NAME DEVICE
# PASSWORD OPTIONS: the fstab module's print_fstab_line and
# print_crypttab_line (Python's "{:41} {:<14} {:<7} {:<10} 0 {}" and
# "{:21} {:<45} {} {}").
fstab_line() { printf '%-41s %-14s %-7s %-10s 0 %s\n' "$1" "$2" "$3" "$4" "$5"; }
crypttab_line() { printf '%-21s %-45s %s %s\n' "$1" "$2" "$3" "$4"; }

# fstab_text ESP_UUID ROOT_MAPPER ROOT_SSD: /etc/fstab: the partitions in
# disk order, the root's btrfs as one line per subvolume (the mount module's
# list, @swap last) with the options the mount module used (check 0 for
# btrfs), the ESP check 2, the swap file (no mount point: "swap",
# defaults), and /tmp on a tmpfs (fstab.conf's tmpOptions ssd) when the
# root's disk is an SSD.
fstab_text() {
    local e mp sv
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
    for e in $SUBVOLS "/swap:$SWAP_SUBVOL"; do
        mp=${e%%:*} sv=${e#*:}
        if [[ $sv == "$SWAP_SUBVOL" ]]; then
            fstab_line "/dev/mapper/$2" "$mp" btrfs "subvol=$sv,$SWAP_OPTS" 0
        else
            fstab_line "/dev/mapper/$2" "$mp" btrfs "subvol=$sv,$BTRFS_OPTS" 0
        fi
    done
    fstab_line /swap/swapfile swap swap defaults 0
    if [[ $3 == yes ]]; then fstab_line tmpfs /tmp tmpfs defaults,noatime,mode=1777 0; fi
}

# crypttab_text ROOT_MAPPER ROOT_UUID: /etc/crypttab: the root's line, none
# (/crypto_keyfile.bin doesn't exist yet when the fstab module runs) and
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
    crypttab_line "$1" "UUID=$2" none luks
}

# initrd_crypttab_text ROOT_MAPPER ROOT_UUID: the initramfs's etc/crypttab,
# as dracut 113 makes it with -H.  It installs install_items (calamares-
# luks.conf's /etc/crypttab, verbatim) before its modules; then the crypt
# module (70crypt/module-setup.sh, host-only) overwrites it with each
# /etc/crypttab line whose device is one of the host's crypto_LUKS devices
# (-ef), comments dropped, PARTUUID=/UUID=/ID= turned into /dev/disk/by-*/
# paths, written as "$_mapper $_dev $_luksfile $_luksoptions" (single
# spaces); no line left, it removes the file.  So: the root's line alone,
# by-uuid, none.
initrd_crypttab_text() { printf '%s /dev/disk/by-uuid/%s none luks\n' "$1" "$2"; }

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
# quiet, resume or splash.  (No swap partition: no resume=.)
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
# the first line whose key (leading #s dropped) is GRUB_SAVEDEFAULT (only
# when FILE has an active GRUB_SAVEDEFAULT line: the root is btrfs),
# GRUB_CMDLINE_LINUX_DEFAULT, GRUB_DISTRIBUTOR or, with CRYPTODISK yes,
# GRUB_ENABLE_CRYPTODISK becomes KEY=VALUE; keys no line had are appended,
# in that order.
grub_default_rewrite() {
    local savedefault=no
    if awk '{ sub(/^[ \t]+/, "") } /^GRUB_SAVEDEFAULT/ { f = 1 } END { exit !f }' "$1"; then savedefault=yes; fi
    awk -v sd="$savedefault" -v cmd="$2" -v dist="$3" -v crypt="$4" '
        BEGIN {
            n = 0
            if (sd == "yes") { k[++n] = "GRUB_SAVEDEFAULT"; v["GRUB_SAVEDEFAULT"] = "false" }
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

# locale_gen_rewrite FILE LOCALE: FILE as the localecfg module leaves
# /etc/locale.gen: unchanged, then a "Locales enabled by Calamares" block
# with each commented-out line for LOCALE (and en_US.UTF-8) that no active
# line has, uncommented, or "# Missing:" where FILE has none.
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

# default_groups FILE: users.conf's defaultGroups names, in order, on one
# line (an entry is "- NAME" or "- name: NAME" with more keys under it).
default_groups() {
    awk '/^[^ \t#]/ { on = ($0 ~ /^defaultGroups:/); next }
         on && /^[ \t]*-[ \t]/ { s = $0; sub(/^[ \t]*-[ \t]*/, "", s); sub(/^name:[ \t]*/, "", s); sub(/[ \t]*(#.*)?$/, "", s); printf "%s%s", sep, s; sep = " " }
         END { print "" }' "$1"
}

# remove_list FILE: packages.conf's "- remove:" names, in order, on one line.
remove_list() {
    awk '/^[ \t]*-[ \t]+remove:/ { on = 1; next } on && /^[ \t]*-[ \t][^ \t]*:/ { on = 0; next } on && /^[ \t]*-[ \t]/ { s = $0; sub(/^[ \t]*-[ \t]*/, "", s); sub(/[ \t]*(#.*)?$/, "", s); gsub(/["\047]/, "", s); printf "%s%s", sep, s; sep = " "; next }
         on && /[^ \t]/ { on = 0 }
         END { print "" }' "$1"
}

# snapper_config_text TEMPLATE: openmamba-postinstall's setup_snapper:
# TEMPLATE with each of its three keys' lines (re.M, ^KEY=.*$) set to
# KEY="VALUE".
snapper_config_text() {
    sed -E 's/^TIMELINE_CREATE=.*$/TIMELINE_CREATE="no"/; s/^NUMBER_LIMIT=.*$/NUMBER_LIMIT="2-10"/; s/^NUMBER_LIMIT_IMPORTANT=.*$/NUMBER_LIMIT_IMPORTANT="4-10"/' "$1"
}

# snapper_sysconfig_text FILE: its SNAPPER_CONFIGS= lines set to "root".
snapper_sysconfig_text() { sed -E 's/^SNAPPER_CONFIGS=.*$/SNAPPER_CONFIGS="root"/' "$1"; }

# ufw_allow_ssh FILE 4|6: FILE (ufw's user.rules or user6.rules) with the
# rule `ufw allow 22/tcp` writes, its tuple and its line, after "### RULES
# ###" (BackShot1's, not the installer's).  Dies if FILE has no such line.
ufw_allow_ssh() {
    awk -v v="$2" '
        { print }
        $0 == "### RULES ###" && !done {
            if (v == 6) { print ""; print "### tuple ### allow tcp 22 ::/0 any ::/0 in"; print "-A ufw6-user-input -p tcp --dport 22 -j ACCEPT" }
            else { print ""; print "### tuple ### allow tcp 22 0.0.0.0/0 any 0.0.0.0/0 in"; print "-A ufw-user-input -p tcp --dport 22 -j ACCEPT" }
            done = 1
        }
        END { exit !done }' "$1" || die "$1 has no \"### RULES ###\" line"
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

# SDDM_PY (run by the live system's python3, FILE USER SESSION): the
# displaymanager module's DMsddm.set_autologin with autologin on:
# configparser (strict=False, case kept) reads sddm.conf, [Autologin] made
# if missing, its User set to USER, its Session to SESSION; written with no
# spaces around "=" (comments lost, as the installer loses them).
SDDM_PY='import configparser, os, sys
path, user, session = sys.argv[1], sys.argv[2], sys.argv[3]
c = configparser.ConfigParser(strict=False)
c.optionxform = str
if os.path.isfile(path):
    c.read(path)
if "Autologin" not in c:
    c.add_section("Autologin")
c.set("Autologin", "User", user)
c.set("Autologin", "Session", session)
with open(path, "w") as f:
    c.write(f, space_around_delimiters=False)'

# HASH_PY (run by the live system's python3, the password on its stdin):
# the users module's SetPasswordJob hash: crypt(password,
# crypt_gensalt(NULL, 0, NULL, 0)), libxcrypt's default method and a random
# salt, as the installer's process computes it on the live system (whose
# libxcrypt is libcrypt.so.1, with crypt_gensalt).
HASH_PY='import ctypes, sys
lc = ctypes.CDLL("libcrypt.so.1")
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
findmnt -rn /sys/firmware/efi/efivars >/dev/null || mount -t efivarfs efivarfs /sys/firmware/efi/efivars
# openmamba-postinstall's sb-setup signs GRUB and the kernels with a new MOK
# when Secure Boot is on (its xxd -p -l4 -s1 of the SecureBoot variable is
# 00000001): not what this script replays.  On refuses, off goes on to an
# install whose openmamba-postinstall doesn't sign; can't tell refuses.
if secure_boot_on "$SB_VAR"; then
    die "Secure Boot is on: openmamba-postinstall's sb-setup would sign GRUB with a new MOK, which this script doesn't replay; turn it off in the firmware"
fi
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
grep -qw btrfs /proc/filesystems || modprobe btrfs 2>/dev/null || true
grep -qw btrfs /proc/filesystems || die "this kernel has no btrfs"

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
(( $(blockdev --getsize64 "$DISK") >= REQUIRED_GIB * 1073741824 )) || die "$DISK is under partition.conf's requiredStorage ($REQUIRED_GIB GiB)"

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
    local left
    set +e
    teardown
    if [[ -n $MAP && -e /dev/mapper/$MAP ]]; then
        left=$(still_mounted "/dev/mapper/$MAP")
        if [[ -n $left ]]; then
            echo "openmamba-bootstrap: /dev/mapper/$MAP is still mounted ($(paste -sd ' ' - <<<"$left")): LUKS $MAP left open" >&2
        else
            cryptsetup close "$MAP" || echo "openmamba-bootstrap: cryptsetup close $MAP failed: LUKS $MAP left open" >&2
        fi
    fi
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "openmamba-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-openmamba "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
SQFS=$W/iso/LiveOS/squashfs.img
[[ -f $SQFS ]] || die "$ISO has no LiveOS/squashfs.img"
mount -t squashfs -o loop,ro "$SQFS" "$W/lower"
SQ=$W/lower L=$W/live
[[ -f $SQ/usr/lib/os-release && -d $SQ/etc/calamares ]] || die "the ISO's squashfs isn't a live root with Calamares"
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
osr=$L/usr/lib/os-release
grep -qx 'ID=openmamba' "$osr" && grep -qx "VERSION_ID=\"$OS_VERSION_ID\"" "$osr" ||
    die "the ISO's live root isn't openmamba $OS_VERSION_ID (/usr/lib/os-release)"
CAL=$L/etc/calamares
MODS=$CAL/modules
BRAND=$CAL/branding/openmamba/branding.desc
PYMODS=$SQ/usr/lib64/calamares/modules
for f in "$CAL/settings.conf" "$BRAND"; do [[ -f $f ]] || die "the live root has no ${f#"$W"/*/}"; done
# shellcheck source=/dev/null
echo "image: $(. "$osr" && echo "$PRETTY_NAME")"
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
# The live session's boot medium, where unpackfs.conf's source is.
mkdir -p "$L/run/initramfs/live"; mount --bind "$W/iso" "$L/run/initramfs/live"
live() { chroot "$L" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
for t in sfdisk wipefs mkfs.fat mkfs.btrfs btrfs cryptsetup rsync chattr mkswap systemd-machine-id-setup mktemp python3 strings efibootmgr; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done

# --- What only the ISO can tell: its installer's settings, as replayed below -----------
# Each one stops the run when the ISO differs from what
# docs/design/openmamba.md was written from.
step "checking the installer's settings against what this script replays"
conf() { [[ -f $MODS/$1 ]] || die "the live root has no /etc/calamares/modules/$1"; grep -v '^[[:space:]]*#' "$MODS/$1"; }
has() { local c; c=$(conf "$1"); grep -qE "$2" <<<"$c" || die "/etc/calamares/modules/$1 has no line like /$2/: the installer isn't the one this script replays"; }
lacks() { local c; c=$(conf "$1"); ! grep -qE "$2" <<<"$c" || die "/etc/calamares/modules/$1 sets /$2/: the installer isn't the one this script replays"; }
seq_got=$(exec_sequence "$CAL/settings.conf")
[[ $seq_got == "$EXEC_SEQUENCE" ]] || die "settings.conf's exec sequence is \"$seq_got\", not \"$EXEC_SEQUENCE\""
grep -qE '^branding:[[:space:]]*openmamba[[:space:]]*$' "$CAL/settings.conf" || die "settings.conf's branding isn't openmamba"
grep -qE '^dont-chroot:[[:space:]]*false' "$CAL/settings.conf" || die "settings.conf's dont-chroot isn't false"
grep -qE '^oem-setup:[[:space:]]*false' "$CAL/settings.conf" || die "settings.conf's oem-setup isn't false"
brand=$(sed -n 's/^[[:space:]]*bootloaderEntryName:[[:space:]]*//p' "$BRAND" | sed 's/[[:space:]]*$//; s/^"\(.*\)"$/\1/')
[[ $brand == "$DISTRIBUTOR" ]] || die "the branding's bootloaderEntryName is \"$brand\", not \"$DISTRIBUTOR\""
while IFS=: read -r m s; do
    got=$(sha256sum "$PYMODS/$m/main.py" 2>/dev/null | awk '{ print $1 }')
    [[ $got == "$s" ]] || die "the live root's calamares module $m (main.py) isn't the one this script replays (sha256 ${got:-none})"
done <<<"$MODULE_SUMS"
while IFS=: read -r f s; do
    got=$(sha256sum "$SQ/$f" 2>/dev/null | awk '{ print $1 }')
    [[ $got == "$s" ]] || die "the image's /$f isn't the one this script was written for (sha256 ${got:-none})"
done <<<"$IMAGE_SUMS"
# The C++ modules' and kpmcore's versions: the sources this script was
# written from.
[[ -f $SQ/usr/lib64/libcalamares.so.3.4.3 ]] || die "the live root's libcalamares isn't 3.4.3"
kpm=$(cd "$L" && find usr/lib64 -maxdepth 1 -name 'libkpmcore.so.*.*.*' -type f 2>/dev/null | head -n 1 || true)
[[ $kpm == usr/lib64/libkpmcore.so.26.08.3 ]] || die "the live root's libkpmcore is \"${kpm:-none}\", not 26.08.3"
# kpmcore's LUKS arguments.  The library's sha256 (IMAGE_SUMS) pins the
# build whose FS::luks::create (LUKS1) was disassembled: its QStringLiterals
# are cryptsetup -s 512 --batch-mode --force-password --type luks1
# luksFormat DEVICE, then cryptsetup open DEVICE luks-<UUID>, both with
# the passphrase and a newline on stdin; --use-random, --sector-size 4096,
# --key-size 512, --hash sha512 and --pbkdf are FS::luks2::create's only.
# Its strings (UTF-16, each kept once however many functions use it) can't
# tell which class uses which, so they are only checked to be the ones
# verified, in the same order: luks.cpp's luksFormat strings, then
# luks2.cpp's (-s, 512 and --force-password are pooled elsewhere).
kstr=$(live strings -a -el "/$kpm")
kluks=$(awk '$0 == "--batch-mode" { on = 1 } on { print } on && $0 == "--pbkdf" { exit }' <<<"$kstr" | paste -sd ' ' -)
echo "kpmcore's LUKS strings: $kluks"
[[ $kluks == "$KPM_LUKS_STRINGS" ]] ||
    die "kpmcore's LUKS strings are \"$kluks\", not \"$KPM_LUKS_STRINGS\": read its luks (LUKS1) class again"
for m in luksbootkeyfile.conf dracutlukscfg.conf localecfg.conf networkcfg.conf hwclock.conf plymouthcfg.conf; do
    [[ ! -e $MODS/$m ]] || die "the live root has /etc/calamares/modules/$m: its settings aren't the defaults this script replays"
done
has partition.conf '^efi:[[:space:]]*$'
has partition.conf '^[[:space:]]+mountPoint:[[:space:]]*"/boot/efi"'
has partition.conf '^[[:space:]]+recommendedSize:[[:space:]]*300MiB[[:space:]]*$'
has partition.conf '^[[:space:]]+label:[[:space:]]*"EFI"'
has partition.conf '^luksGeneration:[[:space:]]*luks1[[:space:]]*$'
has partition.conf '^initialSwapChoice:[[:space:]]*file[[:space:]]*$'
has partition.conf '^initialPartitioningChoice:[[:space:]]*none'
has partition.conf '^defaultFileSystemType:[[:space:]]*"btrfs"'
lacks partition.conf '^(partitionLayout|defaultPartitionTableType|efiSystemPartition[A-Za-z]*|enableLuksAutomatedPartitioning|swapPartitionName):'
[[ $(mount_options_of "$MODS/mount.conf" default) == "options=defaults ssd= hdd=" ]] || die "mount.conf's default mountOptions aren't defaults"
[[ $(mount_options_of "$MODS/mount.conf" efi) == "options=$ESP_OPTS ssd= hdd=" ]] || die "mount.conf's efi mountOptions aren't $ESP_OPTS"
[[ $(mount_options_of "$MODS/mount.conf" btrfs) == "options=$BTRFS_OPTS ssd= hdd=" ]] || die "mount.conf's btrfs mountOptions aren't $BTRFS_OPTS (no ssd or hdd options)"
[[ $(mount_options_of "$MODS/mount.conf" btrfs_swap) == "options=$SWAP_OPTS ssd= hdd=" ]] || die "mount.conf's btrfs_swap mountOptions aren't $SWAP_OPTS"
[[ $(btrfs_subvolumes "$MODS/mount.conf") == "$SUBVOLS" ]] || die "mount.conf's btrfsSubvolumes are \"$(btrfs_subvolumes "$MODS/mount.conf")\", not \"$SUBVOLS\""
has mount.conf "^btrfsSwapSubvol:[[:space:]]*${SWAP_SUBVOL}[[:space:]]*$"
xm=$(extra_mounts "$MODS/mount.conf" | paste -sd ' ' -)
[[ $xm == "proc|proc|/proc|| sys|sysfs|/sys|| /dev||/dev|bind| /run||/run|bind| /run/udev||/run/udev|bind| efivarfs|efivarfs|/sys/firmware/efi/efivars||true" ]] ||
    die "mount.conf's extraMounts aren't the ones this script replays: $xm"
has fstab.conf '^crypttabOptions:[[:space:]]*luks[[:space:]]*$'
has fstab.conf '^[[:space:]]+tmpfs:[[:space:]]*true'
has fstab.conf '^[[:space:]]+options:[[:space:]]*"defaults,noatime,mode=1777"'
has unpackfs.conf 'source:[[:space:]]*"/run/initramfs/live/LiveOS/squashfs.img"'
has unpackfs.conf 'sourcefs:[[:space:]]*"squashfs"'
lacks unpackfs.conf '(exclude|excludeFile):'
has machineid.conf '^systemd:[[:space:]]*true'
has machineid.conf '^systemd-style:[[:space:]]*uuid'
has machineid.conf '^dbus:[[:space:]]*true'
has machineid.conf '^dbus-symlink:[[:space:]]*true'
has machineid.conf '^entropy-copy:[[:space:]]*false'
has machineid.conf '^[[:space:]]+- /var/lib/urandom/random-seed'
has machineid.conf '^[[:space:]]+- /var/lib/systemd/random-seed'
[[ $(conf machineid.conf | grep -cE '^[[:space:]]+- /') == 2 ]] || die "machineid.conf has other entropy-files"
has locale.conf '^region:[[:space:]]*"Europe"'
has locale.conf '^zone:[[:space:]]*"London"'
has keyboard.conf '^xOrgConfFileName:[[:space:]]*"/etc/X11/xorg.conf.d/00-keyboard.conf"'
has keyboard.conf '^convertedKeymapPath:[[:space:]]*"/usr/share/X11/xkb"'
lacks keyboard.conf '^(useLocale1|writeEtcDefaultKeyboard):'
has luksopenswaphookcfg.conf '^configFilePath:[[:space:]]*/etc/openswap.conf'
has users.conf '^setRootPassword:[[:space:]]*true'
has users.conf '^doReusePassword:[[:space:]]*true'
has users.conf '^doAutologin:[[:space:]]*true'
has users.conf '^sudoersConfigureWithGroup:[[:space:]]*false'
has users.conf '^[[:space:]]+shell:[[:space:]]*/bin/bash'
has users.conf '^[[:space:]]+home_permissions:[[:space:]]*"o700"'
has users.conf '^[[:space:]]+location:[[:space:]]*EtcFile'
has users.conf '^[[:space:]]+writeHostsFile:[[:space:]]*true'
lacks users.conf '^(sudoersGroup|autologinGroup|userShell|setHostname|writeHostsFile):|^[[:space:]]+home_umask:'
groups_got=$(default_groups "$MODS/users.conf")
[[ $groups_got == "$GROUPS_WANTED" ]] || die "users.conf's defaultGroups are \"$groups_got\", not \"$GROUPS_WANTED\""
has displaymanager.conf '^basicSetup:[[:space:]]*false'
has displaymanager.conf '^sysconfigSetup:[[:space:]]*false'
has displaymanager.conf '^[[:space:]]+configuration_file:[[:space:]]*"/etc/sddm.conf"'
lacks displaymanager.conf '^defaultDesktopEnvironment:'
has services-systemd.conf '^units:[[:space:]]*\[[[:space:]]*\]'
has dracut.conf '^options:[[:space:]]*\[[[:space:]]*"-f",[[:space:]]*"-H"[[:space:]]*\]'
has packages.conf '^backend:[[:space:]]*dnf5'
has packages.conf '^update_db:[[:space:]]*false'
has packages.conf '^update_system:[[:space:]]*false'
lacks packages.conf '^[[:space:]]*-[[:space:]]+(try_remove|install|try_install|localInstall|source):'
rm_got=$(remove_list "$MODS/packages.conf")
[[ $rm_got == "$REMOVE" ]] || die "packages.conf's remove is \"$rm_got\", not \"$REMOVE\""
has grubcfg.conf '^overwrite:[[:space:]]*false'
has grubcfg.conf '^prefer_grub_d:[[:space:]]*false'
has grubcfg.conf '^keep_distributor:[[:space:]]*false'
has grubcfg.conf '^always_use_defaults:[[:space:]]*false'
has grubcfg.conf '^kernel_params:[[:space:]]*\["quiet"\]'
has bootloader.conf '^efiBootLoader:[[:space:]]*"grub"'
has bootloader.conf '^installEFIFallback:[[:space:]]*true'
has bootloader.conf '^installHybridGRUB:[[:space:]]*false'
has bootloader.conf '^grubInstall:[[:space:]]*"grub-install"'
has bootloader.conf '^grubMkconfig:[[:space:]]*"grub-mkconfig"'
has bootloader.conf '^grubCfg:[[:space:]]*"/boot/grub/grub.cfg"'
lacks bootloader.conf '^(efiBootloaderId|efiBootLoaderVar):'
# What the installer's live session would find: an /etc/locale.gen
# (localecfg rewrites it and runs locale-gen), no converted keymap for us
# (the keyboard module's legacy keymap us).
[[ -f $L/etc/locale.gen ]] || die "the live root has no /etc/locale.gen: localecfg would run no locale-gen"
[[ ! -e $L/usr/share/X11/xkb/us.map && ! -e $L/usr/share/X11/xkb/us.map.gz ]] || die "the live root has a converted keymap us.map: the keyboard module would take it"
grep -qE '^SELINUX=disabled' "$L/etc/selinux/config" 2>/dev/null || die "the live root's SELinux isn't disabled: the mount module's chcon would label the mount points"
# The disk's drivers (the stick's sysfs names them: nvme, virtio_blk, ...),
# dm_crypt and btrfs, in the image's kernel; the initramfs is checked for
# them after dracut -H.
IMODS=$SQ/usr/lib/modules/$KVER
[[ -f $IMODS/modules.builtin ]] || die "the image has no /usr/lib/modules/$KVER/modules.builtin (which disk drivers are built in)"
need=$(disk_need "/sys/block/${DISK##*/}/device" "$IMODS")
for m in dm_crypt btrfs; do
    has_module "$IMODS" "$m" || die "the image's kernel $KVER has no $m, which its root needs"
done
# shellcheck disable=SC2086  # need's words
need=$(printf '%s\n' $need dm_crypt btrfs | sort -u)
echo "disk drivers, all in kernel $KVER: $(paste -sd ' ' - <<<"$need")"

# --- partition: erase, the table, LUKS1, the file systems ------------------------------
# The erased partitions' PARTUUIDs, for the NVRAM's stale entries.
old_partuuids=$(lsblk -rno PARTUUID "$DISK" 2>/dev/null | tr 'A-F' 'a-f' | grep -E '^[0-9a-f-]+$' | sort -u | paste -sd ' ' - || true)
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
live mkfs.btrfs --force "/dev/mapper/$MAP" >/dev/null
udevadm settle
ESP_UUID=$(blkid -s UUID -o value "$ESP")
[[ -n $ESP_UUID ]] || die "no UUID for $ESP"

# --- mount ------------------------------------------------------------------------------
# The partitions, sorted by mount point (/, /boot/efi), then mount.conf's
# extraMounts, sorted, then the EFI one.  The btrfs root: mounted whole, the
# subvolumes made (mount.conf's, then @swap for the swap file), unmounted,
# then each subvolume mounted at its place.  The mount point is
# tempfile.mkdtemp's.
ssd=$(disk_ssd /sys/block "$(fstab_module_disk "$ROOTP")")
echo "mount module: btrfs $BTRFS_OPTS, @swap $SWAP_OPTS, /boot/efi $ESP_OPTS; fstab module: $(fstab_module_disk "$ROOTP") ssd=$ssd"
TL=$(live mktemp -d /tmp/calamares-root-XXXXXXXX)
T=$L$TL
step "mounting the target at $TL"
mount -t btrfs -o "$BTRFS_OPTS" "/dev/mapper/$MAP" "$T"
for e in $SUBVOLS "/swap:$SWAP_SUBVOL"; do live btrfs subvolume create "$TL${e#*:}" >/dev/null; done
umount "$T"
for e in $SUBVOLS "/swap:$SWAP_SUBVOL"; do
    mp=${e%%:*} sv=${e#*:} o=$BTRFS_OPTS
    [[ $sv != "$SWAP_SUBVOL" ]] || o=$SWAP_OPTS
    mkdir -p "$T$mp"
    mount -t btrfs -o "subvol=$sv,$o" "/dev/mapper/$MAP" "$T$mp"
done
mkdir -p "$T/boot/efi"
mount -t vfat -o "$ESP_OPTS" "$ESP" "$T/boot/efi"
mkdir -p "$T/dev"; mount -o bind /dev "$T/dev"
mkdir -p "$T/proc"; mount -t proc -o defaults proc "$T/proc"
mkdir -p "$T/run"; mount -o bind "$L/run" "$T/run"
if [[ -d $L/run/udev ]]; then mkdir -p "$T/run/udev"; mount -o bind "$L/run/udev" "$T/run/udev"; fi
mkdir -p "$T/sys"; mount -t sysfs -o defaults sys "$T/sys"
mount -t efivarfs -o defaults efivarfs "$T/sys/firmware/efi/efivars"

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
# the packages module and openmamba-postinstall have run.
TR=$(realpath "$T")
WRITE_FILES="etc/fstab etc/crypttab etc/locale.gen etc/locale.conf etc/default/locale etc/timezone etc/hostname etc/hosts
    etc/vconsole.conf etc/X11/xorg.conf.d/00-keyboard.conf etc/default/keyboard etc/default/grub
    etc/dracut.conf.d/calamares-luks.conf root/tester-password crypto_keyfile.bin var/lib/systemd/random-seed
    var/lib/urandom/random-seed swap/swapfile etc/snapper/configs/root etc/sysconfig/snapper usr/bin/os-prober
    root/.ssh/authorized_keys etc/ssh/sshd_config etc/ssh/ssh_host_ed25519_key etc/ssh/ssh_host_ed25519_key.pub
    etc/ufw/user.rules etc/ufw/user6.rules etc/resolv.conf"
WRITE_DIRS="etc etc/default etc/ssh root root/.ssh etc/X11/xorg.conf.d etc/dracut.conf.d etc/snapper etc/snapper/configs
    etc/sysconfig etc/ufw etc/NetworkManager/system-connections var/lib var/lib/dbus var/lib/systemd var/lib/urandom
    swap boot boot/efi"
check_writes() {
    local f r
    for f in $WRITE_FILES $WRITE_DIRS; do
        r=$(realpath -m -- "$T/$f") || die "the image's /$f doesn't resolve (a link loop?)"
        [[ $r == "$TR"/* ]] || die "the image's /$f resolves to $r, outside the target"
    done
}
check_writes
# The commands the installer runs in the target: Calamares's runner keeps
# the session's environment (LANG) and sets LC_ALL=C.
in_root() { chroot "$T" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root LANG="$SESSION_LANG" LC_ALL=C "$@"; }
# module_call CMD...: a Python module's target_env_call: its exit status
# ignored (reported).
module_call() { local rc=0; in_root "$@" || rc=$?; [[ $rc == 0 ]] || echo "    ($*: exit $rc, ignored, as target_env_call ignores it)"; }
kvers=("$T"/usr/lib/modules/*/)
[[ ${#kvers[@]} -eq 1 && ${kvers[0]} == "$T/usr/lib/modules/$KVER/" ]] || die "the image's kernels in /usr/lib/modules aren't just $KVER"
[[ -s $T/boot/vmlinuz-$KVER ]] || die "the image's /boot has no vmlinuz-$KVER"
[[ ! -e $T/crypto_keyfile.bin && ! -e $T/etc/crypttab ]] || die "the image has a /crypto_keyfile.bin or an /etc/crypttab: the fstab module's crypttab would differ"
[[ $(readlink "$T/etc/resolv.conf") == ../run/systemd/resolve/stub-resolv.conf ]] || die "the image's /etc/resolv.conf isn't the link to systemd-resolved's stub"
[[ -z $(find "$T/boot/efi" -mindepth 1 -print -quit) ]] || die "the image's /boot/efi isn't empty"
[[ -x $T/usr/bin/sddm ]] || die "the image has no sddm"
for d in slim lightdm gdm mdm lxdm greetd; do
    [[ ! -e $T/usr/bin/$d && ! -e $T/usr/sbin/$d ]] || die "the image has $d too: the displaymanager module would set it up"
done
[[ -x $T/usr/bin/startplasma-x11 || -f $T/usr/share/xsessions/plasma.desktop || -f $T/usr/share/wayland-sessions/plasma.desktop ]] ||
    die "the image has no Plasma session: the displaymanager module's first desktop wouldn't be plasma"
[[ -x $T/usr/bin/plymouth && -x $T/usr/bin/dracut ]] || die "the image has no plymouth or dracut (grubcfg's splash, rd.luks.uuid)"
[[ ! -e $T/etc/mkinitcpio.conf ]] || die "the image has an /etc/mkinitcpio.conf: grubcfg might add a key file parameter"
[[ -x $T/usr/bin/os-prober ]] || die "the image has no /usr/bin/os-prober to keep quiet"
grep -qx 'GRUB_DISABLE_OS_PROBER=false' "$T/etc/default/grub" || die "the image's /etc/default/grub doesn't run os-prober"
for g in $GROUPS_WANTED; do
    grep -q "^$g:" "$T/etc/group" || die "the image has no group $g: the users module would add it (this script doesn't)"
done
for u in sshd.socket avahi-daemon.service NetworkManager.service ufw.service; do
    in_root systemctl is-enabled -q "$u" || die "the image's $u isn't enabled"
done
grep -qx 'ENABLED=yes' "$T/etc/ufw/ufw.conf" || die "the image's ufw isn't enabled"
! grep -qiE '^[[:space:]]*Include' "$T/etc/ssh/sshd_config" || die "the image's sshd_config has an Include"
[[ -f $T/usr/share/snapper/config-templates/default && -f $T/etc/sysconfig/snapper ]] || die "the image has no snapper template or /etc/sysconfig/snapper"
grep -qx 'SNAPPER_CONFIGS=""' "$T/etc/sysconfig/snapper" || die "the image's /etc/sysconfig/snapper has snapper configs already"
[[ ! -e $T/etc/snapper/configs/root ]] || die "the image has a snapper config root already"
[[ -d $T/.snapshots ]] || die "no /.snapshots (the @snapshots subvolume) in the target"
[[ -d $T/home/$LIVE_USER ]] || die "the image has no /home/$LIVE_USER (live-user-environment's scriptlet removes it)"
if [[ ! -e $T/usr/share/mambabase/mambabase-autostart.desktop ]]; then
    echo "note: the image has no /usr/share/mambabase/mambabase-autostart.desktop: openmamba-postinstall's link to it dangles"
fi

# --- machineid --------------------------------------------------------------------------
step "machineid, fstab (the swap file), the time zone, the keyboard, the locale"
# The module's removals, then each entropy file anew (entropy-copy false:
# the kernel's poolsize bytes, at least 512, written by QFile under umask
# 022: mode 644), systemd-machine-id-setup on the live system, then the
# D-Bus link in the target.
rm -f "$T/var/lib/urandom/random-seed" "$T/var/lib/systemd/random-seed" "$T/var/lib/dbus/machine-id" "$T/etc/machine-id"
pool=$(urandom_pool_size /proc/sys/kernel/random/poolsize)
for f in var/lib/urandom/random-seed var/lib/systemd/random-seed; do
    mkdir -p "$(dirname "$T/$f")"
    head -c "$pool" /dev/urandom >"$T/$f"
done
live systemd-machine-id-setup --root="$TL" >/dev/null
[[ -s $T/etc/machine-id ]] || die "systemd-machine-id-setup made no /etc/machine-id"
mkdir -p "$T/var/lib/dbus"
in_root ln -sf /etc/machine-id /var/lib/dbus/machine-id

# --- fstab ------------------------------------------------------------------------------
# The swap file first (on btrfs: in /swap, chattr +C +m on the live system,
# 512 MiB of zeros, mode 600, mkswap on the live system), then fstab,
# crypttab (no key file yet: none), the mount points.
: >"$T/swap/swapfile"
live chattr +C +m "$TL/swap/swapfile"
dd if=/dev/zero of="$T/swap/swapfile" bs=16384 count=$((SWAP_MIB * 64)) status=none
chmod 600 "$T/swap/swapfile"
live mkswap "$TL/swap/swapfile" >/dev/null
fstab_text "$ESP_UUID" "$MAP" "$ssd" >"$T/etc/fstab"
crypttab_text "$MAP" "$LUKS_UUID" >"$T/etc/crypttab"
# create_mount_points: the partitions' (/, /boot/efi), there already.
mkdir -p "$T/" "$T/boot/efi"
sed 's/^/    /' "$T/etc/fstab" | grep -v '^    #'
sed 's/^/    /' "$T/etc/crypttab" | grep -v '^    #'

# --- locale (the time zone), keyboard, localecfg -----------------------------------------------
[[ -e $T/usr/share/zoneinfo/$TZONE ]] || die "the image has no zoneinfo for $TZONE"
in_root rm -f /etc/localtime
in_root ln -s "/usr/share/zoneinfo/$TZONE" /etc/localtime
echo "$TZONE" >"$T/etc/timezone"
# keyboard: the module's three writes, in its order: vconsole.conf (the
# image's own file; its KEYMAP line rewritten), the X.org file, then
# /etc/default/keyboard from its template.  The model is pc105, the
# keyboard page's default.
vconsole_rewrite "$T/etc/vconsole.conf" us >"$W/vconsole.conf"
cat "$W/vconsole.conf" >"$T/etc/vconsole.conf"
mkdir -p "$T/etc/X11/xorg.conf.d"
x11_keyboard_text us >"$T/etc/X11/xorg.conf.d/00-keyboard.conf"
default_keyboard_text pc105 us >"$T/etc/default/keyboard"
# localecfg: the live system has an /etc/locale.gen, so the target's is
# rewritten (the Calamares block added) and locale-gen runs; then
# /etc/locale.conf and, /etc/default being there, /etc/default/locale.
locale_gen_rewrite "$T/etc/locale.gen" "$LOCALE" >"$W/locale.gen"
cat "$W/locale.gen" >"$T/etc/locale.gen"
module_call locale-gen | tail -n 3 | sed 's/^/    /'
locale_conf_text "$LOCALE" >"$T/etc/locale.conf"
locale_conf_text "$LOCALE" >"$T/etc/default/locale"

# --- luksbootkeyfile, luksopenswaphookcfg, dracutlukscfg, plymouthcfg ------------------------
step "luksbootkeyfile: /crypto_keyfile.bin in a second key slot; dracutlukscfg"
(umask 077; head -c "$KEYFILE_BYTES" /dev/urandom >"$T/crypto_keyfile.bin")
[[ $(stat -c %a.%s "$T/crypto_keyfile.bin") == 600.$KEYFILE_BYTES ]] || die "/crypto_keyfile.bin isn't mode 600, $KEYFILE_BYTES bytes"
in_root cryptsetup luksAddKey --key-file=- "$ROOTP" /crypto_keyfile.bin <"$KEY"
in_root cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin "$ROOTP" || die "/crypto_keyfile.bin doesn't open $ROOTP"
# luksopenswaphookcfg: no swap partition, nothing written.
mkdir -p "$T/etc/dracut.conf.d"
dracut_luks_text >"$T/etc/dracut.conf.d/calamares-luks.conf"
# plymouthcfg: no plymouth_theme set, nothing done.

# --- users ------------------------------------------------------------------------------
step "users: $USERNAME (root the same password, hashed apart), host name $HOST"
# SetupGroupsJob (every group is in the image: checked above), CreateUserJob
# (home_permissions o700: UMASK=077), SetPasswordJob for the user and root,
# SetHostNameJob.  No sudoers job (no sudoersGroup).
in_root useradd -m -U -s /bin/bash -c "$USERNAME" -K UMASK=077 "$USERNAME"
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

# --- displaymanager, networkcfg, hwclock, services-systemd ----------------------------------
step "displaymanager (sddm), networkcfg, hwclock"
live python3 -I -c "$SDDM_PY" "$TL/etc/sddm.conf" "$USERNAME" "$SESSION"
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
# services-systemd: units: [], nothing.

# --- dracut -----------------------------------------------------------------------------
step "dracut -f -H --kver $KVER"
in_root dracut -f -H --kver "$KVER"
IMG=/boot/initramfs-$KVER.img
[[ -s $T$IMG ]] || die "dracut made no $IMG"
initrd_list=$(in_root lsinitrd "$IMG" | sed -E 's/ -> .*//; s/.* //; s|^\./||') || die "the target's lsinitrd can't list $IMG"
grep -qx 'crypto_keyfile.bin' <<<"$initrd_list" || die "the initramfs has no crypto_keyfile.bin (calamares-luks.conf)"
grep -qx 'etc/crypttab' <<<"$initrd_list" ||
    die "the initramfs has no etc/crypttab: dracut's crypt module matched no /etc/crypttab line to the root's LUKS device (/dev/disk/by-uuid/$LUKS_UUID missing?) and removed calamares-luks.conf's copy"
initrd_mods=$(in_root lsinitrd -m "$IMG") || die "the target's lsinitrd can't read $IMG's dracut modules"
grep -qx systemd <<<"$initrd_mods" || die "the initramfs has no systemd module"
grep -qxE 'crypt|systemd-cryptsetup' <<<"$initrd_mods" || die "the initramfs has no crypt or systemd-cryptsetup module"
ict=$(in_root lsinitrd -f etc/crypttab "$IMG") || die "the target's lsinitrd can't read etc/crypttab from $IMG"
ict_want=$(initrd_crypttab_text "$MAP" "$LUKS_UUID")
[[ $ict == "$ict_want" ]] ||
    die "the initramfs's etc/crypttab isn't dracut -H's rewrite of the fstab module's line ($ict_want): $(paste -sd '|' - <<<"$ict")"
echo "initramfs: $IMG has $ict_want: the initramfs asks for the passphrase ($(stat -c %a "$T$IMG"))"
# shellcheck disable=SC2086  # need's words
drv_missing=$(initramfs_lacks_modules "$initrd_list" "$T/usr/lib/modules/$KVER/modules.builtin" $need)
[[ -z $drv_missing ]] || die "$IMG lacks drivers a boot from $DISK needs: $(paste -sd ' ' - <<<"$drv_missing") (dracut -H run on another disk?)"
echo "initramfs: $IMG has the drivers (or the kernel has them built in): $(paste -sd ' ' - <<<"$need")"

# --- packages ---------------------------------------------------------------------------
step "packages (remove: $REMOVE)"
# One dnf5 call, offline; its exit status ignored (the module's dnf5
# backend).  live-user-environment's %postun removes the live user and its
# home.
# shellcheck disable=SC2086
in_root dnf5 '--disablerepo=*' -C -y remove $REMOVE </dev/null >"$W/packages.out" 2>&1 ||
    { tail -n 20 "$W/packages.out"; echo "dnf5 remove failed (ignored, as the installer does)"; }
grep -E '^(Removing|Remov|Transaction|Nothing|Running scriptlet)' "$W/packages.out" | head -n 20 | sed 's/^/    /' || true

# --- grubcfg ----------------------------------------------------------------------------
step "grubcfg, the boot loader"
plymouth=no; in_root sh -c 'which plymouth' >/dev/null 2>&1 && plymouth=yes
sdnaming=no; in_root sh -c 'which dracut' >/dev/null 2>&1 && sdnaming=yes
# shellcheck disable=SC2046
cmdline=$(grub_cmdline "$LUKS_UUID" "$MAP" "$plymouth" "$sdnaming" $(grub_default_params "$T/etc/default/grub"))
grub_default_rewrite "$T/etc/default/grub" "$cmdline" "$DISTRIBUTOR" yes >"$W/grub.default"
cat "$W/grub.default" >"$T/etc/default/grub"
grep -E '^GRUB_(CMDLINE_LINUX_DEFAULT|DISTRIBUTOR|ENABLE_CRYPTODISK|SAVEDEFAULT)=' "$T/etc/default/grub" | sed 's/^/    /'

# --- bootloader -------------------------------------------------------------------------
# Not the installer's: earlier runs' entries and the erased partitions' go.
nvram=$(live efibootmgr -v) || die "efibootmgr -v failed"
# shellcheck disable=SC2086  # old_partuuids' words
while IFS=$'\t' read -r n lbl; do
    echo "NVRAM: deleting Boot$n ($lbl)"
    live efibootmgr -q -b "$n" -B || die "can't delete Boot$n"
done < <(stale_entries "$EFI_ID" $old_partuuids <<<"$nvram")
in_root grub-install --target=x86_64-efi --efi-directory=/boot/efi "--bootloader-id=$EFI_ID" --force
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
# grub-mkconfig, with os-prober a no-op (not the installer's): the target's
# /usr/bin/os-prober covered by an empty script until openmamba-postinstall's
# update-grub has run.
printf '#!/bin/sh\nexit 0\n' >"$W/os-prober"
chmod 755 "$W/os-prober"
mount --bind "$W/os-prober" "$T/usr/bin/os-prober"
in_root grub-mkconfig -o /boot/grub/grub.cfg 2>/dev/null
nodash=${LUKS_UUID//-/}
grep -aqE "cryptomount -u ($nodash|$LUKS_UUID)" "$efi_dir/$EFI_ID/grubx64.efi" ||
    die "EFI/$EFI_ID/grubx64.efi (grub-install's image) doesn't open the root's volume (cryptomount -u)"
partuuid=$(blkid -s PARTUUID -o value "$ESP")
nvram=$(live efibootmgr -v) || die "efibootmgr -v failed"
grep -iF "\\EFI\\$EFI_ID\\grubx64.efi" <<<"$nvram" | grep -i "$partuuid" >/dev/null ||
    die "grub-install made no NVRAM entry for EFI/$EFI_ID/grubx64.efi on $ESP ($partuuid)"

# --- openmamba-postinstall ---------------------------------------------------------------
step "openmamba-postinstall: /, sb-setup, $USERNAME's home, snapper, update-grub"
module_call chmod 0755 /
# Its two rm -f take their globs literally (no shell): they remove nothing.
module_call rm -f '/var/lib/bluetooth/*/config'
module_call rm -f '/etc/ssh/ssh_host_*'
module_call sb-setup | sed 's/^/    /'
module_call cp -r /etc/skel/. "/home/$USERNAME"
module_call chmod 0711 "/home/$USERNAME"
module_call mkdir -p "/home/$USERNAME/.config/autostart"
module_call ln -s /usr/share/mambabase/mambabase-autostart.desktop "/home/$USERNAME/.config/autostart/mambabase.desktop"
module_call chown -R "$USERNAME:users" "/home/$USERNAME"
module_call chown -R "$USERNAME:users" "/home/$USERNAME/.config"
# The root is btrfs: setup_snapper (its file writes from the installer's
# process, under umask 022).
mkdir -p "$T/etc/snapper/configs"
snapper_config_text "$T/usr/share/snapper/config-templates/default" >"$T/etc/snapper/configs/root"
chmod 640 "$T/etc/snapper/configs/root"
snapper_sysconfig_text "$T/etc/sysconfig/snapper" >"$W/snapper.sysconfig"
cat "$W/snapper.sysconfig" >"$T/etc/sysconfig/snapper"
module_call chmod 0750 /.snapshots
module_call systemctl enable snapper-cleanup.timer 2>/dev/null
module_call snapper --no-dbus -c root create -d 'after installation' -u important=yes
module_call update-grub
umount "$T/usr/bin/os-prober"
grep -q '^[[:space:]]*linux[[:space:]]' "$T/boot/grub/grub.cfg" || die "/boot/grub/grub.cfg boots no kernel"
grep -qE "^[[:space:]]*cryptomount -u ($nodash|$LUKS_UUID)" "$T/boot/grub/grub.cfg" || die "/boot/grub/grub.cfg has no cryptomount for the root's volume"
! grep -q '^[[:space:]]*menuentry .*(on /dev/' "$T/boot/grub/grub.cfg" ||
    die "/boot/grub/grub.cfg lists another disk's system (os-prober ran)"
in_root snapper --no-dbus -c root list | sed 's/^/    /'
check_writes

# --- BackShot1's SSH ---------------------------------------------------------------------
step "SSH for BackShot1: root by key, the fixed host key, ufw letting in 22/tcp"
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
# At the top of sshd_config (no Include: sshd keeps the first value), as
# bs1-adopt's allow_root_key_login writes it, which then leaves it alone;
# written through, so its mode and owner stay.
{ printf '# BackShot1\nPermitRootLogin prohibit-password\n'; cat "$T/etc/ssh/sshd_config"; } >"$W/sshd_config"
cat "$W/sshd_config" >"$T/etc/ssh/sshd_config"
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
# The other host keys: sshdgenkeys.service makes them at the first boot.
# ufw (on, input DROP): the rule `ufw allow 22/tcp` writes, in its files
# (ufw itself isn't run here: it would load the rule into this system's
# netfilter).
ufw_allow_ssh "$T/etc/ufw/user.rules" 4 >"$W/user.rules"
cat "$W/user.rules" >"$T/etc/ufw/user.rules"
ufw_allow_ssh "$T/etc/ufw/user6.rules" 6 >"$W/user6.rules"
cat "$W/user6.rules" >"$T/etc/ufw/user6.rules"
for u in sshd.socket avahi-daemon.service NetworkManager.service; do
    in_root systemctl is-enabled -q "$u" || in_root systemctl enable "$u" >/dev/null 2>&1 || die "can't enable $u"
done

step "checks"
cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" &&
    cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
[[ $(stat -c %a.%s "$T/crypto_keyfile.bin") == 600.$KEYFILE_BYTES ]] || die "/crypto_keyfile.bin isn't mode 600, $KEYFILE_BYTES bytes"
# The passphrase in no file of the new system's /etc, /root, /boot or
# /var/log (read by grep from the key file: never a command line).
leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" "$T/var/log" 2>/dev/null || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"
# shellcheck disable=SC2086
left=$(in_root rpm -q $REMOVE 2>/dev/null | grep -v 'is not installed' || true)
[[ -z $left ]] || die "the packages module left them installed: $(paste -sd ' ' - <<<"$left")"
! in_root getent passwd "$LIVE_USER" >/dev/null && [[ ! -e $T/home/$LIVE_USER ]] ||
    die "the live user $LIVE_USER or its home is still there (live-user-environment's scriptlet)"
grep -qx "User=$USERNAME" "$T/etc/sddm.conf" && grep -qx "Session=$SESSION" "$T/etc/sddm.conf" ||
    die "/etc/sddm.conf isn't [Autologin] User=$USERNAME Session=$SESSION"
# 755 until the first boot, whose systemd-tmpfiles (root.conf: z / 555) makes it 555.
[[ $(stat -c %a "$T") == 755 ]] || die "/ isn't mode 755 (openmamba-postinstall's chmod)"
[[ $(stat -c %a.%s "$T/swap/swapfile") == 600.$((SWAP_MIB * 1048576)) ]] || die "/swap/swapfile isn't mode 600, $SWAP_MIB MiB"
snaps=$(in_root snapper --no-dbus -c root list) || die "snapper can't list root's snapshots"
grep -qE '^ *1[^0-9].*after installation' <<<"$snaps" || die "snapper has no snapshot 1 \"after installation\""
grep -qx 'SNAPPER_CONFIGS="root"' "$T/etc/sysconfig/snapper" || die "/etc/sysconfig/snapper isn't SNAPPER_CONFIGS=\"root\""

step "facts"
lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL,PARTTYPE "$DISK"
live cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID|Hash spec|MK bits):|^Key Slot [0-7]: ENABLED' | sort -u
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS -R "$T" | grep -vE " (proc|sysfs|tmpfs|efivarfs|devtmpfs|devpts) " | sed "s|^$T|/|; s|^//|/|"
live btrfs subvolume list "$TL" || true
grep -E '^GRUB_(DISTRIBUTOR|CMDLINE_LINUX_DEFAULT|CMDLINE_LINUX|ENABLE_CRYPTODISK|SAVEDEFAULT|DEFAULT)=' "$T/etc/default/grub"
grep -m 4 -E '^\s*(cryptomount|linux|initrd|set lang)' "$T/boot/grub/grub.cfg" || true
find "$T/boot/efi" -type f | sed "s|^$T||" | sort
live efibootmgr -v | grep -Ev '^ +(dp|data):' || true
echo "default target: $(in_root systemctl get-default 2>&1 || true)"
for u in sshd.socket sshd.service avahi-daemon.service avahi-daemon.socket NetworkManager.service systemd-networkd.service \
    sddm.service display-manager.service ufw.service snapper-cleanup.timer grub-btrfsd.service; do
    echo "$u: $(in_root systemctl is-enabled "$u" 2>&1 || true)"
done
in_root id "$USERNAME"
ls -ld "$T/home/$USERNAME" "$T/.snapshots"
ls -l "$T/home/$USERNAME/.config/autostart/" || true
for u in "$USERNAME" root; do echo "$u's hash: $(in_root getent shadow "$u" | cut -d: -f2 | cut -c 1-4)..."; done
ls -l "$T/crypto_keyfile.bin" "$T/root/tester-password" "$T$IMG" "$T/swap/swapfile"
live lsattr "$TL/swap/swapfile" || true
ls -l "$T/etc/sudoers.d/" || true
ssh-keygen -lf "$T/etc/ssh/ssh_host_ed25519_key.pub" 2>/dev/null || cat "$T/etc/ssh/ssh_host_ed25519_key.pub"
df -h "$T" "$T/boot/efi"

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
echo BKO-OPENMAMBA-INSTALL-OK
