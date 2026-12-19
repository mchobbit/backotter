#!/bin/bash
# Install Obarun (the JWM ISO of 2026.12.01) on a real machine from another
# running Linux (the BackOtter rescue stick), the way its installer,
# obinstall 0.4.0, does it from a target the operator mounted, for
# BackShot1 (docs/design/obarun.md).  The user's layout (2026-12-15): UEFI,
# GPT, the ESP and a LUKS2 root holding XFS, Secure Boot off.  obinstall
# leaves LUKS out on purpose ("Partitioning, mounting and bootloader
# installation are the operator's responsibility", its install-cli page), so
# this script is that operator: it partitions, formats, opens LUKS2 and
# mounts by hand, laid out as obinstall's own partition step lays out a UEFI
# disk; then it runs obinstall-cli's own pipeline (prepare, pacstrap,
# customize, initramfs) on the mounted target with the ISO's only theme,
# jwm; then what the encrypted root needs, by hand; then obinstall's own
# bootloader step with GRUB (the wizard's last step: the CLI has none);
# then obinstall-cli's cleanup.  The tools are the ISO's own: airootfs.sfs
# under a tmpfs overlay, as archiso runs it, chrooted into.  As root, on the
# rescue:
#
#   obarun-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       obarun-JWM-2026.12.01-x86_64.iso; its size and sha256 are
#             checked here (Obarun publishes an md5 only: it matched on
#             download, docs/design/obarun.md)
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the volume's passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at each boot)
#
# The disk, as obinstall's partition step (_plan_auto, _apply_partitions)
# lays out a UEFI disk: GPT, the first partition at 1 MiB, the last one
# ending 1 MiB before the disk's end, no GPT names:
#   p1  1 GiB (_ESP_MIB), the ESP (its "esp" flag), FAT32 (mkfs.fat -F 32),
#       mounted at /boot ("on UEFI the ESP IS /boot"): the kernel, the
#       initramfs and GRUB live on it, unencrypted
#   p2  the rest, type Linux filesystem: where obinstall's auto layout puts
#       its XFS root (mkfs.xfs -f), here LUKS2 first (cryptsetup's own
#       defaults), opened as cryptroot, XFS inside, mounted at /mnt (the
#       wizard's newroot).  No swap (want_swap's default).
#
# Then obinstall-cli --config install.toml --no-update --no-cleanup with:
#   [target] newroot /mnt, cache_dir /var/cache/pacman/pkg (the defaults)
#   [install] theme jwm; packages_extra openssh, sshd-66serv and
#     services_extra sshd: BackShot1's SSH, enabled by obinstall's own
#     66 enable (the only additions to the theme)
#   [system] hostname HOSTNAME (the rest the theme's: en_US.UTF-8, UTC, us)
#   [root] a random password; [[users]] tester, the theme's groups and shell,
#     a random password (the theme's live user oblive and its published
#     password replaced, as the wizard has a person do); both passwords in
#     /root/tester-password and /root/root-password (mode 600)
#   [network] mode default; [bootloader] name grub (obinstall adds grub and
#     efibootmgr to the packages for UEFI)
# The steps: prepare (pacman.conf generated from bootstrap.toml's
# repositories, the host's keyrings and glibc upgraded as on the live ISO,
# the chroot stack, pacman -Sy into the target), pacstrap (the theme's
# packages, its rootfs, genfstab -U), customize (keyrings, mirrorlist,
# pacman.conf, hostname, locale, time zone, keymaps, root and tester, the 66
# services: boot@system configured with HOSTNAME, KEYMAP, TZ and LVM, BTRFS,
# SWAP all no; the theme's and sshd; the theme's customizeChroot),
# initramfs (nothing: root is not on LVM).
#
# By hand, for the LUKS2 root (what obinstall leaves out; each is a line in
# docs/design/obarun.md, "Where the script is not obinstall"):
#   - mkinitcpio.conf: the encrypt hook before filesystems (keymap is
#     before it already in the stock HOOKS), and dmsetup in BINARIES, then
#     mkinitcpio -P.  dmsetup because Obarun's device-mapper (obcore)
#     ships 95-dm-notify.rules as RUN+="$env{DM_SBIN_PATH}/dmsetup
#     udevcomplete ...", which mkinitcpio's add_udev_rule skips (a $
#     path): without it udev never completes the dm cookie and
#     cryptsetup open waits forever in the initramfs, after the
#     passphrase (rehearsal 1; Arch's rule names /usr/bin/dmsetup)
#   - /etc/default/grub: GRUB_CMDLINE_LINUX="cryptdevice=UUID=<LUKS
#     UUID>:cryptroot root=/dev/mapper/cryptroot"; no GRUB_ENABLE_CRYPTODISK:
#     /boot is the ESP, unencrypted, so GRUB never opens the volume
#   - boot@system: CRYPTTAB=!yes (66 configure, then 66 reconfigure, as
#     obinstall sets its own keys): its configure warns when LUKS volumes
#     exist and CRYPTTAB is no; /etc/crypttab stays as the package ships it,
#     with no line: the initramfs opens root, crypttab is for other volumes
#   - /etc/crypttab is not written; fstab is genfstab's (UUID= of the XFS)
# Then obinstall's bootloader step (obinstall.lib.steps.bootloader, which its
# wizard runs after initramfs and the CLI never does): grub-install
# --target=x86_64-efi --efi-directory=/boot --bootloader-id=obarun (its
# NVRAM entry "obarun"), grub-mkconfig -o /boot/grub/grub.cfg, and the copy
# to EFI/BOOT/BOOTX64.EFI.  Before it, firmware entries labelled "obarun" or
# naming one of the erased disk's old partitions are deleted (a test machine
# is reinstalled again and again).
#
# Then, for BackShot1 only: root by key only (a drop-in if sshd_config
# includes sshd_config.d; checked with sshd -T), the fixed host key, root's
# authorized_keys.  sshd runs under 66 from the first boot (obinstall enabled
# it).  The passphrase is read only by cryptsetup, from KEYS_DIR on its
# stdin: never printed, logged, copied or put on a command line, and checked
# to be in no file of the new system.  Prints BKO-OBARUN-INSTALL-OK.
#
# The network is needed: pacstrap downloads from Obarun's and Arch's
# repositories (as obinstall always does).
#
# Unknown until the ISO and the repositories are read, so checked here, the
# run stopping with the reason, and all of it before the disk is erased
# that can be: the ISO's obinstall (0.4.0; its CLI steps, its partition
# sizes, its GRUB commands, its bootstrap.toml and the jwm theme's packages,
# which must hold linux, cryptsetup, xfsprogs, mkinitcpio's source and
# connman); the repositories answer (pacman -Sy in the live root: the ISO
# ships no sync databases, which obinstall's host preflight needs) and have
# the packages this adds; the config resolves (obinstall-cli --dry-run).
# After pacstrap: one kernel, with dm_crypt, xfs, the disk's and the
# connected network interfaces' drivers; mkinitcpio.conf's HOOKS as this
# script knows them; the encrypt hook installed; /etc/default/grub's
# GRUB_CMDLINE_LINUX empty.  After mkinitcpio: every image holds the encrypt
# hook, cryptsetup, dm_crypt, xfs and the disk's drivers.  After GRUB:
# grub.cfg boots with the cmdline, the NVRAM entry names the ESP.
#
# Where this is not obinstall, beyond the LUKS lines above: the operator's
# `pacman -Sy` in the live root (the ISO has no sync databases, and
# obinstall's host preflight, pacman -S --needed archlinux-keyring
# obarun-keyring glibc, needs them); --no-update (obinstall would otherwise
# fetch and build its newest git master first: the ISO's 0.4.0 is what was
# read); the package cache, the live system's /var/cache/pacman/pkg (RAM on
# the ISO), is a directory on the target's XFS, removed before cleanup; the
# live system's resolv.conf is the stick's.

set -euo pipefail
USAGE="usage: obarun-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_NAME=obarun-JWM-2026.12.01-x86_64.iso
ISO_SIZE=1791410176
ISO_SHA256=ca85156cfe4b48c4e8c7ec703fa545c0f6b86b78caec193385f1ceb48f5649bf
OBINSTALL_VERSION=0.4.0
THEME=jwm
# obinstall's partition step (partition.py): _GPT_RESERVE_MIB, _ESP_MIB.
GPT_RESERVE_MIB=1
ESP_MIB=1024
GUID_ESP=C12A7328-F81F-11D2-BA4B-00A0C93EC93B
GUID_LINUX=0FC63DAF-8483-4772-8E79-3D69D8477DE4
# The smallest disk the jwm theme's install (about 6 GiB) and its package
# cache (about 2 GiB) fit on, with room.
MIN_DISK_GIB=24
NEWROOT=/mnt
MAP=cryptroot
# obinstall-cli's steps (cli/main.py ALL_STEPS), its bootloader id.
CLI_STEPS="prepare pacstrap customize initramfs"
BOOTLOADER_ID=obarun
GRUB_LOADER='\EFI\obarun\grubx64.efi'
# What the encrypted root needs of the theme's packages (cryptsetup's
# encrypt hook, fsck.xfs), and what the install adds for BackShot1.
THEME_NEEDS="linux cryptsetup xfsprogs connman"
EXTRA_PACKAGES="openssh sshd-66serv"
EXTRA_SERVICES="sshd"
USERNAME=tester
W=/run/bko-obarun
umask 022

die() { echo "obarun-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# --- The rules, as functions (the unit tests run them) ----------------------------------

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

# layout_sfdisk SECTOR_BYTES TOTAL_SECTORS: the partition table as sfdisk
# input, as obinstall's _apply_partitions makes it for [ESP] [root]: the ESP
# at 1 MiB, the root's partition from the next MiB to 1 MiB before the end.
layout_sfdisk() {
    local mib=$((1048576 / $1)) s1 n1 s2 last
    s1=$((GPT_RESERVE_MIB * mib))
    n1=$((ESP_MIB * mib))
    s2=$((s1 + n1))
    last=$(($2 - GPT_RESERVE_MIB * mib))
    ((last - s2 >= MIN_DISK_GIB * 1024 * mib - n1 - 2 * mib)) || { echo "the disk is under $MIN_DISK_GIB GiB" >&2; return 1; }
    echo "label: gpt"
    echo "start=$s1, size=$n1, type=$GUID_ESP"
    echo "start=$s2, size=$((last - s2)), type=$GUID_LINUX"
}

# hooks_encrypt FILE: mkinitcpio.conf's one HOOKS=(...) line (obinstall's
# _HOOKS_RE: a line that starts with HOOKS=, comments aside) with encrypt
# just before filesystems, as obinstall's _inject_lvm2_hook places lvm2.  It
# refuses (FILE unchanged) unless there is exactly one such line, with
# block and keymap before filesystems and no systemd or sd-encrypt (the
# systemd hooks take sd-encrypt and rd.luks, not cryptdevice=).  Run again,
# it changes nothing.
hooks_encrypt() {
    local f=$1 err
    err=$(awk '
        /^[ \t]*HOOKS[ \t]*=[ \t]*\(/ {
            n++
            s = $0; pre = s; sub(/\(.*/, "(", pre); in_ = s; sub(/^[^(]*\(/, "", in_)
            post = in_; sub(/^[^)]*/, "", post); sub(/\).*$/, "", in_)
            k = split(in_, t, /[ \t]+/); m = 0; fs = 0; blk = 0; km = 0; enc = 0
            for (i = 1; i <= k; i++) if (t[i] != "") { w[++m] = t[i]
                if (t[i] == "filesystems" && !fs) fs = m
                if (t[i] == "block") blk = m
                if (t[i] == "keymap" || t[i] == "sd-vconsole") km = m
                if (t[i] == "encrypt") enc = m
                if (t[i] == "systemd" || t[i] == "sd-encrypt") bad = bad "; HOOKS has " t[i] }
            if (!fs) bad = bad "; HOOKS has no filesystems"
            else {
                if (!blk || blk > fs) bad = bad "; block is not before filesystems"
                if (!km || km > fs) bad = bad "; keymap is not before filesystems"
                if (enc && enc > fs) bad = bad "; encrypt is after filesystems"
            }
            if (!enc && fs) { out = ""; for (i = 1; i <= m; i++) { if (i == fs) out = out " encrypt"; out = out " " w[i] }
                $0 = pre substr(out, 2) post }
        }
        { print }
        END {
            if (n != 1) bad = bad "; " n + 0 " HOOKS= lines, not 1"
            if (bad != "") { print substr(bad, 3) >"/dev/stderr"; exit 1 }
        }' "$f" 2>&1 >"$f.bko-hooks") || { rm -f "$f.bko-hooks"; die "can't add the encrypt hook to $f: $err"; }
    cat "$f.bko-hooks" >"$f"
    rm -f "$f.bko-hooks"
}

# binaries_dmsetup FILE: mkinitcpio.conf's one BINARIES=(...) line with
# dmsetup added (the encrypt hook's dm udev rules need it, see the top).
# It refuses (FILE unchanged) unless there is exactly one such line.  Run
# again, it changes nothing.
binaries_dmsetup() {
    local f=$1 err
    err=$(awk '
        /^[ \t]*BINARIES[ \t]*=[ \t]*\(/ {
            n++
            in_ = $0; sub(/^[^(]*\(/, "", in_); sub(/\).*$/, "", in_)
            k = split(in_, t, /[ \t]+/); has = 0
            for (i = 1; i <= k; i++) if (t[i] == "dmsetup" || t[i] == "/usr/bin/dmsetup") has = 1
            if (!has) { if (in_ ~ /^[ \t]*$/) sub(/\(/, "(dmsetup"); else sub(/\(/, "(dmsetup ") }
        }
        { print }
        END { if (n != 1) { print n + 0 " BINARIES= lines, not 1" >"/dev/stderr"; exit 1 } }' "$f" 2>&1 >"$f.bko-bin") ||
        { rm -f "$f.bko-bin"; die "can't add dmsetup to $f: $err"; }
    cat "$f.bko-bin" >"$f"
    rm -f "$f.bko-bin"
}

# grub_cmdline LUKS_UUID: GRUB_CMDLINE_LINUX's value for the LUKS2 root.
grub_cmdline() { printf 'cryptdevice=UUID=%s:%s root=/dev/mapper/%s\n' "$1" "$MAP" "$MAP"; }

# grub_default FILE LUKS_UUID: /etc/default/grub's GRUB_CMDLINE_LINUX set to
# grub_cmdline's.  It refuses (FILE unchanged) unless there is exactly one
# GRUB_CMDLINE_LINUX= line and it is the package's empty one (or this
# value already: run again, it changes nothing), or if
# GRUB_ENABLE_CRYPTODISK is set (not this layout: /boot is not encrypted).
grub_default() {
    local f=$1 want err
    want="GRUB_CMDLINE_LINUX=\"$(grub_cmdline "$2")\""
    err=$(W="$want" awk '
        /^[ \t]*GRUB_ENABLE_CRYPTODISK=/ { bad = bad "; it sets GRUB_ENABLE_CRYPTODISK" }
        /^GRUB_CMDLINE_LINUX=/ {
            n++
            if ($0 == "GRUB_CMDLINE_LINUX=\"\"") $0 = ENVIRON["W"]
            else if ($0 != ENVIRON["W"]) bad = bad "; GRUB_CMDLINE_LINUX is not empty: " $0
        }
        { print }
        END {
            if (n != 1) bad = bad "; " n + 0 " GRUB_CMDLINE_LINUX= lines, not 1"
            if (bad != "") { print substr(bad, 3) >"/dev/stderr"; exit 1 }
        }' "$f" 2>&1 >"$f.bko-grub") || { rm -f "$f.bko-grub"; die "can't set the command line in $f: $err"; }
    cat "$f.bko-grub" >"$f"
    rm -f "$f.bko-grub"
}

# toml_str VALUE: VALUE as a TOML basic string (only plain characters
# reach here: names, paths, crypt(3) hashes).
toml_str() {
    [[ $1 =~ ^[A-Za-z0-9_./\$@:+=-]*$ ]] || die "\"$1\" can't go into the TOML as it is"
    printf '"%s"' "$1"
}
# toml_list WORD...: a TOML array of strings.
toml_list() {
    local out="" w
    for w in "$@"; do out+="${out:+, }$(toml_str "$w")"; done
    printf '[%s]' "$out"
}

# install_toml HOST ROOT_HASH USER USER_HASH USER_SHELL GROUPS: the
# install.toml obinstall-cli reads (GROUPS space-separated).
install_toml() {
    local g v
    # Each value checked here, where a refusal stops the caller (inside
    # the $(...) below it would only end that subshell).
    # shellcheck disable=SC2086  # the groups' words
    for v in "$1" "$2" "$3" "$4" "$5" $6; do toml_str "$v" >/dev/null; done
    # shellcheck disable=SC2086  # the groups' words
    g=$(toml_list $6)
    # shellcheck disable=SC2086
    cat <<EOF
# obarun-bootstrap.sh: obinstall-cli's config (docs/design/obarun.md)
[target]
newroot = $(toml_str "$NEWROOT")
cache_dir = "/var/cache/pacman/pkg"

[install]
theme = $(toml_str "$THEME")
packages_extra = $(toml_list $EXTRA_PACKAGES)
services_extra = $(toml_list $EXTRA_SERVICES)

[system]
hostname = $(toml_str "$1")

[root]
password_hash = $(toml_str "$2")

[[users]]
name = $(toml_str "$3")
password_hash = $(toml_str "$4")
shell = $(toml_str "$5")
groups = $g
create_home = true

[network]
mode = "default"

[bootloader]
name = "grub"
EOF
}

# manifest_list FILE KEY: the strings of the top-level TOML array KEY
# (one a line; comments dropped), as a theme's manifest.toml writes them.
manifest_list() {
    awk -v key="$2" '
        { sub(/[ \t]+#.*$/, ""); if ($0 ~ /^[ \t]*#/) next }
        !inl && $0 ~ "^" key "[ \t]*=[ \t]*\\[" { inl = 1; sub("^" key "[ \t]*=[ \t]*\\[", "") }
        inl { line = $0; done = sub(/\].*$/, "", line)
              while (match(line, /"[^"]*"/)) { print substr(line, RSTART + 1, RLENGTH - 2); line = substr(line, RSTART + RLENGTH) }
              if (done) exit }' "$1"
}

# users_field FILE FIELD: FIELD of the manifest's first [[users]] table (a
# string, or an array's strings space-separated).
users_field() {
    awk -v f="$2" '
        /^\[\[users\]\]/ { u++; next }
        /^\[/ { if (u) exit }
        u == 1 && $0 ~ "^" f "[ \t]*=" {
            v = $0; sub("^" f "[ \t]*=[ \t]*", "", v); out = ""
            while (match(v, /"[^"]*"/)) { out = out (out == "" ? "" : " ") substr(v, RSTART + 1, RLENGTH - 2); v = substr(v, RSTART + RLENGTH) }
            print out; exit }' "$1"
}

# disk_modules SYS_DEVICE [own]: the kernel modules bound to SYS_DEVICE (a
# /sys/block/DISK/device, resolved) and each device above it: what an
# initramfs needs to see the disk.  "own": no further up than the first PCI
# device, the disk's controller (above it are bridges).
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
# MODDIR/KVER/kernel directory) in usr/lib/modules (Arch is usr-merged),
# else lib/modules.
image_kernels() {
    local m d found
    for m in usr/lib/modules lib/modules; do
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
# kernel of DIR has under that name.  Built-in drivers with neither a .ko
# nor a modules.builtin line (pcieport: module pcieportdrv) are dropped, and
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

# initramfs_lacks LIST MODULES_BUILTIN MODULE...: what a boot of the LUKS
# root needs that a mkinitcpio image lacks, one per line, nothing when it
# has it all.  LIST is `lsinitcpio IMG`'s paths (a leading ./ or / or
# neither).  Modules built in (MODULES_BUILTIN) need no .ko.
initramfs_lacks() {
    local list=$1 builtin=$2 m re
    shift 2
    grep -qE '^(\./|/)?hooks/encrypt$' <<<"$list" || echo "the encrypt hook"
    grep -qE '^(\./|/)?(usr/)?s?bin/cryptsetup$' <<<"$list" || echo cryptsetup
    grep -qE '^(\./|/)?(usr/)?s?bin/dmsetup$' <<<"$list" || echo dmsetup
    for m in "$@"; do
        builtin_module "$builtin" "$m" && continue
        re=${m//[-_]/[-_]}
        grep -qE "/$re\.ko(\.[a-z0-9]+)?$" <<<"$list" || echo "$m.ko"
    done
    return 0
}

# sshd_option KEYWORD <SSHD_T: the value(s) `sshd -T` prints for KEYWORD,
# one a line, lower-cased; the keyword in any case.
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
# obinstall's HOSTNAME_RE, lower case only.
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
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot cryptsetup find cmp od realpath mountpoint; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true

step "checking $(basename "$ISO")"
[[ $(stat -c %s "$ISO") == "$ISO_SIZE" ]] || die "$ISO is $(stat -c %s "$ISO") bytes, not $ISO_SIZE ($ISO_NAME)"
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256 ($ISO_NAME)"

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
[[ ! -e /dev/mapper/$MAP ]] || die "/dev/mapper/$MAP is open already (cryptsetup close $MAP)"
part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }
ESP=$(part 1) ROOTP=$(part 2)
lss=$(blockdev --getss "$DISK")
total=$(( $(blockdev --getsize64 "$DISK") / lss ))
LAYOUT=$(layout_sfdisk "$lss" "$total") || die "$DISK ($((total * lss / 1073741824)) GiB) is too small: $MIN_DISK_GIB GiB at least"

# --- The live system: airootfs.sfs under a tmpfs, chrooted into --------------------------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.  The target is mounted inside the live root, at /mnt.
OPEN=""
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
    if [[ -n $OPEN && -e /dev/mapper/$MAP ]]; then
        left=$(still_mounted "/dev/mapper/$MAP")
        if [[ -n $left ]]; then
            echo "obarun-bootstrap: /dev/mapper/$MAP is still mounted ($(paste -sd ' ' - <<<"$left")): LUKS $MAP left open" >&2
        else
            cryptsetup close "$MAP" || echo "obarun-bootstrap: cryptsetup close $MAP failed: LUKS $MAP left open" >&2
        fi
    fi
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "obarun-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=3G,mode=0700 bko-obarun "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,sfs,upper,work,live,secret}
chmod 700 "$W/secret"
mount -o loop,ro "$ISO" "$W/iso"
SFS=$W/iso/arch/x86_64/airootfs.sfs
[[ -f $SFS ]] || die "$ISO has no arch/x86_64/airootfs.sfs"
mount -t squashfs -o loop,ro "$SFS" "$W/sfs"
SQ=$W/sfs L=$W/live
grep -qx 'ID=obarun' "$SQ/etc/os-release" 2>/dev/null || grep -qx 'ID=obarun' "$SQ/usr/lib/os-release" 2>/dev/null ||
    die "the ISO's airootfs isn't Obarun (os-release ID)"
echo "image: $(. "$SQ/usr/lib/os-release" && echo "$PRETTY_NAME ${IMAGE_ID:-} ${IMAGE_VERSION:-}")"
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
# archiso's mount of the image, which obinstall's prepare step takes for
# "this is the live ISO" (its host preflight).
mkdir -p "$L/run/archiso/sfs/airootfs"; mount --bind "$SQ" "$L/run/archiso/sfs/airootfs"
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
# The live system's DNS: the stick's.
rm -f "$L/etc/resolv.conf"; cat /etc/resolv.conf >"$L/etc/resolv.conf"
live() { chroot "$L" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LANG=C.UTF-8 "$@"; }
for t in sfdisk mkfs.fat cryptsetup mkfs.xfs efibootmgr python3 openssl genfstab pacman obinstall-cli lsblk; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done

# --- The ISO's obinstall, against what this script replays -------------------------------
step "the ISO's obinstall"
PKG=/usr/lib/python3.14/site-packages/obinstall
ov=$(live pacman -Q obinstall 2>/dev/null | awk '{ print $2 }')
[[ $ov == "$OBINSTALL_VERSION"-* ]] || die "the ISO's obinstall is \"$ov\", not $OBINSTALL_VERSION: read it again"
[[ -d $L$PKG ]] || die "the live root has no $PKG"
has() { S=$2 awk 'index($0, ENVIRON["S"]) && $0 !~ /^[ \t]*#/ { f = 1 } END { exit !f }' "$L$PKG/$1" || die "the ISO's obinstall $1 has no $2: read it again"; }
has cli/main.py "ALL_STEPS: tuple[str, ...] = (\"$(sed 's/ /", "/g' <<<"$CLI_STEPS")\")"
has lib/steps/partition.py "_GPT_RESERVE_MIB = $GPT_RESERVE_MIB"
has lib/steps/partition.py "_ESP_MIB = $ESP_MIB"
has lib/steps/partition.py '"xfs":   (["mkfs.xfs",   "-f"],'
has lib/steps/partition.py '"vfat":  (["mkfs.fat",   "-F", "32"],'
has lib/steps/bootloader.py "\"--bootloader-id=$BOOTLOADER_ID\"]"
has lib/steps/bootloader.py '["grub-mkconfig", "-o", "/boot/grub/grub.cfg"]'
has lib/steps/bootloader.py 'EFI_FALLBACK_REL = "EFI/BOOT/BOOTX64.EFI"'
has lib/steps/bootloader.py 'def run_step('
has lib/steps/customize.py 'configure_argv += ["-r", f"{key}={expanded}"]'
has lib/config.py 'name: Literal["syslinux", "grub", "efistub", "none"]'
BS=/etc/obarun/obinstall/bootstrap.toml
[[ $(manifest_list "$L$BS" packages | paste -sd ' ' -) == "base boot@-66serv" ]] ||
    die "the ISO's $BS installs \"$(manifest_list "$L$BS" packages | paste -sd ' ' -)\", not base and boot@-66serv"
grep -qE '^[[:space:]]*\{ *name *= *"boot@system", *required *= *true' "$L$BS" || die "the ISO's $BS has no required boot@system"
MAN=/var/lib/obarun/obinstall/themes/$THEME/manifest.toml
[[ -f $L$MAN ]] || die "the ISO has no theme $THEME ($MAN)"
themes=$(cd "$L/var/lib/obarun/obinstall/themes" && ls)
[[ $themes == "$THEME" ]] || echo "note: the ISO's themes are $(paste -sd ' ' - <<<"$themes"); this takes $THEME"
tpk=$(manifest_list "$L$MAN" packages)
for p in $THEME_NEEDS; do grep -qxF "$p" <<<"$tpk" || die "the theme $THEME doesn't install $p"; done
grep -qxF connmand < <(manifest_list "$L$MAN" services) || die "the theme $THEME doesn't enable connmand: nothing would bring the network up for sshd"
USER_SHELL=$(users_field "$L$MAN" shell) USER_GROUPS=$(users_field "$L$MAN" groups)
[[ $USER_SHELL == /* && -n $USER_GROUPS ]] || die "can't read the theme's user's shell and groups from $MAN"
echo "obinstall $ov, theme $THEME ($(wc -l <<<"$tpk") packages); $USERNAME gets the theme user's shell $USER_SHELL and groups $USER_GROUPS"

# The repositories, before the disk is touched: the operator's pacman -Sy
# (the ISO ships no sync databases; obinstall's host preflight needs them).
step "the repositories (pacman -Sy in the live root)"
live pacman -Sy --noconfirm >/dev/null || die "pacman -Sy failed in the live root: no network, or the repositories don't answer"
# shellcheck disable=SC2086
live pacman -Si $EXTRA_PACKAGES grub efibootmgr mkinitcpio >/dev/null || die "the repositories lack one of $EXTRA_PACKAGES grub efibootmgr mkinitcpio"

# The config: random passwords (kept in the private $W/secret), hashed by
# the live system's openssl as obinstall's docs say (openssl passwd -6).
step "install.toml"
newpw() { (umask 077; head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20 >"$W/secret/$1"); }
newpw root-password; newpw tester-password
hash_of() { live openssl passwd -6 -stdin <"$W/secret/$1"; }
rh=$(hash_of root-password) uh=$(hash_of tester-password)
[[ $rh == '$6$'* && $uh == '$6$'* ]] || die "openssl made no SHA-512 crypt hash"
CONF=/root/bko-install.toml
(umask 077; install_toml "$HOST" "$rh" "$USERNAME" "$uh" "$USER_SHELL" "$USER_GROUPS" >"$L$CONF")
grep -v password_hash "$L$CONF" | grep -v '^$'
live obinstall-cli --no-update validate "$CONF" || die "obinstall-cli refuses the config"
live obinstall-cli --no-update --config "$CONF" --dry-run --no-cleanup >"$W/dry-run.log" 2>&1 ||
    { tail -n 20 "$W/dry-run.log" >&2; die "obinstall-cli --dry-run fails on the config"; }
grep -E '^  (newroot|theme|hostname|locale|timezone|keymap|total) ' "$W/dry-run.log" || true

# --- partition: erase, the table, the file systems, LUKS2 ------------------------------
old_partuuids=$(lsblk -rno PARTUUID "$DISK" 2>/dev/null | tr 'A-F' 'a-f' | grep -E '^[0-9a-f-]+$' | sort -u | paste -sd ' ' - || true)
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
for m in $(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 == "crypt" { print $1 }'); do cryptsetup close "$m"; done
for n in $(lsblk -lnpo NAME "$DISK"); do swapoff "$n" 2>/dev/null || true; done
lsblk -lnpo NAME "$DISK" | sort -r | xargs wipefs -aq
sectors=$(blockdev --getsz "$DISK")
dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none
blockdev --rereadpt "$DISK" 2>/dev/null || true
udevadm settle

step "partitioning: the ESP ${ESP_MIB} MiB at ${GPT_RESERVE_MIB} MiB, the root's to 1 MiB before the end"
live sfdisk --quiet --wipe always "$DISK" <<<"$LAYOUT"
udevadm settle
for _ in $(seq 20); do [[ -b $ESP && -b $ROOTP ]] && break; sleep 1; udevadm settle; done
[[ -b $ESP && -b $ROOTP ]] || die "no $ESP and $ROOTP after partitioning"
for p in "$ESP" "$ROOTP"; do wipefs -aq "$p"; done

step "file systems: the ESP FAT32, LUKS2 (cryptsetup's defaults) with XFS inside"
live mkfs.fat -F 32 "$ESP" >/dev/null
live cryptsetup luksFormat --type luks2 --batch-mode --key-file=- "$ROOTP" <"$KEY"
LUKS_UUID=$(live cryptsetup luksUUID "$ROOTP")
[[ $LUKS_UUID =~ ^[0-9a-f-]{36}$ ]] || die "$ROOTP's LUKS UUID is \"$LUKS_UUID\""
live cryptsetup open --key-file=- "$ROOTP" "$MAP" <"$KEY"
OPEN=1
live cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID):|^\s+(cipher|PBKDF|Memory):' | sort -u || true
udevadm settle
live mkfs.xfs -f "/dev/mapper/$MAP" >/dev/null
udevadm settle

# --- mount, as the operator does for obinstall-cli ---------------------------------------
T=$L$NEWROOT
step "mounting the target at $NEWROOT (/ the XFS in $MAP, the ESP at /boot)"
mkdir -p "$T"
mount "/dev/mapper/$MAP" "$T"
mkdir -p "$T/boot"; mount "$ESP" "$T/boot"
# The package cache: on the ISO it is the live system's RAM; here a
# directory on the target, gone before cleanup.
CACHE=.bko-pkgcache
mkdir -m 755 "$T/$CACHE"
mkdir -p "$L/var/cache/pacman/pkg"
mount --bind "$T/$CACHE" "$L/var/cache/pacman/pkg"

# --- obinstall-cli: prepare, pacstrap, customize, initramfs -----------------------------
step "obinstall-cli: $CLI_STEPS"
t0=$(date +%s)
set +e
live obinstall-cli --no-update --config "$CONF" --no-cleanup
rc=$?
set -e
[[ $rc -eq 0 ]] || die "obinstall-cli failed with $rc (above)"
echo "obinstall-cli took $(( $(date +%s) - t0 )) s, $(du -sh -x "$T" | cut -f1) in /, $(du -sh "$T/$CACHE" | cut -f1) of packages"
inside "$T" etc/mkinitcpio.conf etc/default/grub root/.ssh/authorized_keys etc/ssh/. etc/ssh/sshd_config.d/10-backshot1.conf \
    root/tester-password root/root-password
in_root() { chroot "$T" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root LANG=C "$@"; }
for d in proc sys dev run; do mountpoint -q "$T/$d" || die "obinstall's chroot stack has no /$d mounted"; done

# --- What the install got, against what the encrypted root needs -------------------------
step "the target: its kernel, drivers, mkinitcpio, the encrypt hook, GRUB's defaults"
kern=$(image_kernels "$T")
[[ -n $kern && $(wc -l <<<"$kern") -eq 1 ]] || die "the target has $(grep -c . <<<"$kern" || true) kernels ($(cut -d ' ' -f 2 <<<"${kern:-none}" | paste -sd ' ' -)); linux is one"
read -r MODDIR kver <<<"$kern"
KM=$T/$MODDIR/$kver
need=$(disk_need "/sys/block/${DISK##*/}/device" "$KM")
for m in dm_crypt xfs; do has_module "$KM" "$m" || die "the target's kernel $kver has no $m, which its root needs"; done
echo "kernel $kver; disk drivers $(paste -sd ' ' - <<<"$need") (and dm_crypt, xfs)"
net_check /sys/class/net "$KM"
[[ -f $T/usr/lib/initcpio/install/encrypt && -f $T/usr/lib/initcpio/hooks/encrypt ]] || die "the target has no mkinitcpio encrypt hook (cryptsetup's)"
[[ -f $T/etc/default/grub ]] || die "the target has no /etc/default/grub"
[[ -x $T/usr/bin/sshd || -x $T/usr/sbin/sshd ]] || die "the target has no sshd"
grep -qE '^UUID=\S+\s+/\s+xfs\s' "$T/etc/fstab" && grep -qE '^UUID=\S+\s+/boot\s+vfat\s' "$T/etc/fstab" ||
    die "genfstab's fstab hasn't / (xfs) and /boot (vfat) by UUID"
grep -vE '^\s*(#|$)' "$T/etc/fstab" | sed 's/^/    /'
[[ ! -s $T/etc/crypttab ]] || ! grep -qvE '^\s*(#|$)' "$T/etc/crypttab" || die "the target's /etc/crypttab has a line already"

# --- By hand: what the LUKS2 root needs --------------------------------------------------
step "the encrypt hook, mkinitcpio -P"
hooks_encrypt "$T/etc/mkinitcpio.conf"
grep -qF 'RUN+="$env{DM_SBIN_PATH}/dmsetup udevcomplete' "$T/usr/lib/udev/rules.d/95-dm-notify.rules" ||
    echo "note: 95-dm-notify.rules no longer names \$env{DM_SBIN_PATH}/dmsetup; dmsetup goes into BINARIES all the same"
binaries_dmsetup "$T/etc/mkinitcpio.conf"
grep -E '^[[:space:]]*BINARIES[[:space:]]*=' "$T/etc/mkinitcpio.conf"
grep -E '^[[:space:]]*HOOKS[[:space:]]*=' "$T/etc/mkinitcpio.conf"
in_root mkinitcpio -P
imgs=$(cd "$T/boot" && ls initramfs-*.img 2>/dev/null || true)
[[ -n $imgs ]] || die "mkinitcpio made no /boot/initramfs-*.img"
for i in $imgs; do
    list=$(in_root lsinitcpio "/boot/$i") || die "lsinitcpio can't read /boot/$i"
    # shellcheck disable=SC2086  # need's words
    lacks=$(initramfs_lacks "$list" "$KM/modules.builtin" dm_crypt xfs $need)
    [[ -z $lacks ]] || die "/boot/$i lacks: $(paste -sd ',' - <<<"$lacks")"
    echo "/boot/$i: the encrypt hook, cryptsetup, dmsetup, dm_crypt, xfs and the disk's drivers"
done

step "GRUB's command line: cryptdevice= and root= for $MAP"
grub_default "$T/etc/default/grub" "$LUKS_UUID"
grep -E '^GRUB_CMDLINE_LINUX' "$T/etc/default/grub"

step "boot@system: CRYPTTAB=!yes (66 configure and reconfigure, as obinstall does)"
in_root 66 configure -r 'CRYPTTAB=!yes' boot@system
in_root 66 -zv3 reconfigure boot@system
bconf=$(find "$T/etc/66/conf/boot@system" -maxdepth 2 -type f -name 'boot@system' | head -n 1)
[[ -n $bconf ]] || die "no /etc/66/conf/boot@system/*/boot@system"
grep -qx 'CRYPTTAB=!yes' "$bconf" || die "${bconf#"$T"} hasn't CRYPTTAB=!yes"
grep -E '^(HOSTNAME|KEYMAP|TZ|CRYPTTAB|LVM|BTRFS|SWAP|FSTAB)=' "$bconf" | paste -sd ' ' -

# --- obinstall's bootloader step (the wizard's; the CLI has none) -----------------------
step "GRUB: obinstall's bootloader step"
partuuid=$(blkid -s PARTUUID -o value "$ESP")
[[ -n $partuuid ]] || die "no PARTUUID for $ESP"
nvram=$(live efibootmgr -v) || die "efibootmgr -v failed"
# shellcheck disable=SC2086  # old_partuuids' words
while IFS=$'\t' read -r n lbl; do
    echo "NVRAM: deleting Boot$n ($lbl)"
    live efibootmgr -q -b "$n" -B || die "can't delete Boot$n"
done < <(stale_entries "$BOOTLOADER_ID" $old_partuuids <<<"$nvram")
live python3 -I - "$CONF" <<'PY' || die "obinstall's bootloader step failed (above)"
import sys
from obinstall.cli.main import _load_resolved
from obinstall.lib.logger import setup_logger
from obinstall.lib.steps import bootloader
resolved = _load_resolved(config_path=sys.argv[1], cli_overrides={})
log = setup_logger(level=resolved.logging.level)
bootloader.run_step(resolved, None, logger=log, dry_run=False)
PY
for f in EFI/obarun/grubx64.efi EFI/BOOT/BOOTX64.EFI grub/grub.cfg; do [[ -s $T/boot/$f ]] || die "the ESP has no $f"; done
want=$(grub_cmdline "$LUKS_UUID")
nl=$(grep -cE '^\s*linux\s' "$T/boot/grub/grub.cfg" || true)
[[ $nl -ge 1 && $(grep -E '^\s*linux\s' "$T/boot/grub/grub.cfg" | grep -cF " $want") == "$nl" ]] ||
    die "grub.cfg's linux lines don't all carry $want"
grep -E '^\s*(linux|initrd)\s' "$T/boot/grub/grub.cfg" | sort -u | sed 's/^\s*/    /'
nvram=$(live efibootmgr -v)
grep -E "^Boot[0-9A-Fa-f]{4}\*? $BOOTLOADER_ID\b" <<<"$nvram" | grep -qi "$partuuid" ||
    die "no NVRAM entry \"$BOOTLOADER_ID\" on $ESP ($partuuid)"
grep -E "^Boot[0-9A-Fa-f]{4}\*? $BOOTLOADER_ID\b" <<<"$nvram" | grep -qiF 'EFI\obarun\grubx64.efi' ||
    die "the NVRAM entry \"$BOOTLOADER_ID\" isn't for $GRUB_LOADER"

# --- BackShot1's SSH (sshd enabled by obinstall under 66) --------------------------------
step "SSH for BackShot1: root by key only, the fixed host key"
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
if grep -qiE '^[[:space:]]*Include[[:space:]]+/etc/ssh/sshd_config\.d/' "$T/etc/ssh/sshd_config"; then
    install -d -m 755 "$T/etc/ssh/sshd_config.d"
    printf '# BackShot1: root by key only (obarun-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
        >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
fi
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_root ssh-keygen -A >/dev/null
sshd=$(cd "$T" && ls usr/bin/sshd usr/sbin/sshd 2>/dev/null | head -n 1)
sshd_t=$(in_root "/$sshd" -T 2>&1) || die "sshd -T fails on the new system: $(tail -n 3 <<<"$sshd_t")"
prl=$(sshd_option PermitRootLogin <<<"$sshd_t")
[[ $prl == prohibit-password || $prl == without-password ]] ||
    die "sshd -T says PermitRootLogin \"$(paste -sd ' ' - <<<"$prl")\" (root by key only is prohibit-password): set root by key only another way"
pka=$(sshd_option PubkeyAuthentication <<<"$sshd_t")
[[ $pka == yes ]] || die "sshd -T says PubkeyAuthentication \"$(paste -sd ' ' - <<<"$pka")\", not yes: public keys are off"
echo "sshd -T: PermitRootLogin $prl, PubkeyAuthentication $pka"
[[ -f $T/usr/share/66/service/sshd ]] || die "the target has no 66 frontend sshd"
# What 66 says of sshd offline (no scandir runs here): printed, not judged;
# the first boot shows whether it comes up.
echo "66 status sshd (offline): $(in_root 66 status -nf enabled,status sshd 2>&1 | paste -sd ' ' - || true)"
for f in root-password tester-password; do install -m 600 "$W/secret/$f" "$T/root/$f"; done

step "tidying and checks"
cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" &&
    cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
[[ ! -e $T/crypto_keyfile.bin ]] || die "the system has /crypto_keyfile.bin"
leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" 2>/dev/null || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"

step "facts"
lsblk -o NAME,SIZE,FSTYPE,PARTTYPE,PARTLABEL "$DISK"
live cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID):'
findmnt -rno TARGET,SOURCE,FSTYPE -R "$T" | grep -vE " (proc|sysfs|tmpfs|efivarfs|devtmpfs|devpts) " | sed "s|^$T|/|; s|^//|/|"
(cd "$T/boot" && find . -type f -not -path './grub/*' | sort | sed 's|^\./|    /boot/|')
live efibootmgr | grep -E '^(BootOrder|Boot[0-9A-Fa-f]{4})' || true
in_root id "$USERNAME"
ssh-keygen -lf "$T/etc/ssh/ssh_host_ed25519_key.pub" 2>/dev/null || cat "$T/etc/ssh/ssh_host_ed25519_key.pub"
df -h "$T" "$T/boot"

# --- obinstall-cli's cleanup, the live system's, the volume ------------------------------
step "the package cache, then obinstall-cli cleanup"
umount "$L/var/cache/pacman/pkg"
if mountpoint -q "$T/var/cache/pacman/pkg"; then umount "$T/var/cache/pacman/pkg"; fi
rm -rf "${T:?}/$CACHE"
[[ -z $(find "$T/var/cache/pacman/pkg" -mindepth 1 -print -quit) ]] || echo "note: the target's own /var/cache/pacman/pkg is not empty"
live obinstall-cli --no-update cleanup --config "$CONF"
rm -f "$L$CONF"
! findmnt -rno TARGET | grep -q "^$T" || die "obinstall-cli cleanup left $(findmnt -rno TARGET | grep "^$T" | paste -sd ' ' -) mounted"

step "unmounting"
sync
teardown
left=$(still_mounted "/dev/mapper/$MAP" "$ESP")
[[ -z $left ]] || die "the new system is left mounted ($(paste -sd ' ' - <<<"$left")), in this or another mount namespace: LUKS $MAP left open"
cryptsetup close "$MAP" || die "cryptsetup close $MAP failed: LUKS $MAP left open"
OPEN=""
trap - EXIT
rmdir "$W"
sync
echo BKO-OBARUN-INSTALL-OK
