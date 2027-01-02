#!/bin/bash
# Install Parrot OS 7.5 "echo" (Parrot Security 7.5, the KDE "home" edition,
# Parrot-home-7.5_amd64.iso) on a real machine from another running Linux
# (the BackOtter rescue stick), the way Parrot's own installer, Calamares
# 3.3.14 with kpmcore 24.12.3 and calamares-settings-parrot 7.5, does "Erase
# disk" with "Encrypt system", for BackShot1 (docs/design/parrot.md).  The
# installer's exec sequence (the ISO's /etc/calamares/settings.conf) is
# replayed step by step from its settings, its module code and its four
# helper scripts (/usr/share/calamares/helpers), and the tools it runs on the
# live system (sfdisk, mkfs, cryptsetup, rsync, btrfs, chattr) are the live
# system's own: the ISO's live/filesystem.squashfs under a tmpfs overlay,
# chrooted into, as the live session is.  As root, on the rescue:
#
#   parrot-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       Parrot-home-7.5_amd64.iso; its sha256 is checked here (Parrot
#             signs its signed-hashes.txt, key B7118223 46552E4D 92DA02DF
#             7A8286AF 0E81EE4A; that signature was checked when the ISO was
#             fetched)
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the volume's passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at the
#             installer's "Encrypt system", and at GRUB's prompt at each boot)
#
# The disk, as Calamares 3.3.14 and kpmcore 24.12 make it (UEFI, GPT; the
# partition module's doAutopartition, Parrot's partition.conf: no
# partitionLayout, luksGeneration luks1, efi recommendedSize 300MiB and label
# EFI, initialSwapChoice none, btrfs):
#   p1  at 2 MiB, 300 MiB, GPT name EFI (efi.label), FAT32 (mkfs.fat -F32
#       -I), no file system label, /boot/efi
#   p2  the rest, to sector total-67 (3.3.14 aligns no end), no GPT name:
#       LUKS1 (kpmcore's luksFormat: -s 512 --type luks1, cryptsetup's other
#       defaults), opened as luks-<LUKS UUID>, holding btrfs (mkfs.btrfs
#       --force), no label, with the mount module's default subvolumes @ at /
#       and @home at /home.  /boot is in @: GRUB opens the volume
#       (cryptodisk).
# No swap.  Mount options: mount.conf has no mountOptions, so every mount and
# fstab line takes "defaults" (fstab.conf's mountOptions are a 3.2 key 3.3.14
# no longer reads); /tmp a tmpfs when the root's disk is an SSD (the A100's
# NVMe is one).  luksbootkeyfile runs right after unpackfs: /crypto_keyfile.bin
# (2048 random bytes, mode 600) in a second key slot, so fstab's crypttab line
# is luks-<UUID> UUID=<UUID> /crypto_keyfile.bin luks,discard,keyscript=/bin/cat
# (fstab.conf's crypttabOptions).  Then sources-media (the ISO's pool as an
# apt source), bootloader-config (UMASK=0077 for the initramfs; apt installs
# grub-efi-amd64 from the ISO; update-grub), grubcfg (GRUB_CMDLINE_LINUX_DEFAULT
# 'quiet cryptdevice=UUID=<UUID>:luks-<UUID> root=/dev/mapper/luks-<UUID>
# splash', GRUB_DISTRIBUTOR 'Parrot', GRUB_ENABLE_CRYPTODISK=y), grub-install
# --bootloader-id=Parrot, grub-mkconfig, initramfscfg's encrypt_hook (the key
# file and crypttab into the initramfs), update-initramfs -k all -c -t, and
# sources-final (ssh off, /boot NOCOW, host name "parrot", an empty
# sources.list, live-boot and the installer's settings purged).
#
# A stock installer-made system: GRUB asks for the passphrase before Linux
# (LUKS1, cryptodisk); the initramfs opens the root with the key file
# (cryptsetup-initramfs, keyscript=/bin/cat), so nobody types twice.  No
# BackShot1 hook (BackShot1 can't make this one hands-free: GRUB asks;
# docs/design/parrot.md).  The user "tester" in Parrot's defaultGroups, a
# random password in /root/tester-password (mode 600, printed nowhere), no
# root password (setRootPassword false); the locale en_US.UTF-8, the time
# zone Europe/Paris, the US keyboard.  Then, for BackShot1 only: the host name
# HOSTNAME (sources-final writes "parrot" over the users module's), and
# openssh-server installed from Parrot's own repository, echo-backports
# (neither the image nor the ISO's pool has it, and the image's
# openssh-client is echo-backports' build, which echo's openssh-server can't
# go with: this needs a wired network and DNS on the stick), root by key
# only over SSH, the fixed host key, ssh and
# avahi-daemon enabled (HOSTNAME.local).  The passphrase is read only by
# cryptsetup, from KEYS_DIR on its stdin: never printed, logged, copied or
# put on a command line, and checked to be in no file of the new system.
# Prints BKO-PARROT-INSTALL-OK.
#
# Where this is not the installer: grub-mkconfig and update-grub run with
# os-prober off (a grub.d drop-in while building, gone after), so the stick
# and the backup drive aren't listed; a policy-rc.d keeps the chroot's
# package scripts from starting services (gone after); the live session's
# /etc/resolv.conf, its systemd random seed and its NetworkManager
# connections are stood in for by the image's own (or fresh random bytes),
# as noted where they happen.  What only the ISO can tell is checked here and
# stops the run when it differs (docs/design/parrot.md).

set -euo pipefail
USAGE="usage: parrot-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_SHA256=f712c4ef0e0a47e4b32d67db74fc71d20e1b116a8a6e9f04fb735988a699da8d
ISO_NAME=Parrot-home-7.5_amd64.iso
# The installer's layout (efi.recommendedSize, its 2 MiB gap before the ESP
# on UEFI, the 67 sectors it leaves for the backup GPT, efi.label).
ESP_START_MIB=2
ESP_MIB=300
GPT_OVERHEAD=67
ESP_NAME=EFI
GUID_ESP=C12A7328-F81F-11D2-BA4B-00A0C93EC93B
GUID_LINUX=0FC63DAF-8483-4772-8E79-3D69D8477DE4
KEYFILE_BYTES=2048
ENTROPY_BYTES=512
CRYPTTAB_OPTIONS=luks,discard,keyscript=/bin/cat
# The branding's bootloaderEntryName, and the bootloader module's EFI
# directory made of it.
DISTRIBUTOR=Parrot
EFI_ID=Parrot
# users.conf's defaultGroups, in its order.
GROUPS_WANTED="cdrom floppy sudo audio dip video plugdev netdev lpadmin scanner bluetooth dialout"
# settings.conf's exec sequence, which this script replays.
EXEC_SEQUENCE="partition mount unpackfs luksbootkeyfile dpkg-unsafe-io sources-media machineid fstab locale keyboard localecfg users displaymanager networkcfg hwclock services-systemd bootloader-config grubcfg bootloader plymouthcfg initramfscfg initramfs dpkg-unsafe-io-undo sources-media-unmount sources-final umount"
# The installer's package versions (the C++ modules this replays aren't
# files to compare) and the files the replay was written from, by sha256
# (the ISO's pin covers them too; this names them).
CALAMARES_VERSION=3.3.14-1
KPMCORE_VERSION=24.12.3-2
MODDIR=/usr/lib/x86_64-linux-gnu/calamares/modules
REPLAYED="126378763f842d03b2cec2a50aec6beffb948648eb6d763fe77421a371cbb6b2  /usr/share/calamares/helpers/calamares-bootloader-config
122dc8eb126ee1c5f0baca1a05377aa68b46ea82830b461362146be80186bed8  /usr/share/calamares/helpers/calamares-dpkg-unsafe-io
219f23a1535922ed28a4a41a749329d0e4db2ced8509e14d94094f0493d2530f  /usr/share/calamares/helpers/calamares-sources-final
7f0363048c4a3622bbd392e7dd10221016ec228134b9efff64d295fbba43322b  /usr/share/calamares/helpers/calamares-sources-media
3bb0b534844cac76035b8b0519d2e439dfa03aa05ccbd93be10426786fbe11cb  $MODDIR/mount/main.py
d9f6e5f455c783f18d17ee07383807d41b5dc6a097b024d4c97ddc9c0ae51a17  $MODDIR/fstab/main.py
55276ab7b4b0811cc225c17c76e8f6346f482caa9858f9d79b54b8a4f54f9351  $MODDIR/displaymanager/main.py
421d5ff47bb050e828fae449312e262c9f98b75de1b1c999b57fa5a41f7a926d  $MODDIR/networkcfg/main.py
b9821643c4e177741dd24a8663ec3dfd198d9d1e2ed0c0136afa16824d78aea0  $MODDIR/hwclock/main.py
f331943ac14fe90c51d9c1906de59f58760feaa51df5e143add4885aa068a5cc  $MODDIR/localecfg/main.py
1b0a71f719cd23da00a945cf068921e5945e37be6bc32db6e53a7585247c849f  $MODDIR/grubcfg/main.py
473dd23406c0b5fae944883bc5542ec8ca6ced4cccf30a3849da37ef4041f50b  $MODDIR/bootloader/main.py
d854512fe36321c7b9512c5e3d59b8897be6e7ab743bc02246b0e390bd3520ee  $MODDIR/initramfscfg/main.py
01efa9fbb2405003b75dc3924de3b08d7e99e20bcb7558c7d29b691fef8c3395  $MODDIR/initramfscfg/encrypt_hook
32d4d724506271f519f004a8f23cd27ecb714216dfd39e31040ebe978aff4e26  $MODDIR/unpackfs/main.py
e76df75df3e2693d97986dca6fddb5eb6584312a56f4a11092fe6eb957102718  $MODDIR/services-systemd/main.py
63064802793fd9b0aa19ce6864b153527552fc605a22dacd68bdbccc7a95a703  $MODDIR/plymouthcfg/main.py
769d06c981b38fea11cfe682ecb2de4e8a4677211f453eb2f84967698b1f2c0a  /etc/calamares/settings.conf
1c05597cb8dde73623022dc2f877dcb8c528e7731d4e6a46c6ed92e972b71672  /etc/calamares/modules/bootloader.conf
8b582e77614e69d42ed7be8683487b7c4013efe6c1a168cb6e09c57984fa9fa9  /etc/calamares/modules/displaymanager.conf
bb165bbeb5e90a775ea2e4e5a1b602c8d239ae202606eae2d678226e71b23578  /etc/calamares/modules/fstab.conf
12af65269141e0090a9fe6cdcbe3bbe4bf7e1e3d81711af019991f86c6809ea2  /etc/calamares/modules/machineid.conf
849ffdc7b3cd2a5e9aaa23fc3228d529fe58573a570a34c1e5b2e5ca7153085b  /etc/calamares/modules/mount.conf
04f0f3da9b9781eabf6f97ad238a7d2d9419d118c6483a0205cea93d8650568d  /etc/calamares/modules/partition.conf
8313d4cd7b0e3c887458216af613bfb44add32c0537e4db009dc99eaba0a227a  /etc/calamares/modules/unpackfs.conf
b12abaa892bbe4e58972c83a4dfaed0f6f6ca828e05333a0ea8e07f08f31e409  /etc/calamares/modules/users.conf"
# Module confs this replay takes as absent (the modules' built-in defaults).
CONFS_ABSENT="grubcfg.conf initramfs.conf initramfscfg.conf luksbootkeyfile.conf keyboard.conf locale.conf localecfg.conf networkcfg.conf hwclock.conf services-systemd.conf plymouthcfg.conf"
# Where the BackShot1 step gets openssh-server (neither the image nor the
# ISO's pool has it): Parrot's own repository, the image's sources.list URI
# and keyring, its echo and echo-backports suites' main.  The image's
# openssh-client is echo-backports' (1:10.3p1-1~bpo13+1: the image's
# parrot-pinning puts echo-backports at 599, above an installed version),
# and openssh-server and openssh-sftp-server depend on exactly their own
# openssh-client version, so all three come from echo-backports, named so
# (that pin keeps echo's, an older version, the candidate otherwise, and
# apt never downgrades openssh-client to it).
PARROT_URI=https://deb.parrotsec.io/parrot
PARROT_SUITES="echo echo-backports"
SSH_PKGS="openssh-server/echo-backports openssh-sftp-server/echo-backports openssh-client/echo-backports"
PARROT_KEYRING=/usr/share/keyrings/parrot-archive-keyring.gpg
# What a person picks in the installer's pages.
TZONE=Europe/Paris
LOCALE=en_US.UTF-8
KEYMAP=us
USERNAME=tester
W=/run/bko-parrot
PROC=/proc     # (the tests' fake ones)
SYS_BLOCK=/sys/class/block
# How long close_map keeps trying, and its pause between tries, in seconds.
CLOSE_LIMIT=120
CLOSE_PAUSE=3
umask 022    # the installer's: the files written below get its modes

die() { echo "parrot-bootstrap: $*" >&2; exit 1; }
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
# input.  doAutopartition: the ESP at 2 MiB (UEFI), its recommended size, its
# GPT name from efi.label; the root from the next sector to the last usable
# one, total - 67 (3.3.14 aligns no end), with no GPT name (no
# partitionLayout: the layout's one default entry has none).
layout_sfdisk() {
    local mib=$((1048576 / $1)) s1 s2 last
    s1=$((ESP_START_MIB * mib))
    s2=$((s1 + ESP_MIB * mib))
    last=$(($2 - GPT_OVERHEAD))
    echo "label: gpt"
    echo "start=$s1, size=$((ESP_MIB * mib)), type=$GUID_ESP, name=\"$ESP_NAME\""
    echo "start=$s2, size=$((last - s2 + 1)), type=$GUID_LINUX"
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
# order, the btrfs root as one line per subvolume (subvol= before the mount
# module's "defaults"; check 0 for btrfs, 2 for the ESP), and /tmp on a
# tmpfs when the root's disk is an SSD.  No swap.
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
    fstab_line "/dev/mapper/$2" / btrfs subvol=/@,defaults 0
    fstab_line "/dev/mapper/$2" /home btrfs subvol=/@home,defaults 0
    if [[ $3 == yes ]]; then fstab_line tmpfs /tmp tmpfs defaults,noatime,mode=1777 0; fi
}

# crypttab_text MAPPER LUKS_UUID: /etc/crypttab, the root's line: password
# /crypto_keyfile.bin (luksbootkeyfile ran first) and crypttabOptions
# (the root is encrypted, /boot is not apart).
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
    crypttab_line "$1" "UUID=$2" /crypto_keyfile.bin "$CRYPTTAB_OPTIONS"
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

# grub_cfg_boots CFG KVER: CFG has a line "linux /boot/vmlinuz-KVER ARGS"
# (or /@/boot/..., btrfs's subvolume): leading white space, linux, the path,
# then white space. KVER is a string, not a pattern: Parrot's kernels are
# named like 7.2.11+parrot7.1-amd64.
grub_cfg_boots() {
    KVER=$2 awk 'BEGIN { FS = "[ \t\r\f\v]+" }
        { sub(/^[ \t\r\f\v]+/, "") }
        $1 == "linux" && NF > 2 && ($2 == "/boot/vmlinuz-" ENVIRON["KVER"] || $2 == "/@/boot/vmlinuz-" ENVIRON["KVER"]) { f = 1 }
        END { exit !f }' "$1"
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

# locale_conf_text LOCALE: the localecfg module's /etc/locale.conf (and
# /etc/default/locale), every key LOCALE.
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

# default_keyboard_text MODEL LAYOUT VARIANT: the keyboard module's
# writeDefaultKeyboardData (/etc/default/keyboard; no XKBOPTIONS line).
default_keyboard_text() {
    printf '# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\n'
    printf 'XKBMODEL="%s"\nXKBLAYOUT="%s"\nXKBVARIANT="%s"\nBACKSPACE="guess"\n' "$1" "$2" "$3"
}

# hosts_text HOSTNAME: the users module's /etc/hosts.
hosts_text() {
    printf '# Standard host addresses\n127.0.0.1  localhost\n::1        localhost ip6-localhost ip6-loopback\nff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n'
    printf '# This host address\n127.0.1.1  %s\n' "$1"
}

# final_hosts_text HOSTNAME: calamares-sources-final's /etc/hosts (it writes
# it for "parrot"; BackShot1's HOSTNAME goes in its place after).
final_hosts_text() {
    printf '# Host addresses\n127.0.0.1  localhost\n127.0.1.1  %s\n::1        localhost ip6-localhost ip6-loopback\n' "$1"
    printf 'ff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n# Others\n'
}

# final_sources_text: calamares-sources-final's /etc/apt/sources.list (no
# repository in it: the system's repositories are the image's
# sources.list.d/parrot.sources, which sources-media-unmount put back).
final_sources_text() {
    cat <<'EOF'
# This file is empty, feel free to
# add here your custom APT repositories

# The default Parrot repositories are NOT here. Take a look at
#    /etc/apt/sources.list.d/parrot.sources


#############
#  WARNING  #
#############

# ADDING EXTERNAL REPOSITORIES MAY HARM YOUR SYSTEM,
# MAY INTRODUCE MALWARE, CAUSE INSTABILITY OR
# CAUSE PERMANENT DATA LOSS
#    DO IT WISELY

# if the default servers are unavailable or too slow
# open /etc/apt/sources.list.d/parrot.sources
# and follow the instructions to choose a faster server
# or read https://www.parrotsec.org/docs/mirrors/mirrors-list/ for more info
EOF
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
[[ $(cat /sys/firmware/efi/fw_platform_size 2>/dev/null || echo 64) == 64 ]] || die "the firmware isn't 64-bit: the installer would install grub-efi-ia32"
[[ $(uname -m) == x86_64 ]] || die "this isn't x86_64: the installer would pick another GRUB"
[[ -s $ISO ]] || die "no $ISO"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
KEY=$KEYS/disk-passphrase
check_passphrase "$KEY"
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot losetup cryptsetup find realpath cmp od tac efibootmgr nsenter; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true
[[ -s /etc/resolv.conf ]] || die "this system has no /etc/resolv.conf: openssh-server comes from Parrot's repository (a wired network and DNS)"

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
disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$SERIAL" '$2 == "disk" && $3 "" == s "" { print $1 }')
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

# --- The live system: the ISO's filesystem.squashfs under a tmpfs, chrooted into -----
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
# copied_mounts: "NS PID" of each other mount namespace with something
# mounted at or below $W.  By path, not by device number: mountinfo gives
# btrfs an anonymous one, never the mapping's.  grep first, once for all the
# processes: an awk for each took 14 s with 600 processes on a busy machine.
copied_mounts() {
    local f p ns me seen
    me=$(readlink "$PROC/self/ns/mnt") || return 0
    seen=" $me "
    while read -r f; do
        awk -v w="$W" '$5 == w || index($5, w "/") == 1 { f = 1 } END { exit !f }' "$f" 2>/dev/null || continue
        p=${f#"$PROC"/}; p=${p%/mountinfo}
        ns=$(readlink "$PROC/$p/ns/mnt" 2>/dev/null) || continue
        case $seen in *" $ns "*) continue ;; esac
        seen+="$ns "
        echo "$ns $p"
    done < <(grep -lsF -- " $W" "$PROC"/[0-9]*/mountinfo)
}
# unmount_elsewhere: a service that systemd started in a mount namespace of
# its own (PrivateTmp=, ProtectSystem= and the like) while this script ran
# has a copy of every mount below $W.  They are private, so umount here
# doesn't reach the copy, which keeps the target's file system, and so the
# LUKS mapping, in use until the service ends.  Unmounted there; the service
# itself is left alone.
unmount_elsewhere() {
    local ns p
    while read -r ns p; do
        [[ -n $p ]] || continue
        echo "unmounting $W in $ns too (process $p, $(cat "$PROC/$p/comm" 2>/dev/null || echo gone))"
        # (The process may be gone by now: close_map's next try looks again.)
        nsenter -t "$p" -m umount -R "$W" </dev/null || true
    done < <(copied_mounts)
}
# map_users: what can be seen to use the mapping, for the log.
map_users() {
    local dm p l seen=no
    dm=$(readlink -f "/dev/mapper/$MAP"); dm=${dm##*/}
    while read -r _ p; do
        [[ -n $p ]] || continue
        echo "    mounted in the mount namespace of process $p ($(cat "$PROC/$p/comm" 2>/dev/null || echo gone))"; seen=yes
    done < <(copied_mounts)
    if grep -qE "^/dev/($dm|mapper/$MAP) " "$PROC/swaps" 2>/dev/null; then echo "    in use as swap"; seen=yes; fi
    for l in "$SYS_BLOCK/$dm/holders/"*; do
        [[ -e $l ]] || continue
        echo "    held by the device ${l##*/}"; seen=yes
    done
    for p in "$PROC"/[0-9]*; do
        l=$(find "$p/fd" "$p/cwd" "$p/root" "$p/exe" -maxdepth 1 \( -lname "/dev/$dm" -o -lname "/dev/mapper/$MAP" -o -lname "$W/*" \) \
            -printf '%l\n' 2>/dev/null | head -n 1) || true
        [[ -n $l ]] || continue
        echo "    process ${p##*/} ($(cat "$p/comm" 2>/dev/null || echo gone)) has $l"; seen=yes
    done
    [[ $seen == yes ]] || echo "    no mount, swap, device or process is seen to use it"
}
# close_map: close the mapping, for up to CLOSE_LIMIT seconds (cryptsetup's
# own tries are 5 s in all).  What uses it is named at the first try that
# fails and at the last.
close_map() {
    local out end=$((SECONDS + CLOSE_LIMIT)) first=yes
    while :; do
        unmount_elsewhere
        udevadm settle || true
        if out=$(cryptsetup close "$MAP" 2>&1); then
            [[ $first == yes ]] || echo "LUKS $MAP closed"
            return 0
        fi
        if [[ $first == yes ]]; then
            echo "LUKS $MAP can't be closed yet: $(tail -n 1 <<<"$out")"
            map_users
            first=no
        fi
        (( SECONDS < end )) || break
        sleep "$CLOSE_PAUSE"
    done
    echo "LUKS $MAP is left open after $CLOSE_LIMIT s: $(tail -n 1 <<<"$out")"
    map_users
    return 1
}
teardown() {
    local pids out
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
    out=$(umount -R "$W" 2>&1) || {
        echo "umount -R $W failed, so lazily: $(tail -n 1 <<<"$out")"
        umount -R -l "$W" || true
    }
}
cleanup() {
    set +e
    teardown
    if [[ -n $MAP && -e /dev/mapper/$MAP ]]; then close_map >&2; fi
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "parrot-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-parrot "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
# unpackfs.conf's source, /run/live/medium/live/filesystem.squashfs:
# live-boot mounts the boot medium at /run/live/medium.
SQFS=$W/iso/live/filesystem.squashfs
[[ -f $SQFS ]] || die "$ISO has no /live/filesystem.squashfs (unpackfs.conf's /run/live/medium/live/filesystem.squashfs)"
[[ -f $W/iso/dists/echo/main/binary-amd64/Packages.gz ]] || die "$ISO has no apt pool (dists/echo), which sources-media uses"
mount -t squashfs -o loop,ro "$SQFS" "$W/lower"
SQ=$W/lower L=$W/live
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
osr=$L/etc/os-release; [[ -e $osr ]] || osr=$L/usr/lib/os-release
grep -qx 'ID=parrot' "$osr" 2>/dev/null || die "the ISO's live root isn't Parrot (no ID=parrot in its os-release)"
grep -qx 'VERSION_CODENAME=echo' "$osr" || die "the ISO's live root isn't Parrot echo"
# shellcheck source=/dev/null
echo "image: $(. "$osr" && echo "${PRETTY_NAME:-$NAME}") ($ISO_NAME)"
CAL=$L/etc/calamares
MODS=$CAL/modules
BRAND=$CAL/branding/parrot/branding.desc
for f in "$CAL/settings.conf" "$BRAND"; do [[ -f $f ]] || die "the live root has no ${f#"$L"}"; done
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
mkdir -p "$L/run/lock"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
mkdir -p "$L/run/live/medium"; mount --bind "$W/iso" "$L/run/live/medium"
live() { chroot "$L" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
for t in sfdisk mkfs.fat mkfs.btrfs cryptsetup rsync btrfs chattr systemd-machine-id-setup python3 sed stat sha256sum dpkg-query; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done

# --- What only the ISO can tell: its installer, as replayed below ----------------------
step "checking the installer against what this script replays"
seq_got=$(exec_sequence "$CAL/settings.conf")
[[ $seq_got == "$EXEC_SEQUENCE" ]] || die "settings.conf's exec sequence is \"$seq_got\", not \"$EXEC_SEQUENCE\""
grep -qE '^branding:[[:space:]]*parrot[[:space:]]*$' "$CAL/settings.conf" || die "settings.conf's branding isn't parrot"
grep -qE '^dont-chroot:[[:space:]]*false' "$CAL/settings.conf" || die "settings.conf's dont-chroot isn't false"
brand=$(sed -n 's/^[[:space:]]*bootloaderEntryName:[[:space:]]*//p' "$BRAND" | sed 's/[[:space:]]*$//; s/^"\(.*\)"$/\1/')
[[ $brand == "$DISTRIBUTOR" ]] || die "the branding's bootloaderEntryName is \"$brand\", not \"$DISTRIBUTOR\""
printf '%s\n' "$REPLAYED" >"$L/tmp/bko-replayed.sha256"
live sha256sum --quiet -c /tmp/bko-replayed.sha256 || die "the installer's files aren't the ones this script replays (above)"
for m in $CONFS_ABSENT; do
    [[ ! -e $MODS/$m ]] || die "the live root has /etc/calamares/modules/$m: its settings aren't the defaults this script replays"
done
for p in "calamares $CALAMARES_VERSION" "libkpmcore12 $KPMCORE_VERSION"; do
    got=$(live dpkg-query -W -f '${Version}' "${p% *}" 2>/dev/null || true)
    [[ $got == "${p#* }" ]] || die "the live root's ${p% *} is \"$got\", not ${p#* }"
done
# The users module's groups, as a list (also pinned by users.conf's sha256).
groups_got=$(awk '/^defaultGroups:/ { on = 1; next } /^[^ \t-]/ { on = 0 } on && /^[ \t]*- / { sub(/^[ \t]*- */, ""); sub(/[ \t]*#.*/, ""); printf "%s%s", s, $0; s = " " } END { print "" }' "$MODS/users.conf")
[[ $groups_got == "$GROUPS_WANTED" ]] || die "users.conf's defaultGroups are \"$groups_got\", not \"$GROUPS_WANTED\""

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
step "partitioning: ESP ${ESP_MIB} MiB at ${ESP_START_MIB} MiB, the root the rest ($total sectors of $lss bytes)"
layout_sfdisk "$lss" "$total" | tee "$W/layout.sfdisk" | sed 's/^/    /'
live sfdisk --quiet --wipe always "$DISK" <"$W/layout.sfdisk"
udevadm settle
for _ in $(seq 20); do [[ -b $ESP && -b $ROOTP ]] && break; sleep 1; udevadm settle; done
[[ -b $ESP && -b $ROOTP ]] || die "no $ESP and $ROOTP after partitioning"
for p in "$ESP" "$ROOTP"; do dd if=/dev/zero of="$p" bs=1M count=4 conv=fsync status=none; done

step "file systems and LUKS1, with the live system's tools (kpmcore's commands)"
live mkfs.fat -F32 -I "$ESP" >/dev/null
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
# The partitions by mount point: the btrfs root mounted plain, the default
# subvolumes made (btrfsSubvolumes unset: /@ at /, /@home at /home), the
# root unmounted and its subvolumes mounted ("subvol=/@,defaults"); the ESP;
# then mount.conf's extraMounts, sorted by mount point, with their own
# options for the binds.  The installer's mount point is tempfile.mkdtemp's.
TL=$(live mktemp -d /tmp/calamares-root-XXXXXXXX)
T=$L$TL
step "mounting the target at $TL"
mount -t btrfs -o defaults "/dev/mapper/$MAP" "$T"
for s in @ @home; do live btrfs subvolume create "$TL/$s" >/dev/null; done
umount "$T"
mount -t btrfs -o subvol=/@,defaults "/dev/mapper/$MAP" "$T"
mkdir -p "$T/home"; mount -t btrfs -o subvol=/@home,defaults "/dev/mapper/$MAP" "$T/home"
mkdir -p "$T/boot/efi"; mount -t vfat -o defaults "$ESP" "$T/boot/efi"
mkdir -p "$T/dev"; mount --bind /dev "$T/dev"
mkdir -p "$T/dev/pts"; mount --bind /dev/pts "$T/dev/pts"
mkdir -p "$T/proc"; mount -t proc -o defaults proc "$T/proc"
mkdir -p "$T/run"; mount -t tmpfs -o defaults tmpfs "$T/run"
if [[ -d /run/udev ]]; then mkdir -p "$T/run/udev"; mount --bind /run/udev "$T/run/udev"; fi
mkdir -p "$T/sys"; mount -t sysfs -o defaults sys "$T/sys"
mount -t efivarfs -o defaults efivarfs "$T/sys/firmware/efi/efivars"

# --- unpackfs ---------------------------------------------------------------------------
step "unpackfs: rsync of live/filesystem.squashfs to /"
mkdir -p "$L/tmp/bko-squashfs"; mount --bind "$SQ" "$L/tmp/bko-squashfs"
t0=$(date +%s)
set +e
# global_excludes: each extra mount's mount point, in mount.conf's order.
live rsync -aHAXSr '--filter=-x trusted.overlay.*' --exclude /proc/ --exclude /sys/ --exclude /dev/ \
    --exclude /run/ --exclude /run/udev/ --exclude /sys/firmware/efi/efivars/ --exclude /dev/pts/ \
    /tmp/bko-squashfs/ "$TL"
rc=$?
set -e
# 23: xattrs the ESP's FAT can't hold, which the installer lets pass.
[[ $rc -eq 0 || $rc -eq 23 ]] || die "rsync failed with $rc"
umount "$L/tmp/bko-squashfs"; rmdir "$L/tmp/bko-squashfs"
[[ $(stat -c %a "$T") != 777 ]] || chmod 755 "$T"
echo "copy took $(( $(date +%s) - t0 )) s (rsync $rc), $(du -sh -x "$T" | cut -f1) in @"
# Paths written below from outside the target (by this shell, or by the live
# root's tools, whose / isn't the target's): each must resolve inside the
# target, its parent directories' links and its own followed as this shell
# would follow them, so that no link (absolute, a relative one climbing out,
# or a linked parent directory) lands a write on the stick's or the live
# root's own files.  WRITE_DIRS are directories whose files are removed
# first and then written.  Checked here, again after the image's own
# package scripts have run (sources-final), and last after openssh-server's
# have, just before the last writes.
TR=$(realpath "$T")
WRITE_FILES="etc/fstab etc/crypttab etc/locale.gen etc/locale.conf etc/default/locale etc/timezone etc/hostname etc/hosts
    etc/sddm.conf etc/lightdm/lightdm.conf etc/vconsole.conf etc/default/keyboard etc/X11/xorg.conf.d/00-keyboard.conf
    etc/default/grub etc/sudoers.d/10-installer root/tester-password crypto_keyfile.bin etc/machine-id
    etc/dpkg/dpkg.cfg.d/calamares-force-unsafe-io etc/apt/sources.list etc/apt/sources.list.installer
    etc/apt/sources.list.d/parrot-live-media.list etc/initramfs-tools/conf.d/initramfs-permissions
    etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf usr/share/initramfs-tools/hooks/encrypt_hook
    etc/default/grub.d/zz-bko-build-no-os-prober.cfg usr/sbin/policy-rc.d var/lib/urandom/random-seed
    var/lib/systemd/random-seed etc/resolv.conf root/.ssh/authorized_keys etc/ssh/sshd_config.d/10-backshot1.conf"
WRITE_DIRS="etc etc/default etc/ssh etc/ssh/sshd_config.d root/.ssh etc/NetworkManager/system-connections var/lib/dbus
    etc/apt etc/apt/sources.list.d etc/X11/xorg.conf.d boot boot/efi"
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
for t in cryptsetup update-initramfs lsinitramfs locale-gen groupadd useradd usermod chpasswd getent systemctl ssh-keygen \
    apt apt-get apt-mark dpkg-query dpkg-reconfigure update-grub which; do
    in_root sh -c "command -v $t" >/dev/null || die "the image has no $t"
done
kvers=("$T"/usr/lib/modules/*/)
[[ ${#kvers[@]} -eq 1 && -d ${kvers[0]} ]] || die "the image has ${#kvers[@]} kernels in /usr/lib/modules; Parrot's live image has one"
kver=$(basename "${kvers[0]}")
[[ -s $T/boot/vmlinuz-$kver && -s $T/boot/initrd.img-$kver ]] || die "the image's /boot has no vmlinuz-$kver or initrd.img-$kver"
echo "kernel: $kver; live initramfs: $(stat -c %s "$T/boot/initrd.img-$kver") bytes"
[[ ! -e $T/etc/default/grub ]] || die "the image has an /etc/default/grub: grub-efi-amd64's install wouldn't make it"
[[ -f $T/etc/default/grub.d/grub.cfg ]] || die "the image has no /etc/default/grub.d/grub.cfg (GRUB_ENABLE_CRYPTODISK=y, os-prober on)"
[[ ! -e $T/usr/sbin/policy-rc.d ]] || die "the image has a /usr/sbin/policy-rc.d of its own"
[[ ! -e $T/etc/sddm.conf ]] || die "the image has an /etc/sddm.conf, which the displaymanager module would merge into"
[[ -f $T/etc/lightdm/lightdm.conf ]] || die "the image has no /etc/lightdm/lightdm.conf"
[[ -f $T$PARROT_KEYRING ]] || die "the image has no $PARROT_KEYRING"
# No os-prober while building (update-grub, grub-mkconfig and the packages'
# scripts would list the stick and the backup drive): a grub.d drop-in,
# sourced after the image's grub.d/grub.cfg (which turns os-prober on);
# gone again below.  No service started by the chroot's package scripts.
no_prober=$T/etc/default/grub.d/zz-bko-build-no-os-prober.cfg
echo 'GRUB_DISABLE_OS_PROBER=true' >"$no_prober"
printf '#!/bin/sh\nexit 101\n' >"$T/usr/sbin/policy-rc.d"
chmod 755 "$T/usr/sbin/policy-rc.d"

# --- luksbootkeyfile ----------------------------------------------------------------------
step "luksbootkeyfile: /crypto_keyfile.bin in a second key slot"
(umask 077; head -c "$KEYFILE_BYTES" /dev/urandom >"$T/crypto_keyfile.bin")
[[ $(stat -c %s "$T/crypto_keyfile.bin") -eq $KEYFILE_BYTES ]] || die "/crypto_keyfile.bin isn't $KEYFILE_BYTES bytes"
dump=$(in_root cryptsetup luksDump "$ROOTP")
[[ $(sed -n 's/^Version:[[:space:]]*//p' <<<"$dump") == 1 ]] || die "$ROOTP isn't LUKS1"
in_root cryptsetup luksAddKey --key-file=- "$ROOTP" /crypto_keyfile.bin <"$KEY"
in_root cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin "$ROOTP" || die "/crypto_keyfile.bin doesn't open $ROOTP"

# --- dpkg-unsafe-io, sources-media -------------------------------------------------------
step "dpkg-unsafe-io; sources-media: the ISO's pool as the only apt source"
mkdir -p "$T/etc/dpkg/dpkg.cfg.d"
echo "force-unsafe-io" >"$T/etc/dpkg/dpkg.cfg.d/calamares-force-unsafe-io"
rm -f "$T/etc/apt/sources.list.d/base.list"
# The helper binds the live session's /run/live/medium into the target's
# /run (a tmpfs: nothing of it reaches the disk).
mkdir -p "$T/run/live/medium"; mount --bind "$W/iso" "$T/run/live/medium"
echo "deb [trusted=yes] file:/run/live/medium echo main" >"$T/etc/apt/sources.list.d/parrot-live-media.list"
for s in list sources; do
    if [[ -e $T/etc/apt/sources.list.d/parrot.$s ]]; then mv "$T/etc/apt/sources.list.d/parrot.$s" "$T/etc/apt/parrot.$s.disabled"; fi
done
mv "$T/etc/apt/sources.list" "$T/etc/apt/sources.list.installer"
in_root apt update >"$W/apt-update.log" 2>&1 || { tail -n 5 "$W/apt-update.log"; echo "apt update failed (the helper goes on too)"; }

# --- machineid --------------------------------------------------------------------------
step "machineid, fstab, crypttab"
rm -f "$T/var/lib/urandom/random-seed" "$T/var/lib/systemd/random-seed" "$T/var/lib/dbus/machine-id" "$T/etc/machine-id"
# entropy-files, entropy-copy: the live session's file is copied when it has
# one (its systemd random seed, mode 600, which systemd-random-seed.service
# writes at each boot), else new random bytes (the urandom one: a live
# systemd session has none).  Fresh random bytes stand in for the live
# session's seed, with its mode.
mkdir -p "$T/var/lib/urandom" "$T/var/lib/systemd"
head -c "$ENTROPY_BYTES" /dev/urandom >"$T/var/lib/urandom/random-seed"
(umask 077; head -c "$ENTROPY_BYTES" /dev/urandom >"$T/var/lib/systemd/random-seed")
live systemd-machine-id-setup --root="$TL" >/dev/null
[[ -s $T/etc/machine-id ]] || die "systemd-machine-id-setup made no /etc/machine-id"
mkdir -p "$T/var/lib/dbus"
in_root ln -sf /etc/machine-id /var/lib/dbus/machine-id

# --- fstab ------------------------------------------------------------------------------
fstab_ssd=$(disk_ssd /sys/block "$(fstab_module_disk "$ROOTP")")
echo "fstab module: $(fstab_module_disk "$ROOTP") ssd=$fstab_ssd"
fstab_text "$ESP_UUID" "$MAP" "$fstab_ssd" >"$T/etc/fstab"
crypttab_text "$MAP" "$LUKS_UUID" >"$T/etc/crypttab"
sed 's/^/    /' "$T/etc/fstab" | grep -v '^    #'
sed 's/^/    /' "$T/etc/crypttab" | grep -v '^    #'

# --- locale (the time zone), keyboard, localecfg -------------------------------------------
step "time zone $TZONE, keyboard $KEYMAP, locale $LOCALE"
[[ -e $T/usr/share/zoneinfo/$TZONE ]] || die "the image has no zoneinfo for $TZONE"
in_root rm -f /etc/localtime
in_root ln -s "/usr/share/zoneinfo/$TZONE" /etc/localtime
echo "$TZONE" >"$T/etc/timezone"
# keyboard: vconsole.conf (in the image a link to default/keyboard, written
# through, as QFile does), the X11 file, then /etc/default/keyboard over it.
vconsole_rewrite "$T/etc/vconsole.conf" "$KEYMAP" >"$W/vconsole.conf"
cat "$W/vconsole.conf" >"$T/etc/vconsole.conf"
mkdir -p "$T/etc/X11/xorg.conf.d"
x11_keyboard_text "$KEYMAP" "" >"$T/etc/X11/xorg.conf.d/00-keyboard.conf"
default_keyboard_text pc105 "$KEYMAP" "" >"$T/etc/default/keyboard"
# localecfg: locale.gen, locale-gen, /etc/locale.conf, and /etc/default/locale
# (the image's link to ../locale.conf: written through, as open() does).
locale_gen_rewrite "$T/etc/locale.gen" "$LOCALE" >"$W/locale.gen"
cat "$W/locale.gen" >"$T/etc/locale.gen"
in_root locale-gen >/dev/null
locale_conf_text "$LOCALE" >"$T/etc/locale.conf"
locale_conf_text "$LOCALE" >"$T/etc/default/locale"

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

# --- displaymanager, networkcfg, hwclock, services-systemd -------------------------------
step "displaymanager (sddm and lightdm), networkcfg, hwclock"
# The module's list, as installed: sddm and lightdm (lightdm stays the one
# display-manager.service starts: the module enables none).
for dm in slim gdm gdm3 mdm lxdm kdm; do
    [[ ! -e $T/usr/bin/$dm && ! -e $T/usr/sbin/$dm ]] || die "the image has $dm too: the displaymanager module would set it up as well"
done
[[ -e $T/usr/bin/sddm || -e $T/usr/sbin/sddm ]] || die "the image has no sddm"
[[ -e $T/usr/bin/lightdm || -e $T/usr/sbin/lightdm ]] || die "the image has no lightdm"
# The first of the module's desktop environments that is installed: Plasma,
# by startplasma-x11 and a plasma.desktop (X11's sessions, then Wayland's).
[[ -e $T/usr/bin/startplasma-x11 ]] || die "the image has no /usr/bin/startplasma-x11"
[[ -f $T/usr/share/xsessions/plasma.desktop || -f $T/usr/share/wayland-sessions/plasma.desktop ]] ||
    die "the image has no plasma.desktop session"
de=plasma
# sddm's set_autologin: configparser on /etc/sddm.conf, no autologin,
# Session=plasma.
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
# lightdm: desktop_environment_setup's and greeter_setup's seds (the
# greeter: no preferred_greeters, so the first .desktop of xgreeters in
# sorted order), then set_autologin (no autologin): its check for a seat
# section compares whole lines with their newlines, so it always puts a
# "[Seat:*]" line first.
greeter=$(find "$T/usr/share/xgreeters" -mindepth 1 -maxdepth 1 -name '*.desktop' -printf '%f\n' | LC_ALL=C sort | head -n 1)
[[ -n $greeter ]] || die "the image has no lightdm greeter"
greeter=${greeter%.desktop}
# (it goes into sed's replacement below: no & or \)
[[ $greeter =~ ^[A-Za-z0-9._+-]+$ ]] || die "the image's lightdm greeter \"$greeter\" isn't a plain name"
echo "    lightdm: user-session=$de, greeter-session=$greeter"
live sed -i -e "s/^.*user-session=.*/user-session=$de/" "$TL/etc/lightdm/lightdm.conf"
live sed -i -e "s/^.*greeter-session=.*/greeter-session=$greeter/" "$TL/etc/lightdm/lightdm.conf"
live python3 -I - "$TL/etc/lightdm/lightdm.conf" <<'PY'
import os, sys
path = sys.argv[1]
text = []
if os.path.exists(path):
    with open(path, 'r') as f:
        text = f.readlines()
        addseat = '[SeatDefaults]' not in text and '[Seat:*]' not in text
    with open(path, 'w') as f:
        if addseat:
            text = ["[Seat:*]\n"] + text
        for line in text:
            if 'autologin-user=' in line:
                line = "#autologin-user=\n"
            f.write(line)
else:
    with open(path, 'w') as f:
        f.write("[Seat:*]\n#autologin-user=\n")
PY
# networkcfg: the live session's NetworkManager connections (none on the
# image), no netplan (no /etc/netplan), and its /etc/resolv.conf, copied
# without following a link.  The live session's is NetworkManager's, from
# its DHCP answer; here the image's own (an empty file) stands in for it.
if [[ -d $L/etc/NetworkManager/system-connections && -d $T/etc/NetworkManager/system-connections ]]; then
    for c in "$L"/etc/NetworkManager/system-connections/*; do
        [[ -e $c || -L $c ]] || continue
        [[ ${c##*/} != LTSP && ! -e $T/etc/NetworkManager/system-connections/${c##*/} ]] || continue
        cp -P --preserve=mode "$c" "$T/etc/NetworkManager/system-connections/"
    done
fi
[[ ! -e $L/etc/netplan ]] || die "the live root has /etc/netplan: networkcfg would write netplan files"
if [[ -e $L/etc/resolv.conf || -L $L/etc/resolv.conf ]]; then
    rm -f "$T/etc/resolv.conf"
    cp -P --preserve=mode "$L/etc/resolv.conf" "$T/etc/resolv.conf"
fi
# hwclock: the image has no hwclock (util-linux-extra isn't installed), so
# both methods fail and the module goes on.
in_root hwclock --systohc --utc 2>/dev/null || in_root hwclock --systohc --utc --directisa 2>/dev/null ||
    echo "hwclock: neither the RTC nor the ISA method worked (the installer goes on too)"
# services-systemd: no conf, no units.

# --- bootloader-config --------------------------------------------------------------------
step "bootloader-config: cryptsetup's initramfs umask, grub-efi-amd64 from the ISO, update-grub"
case $(findmnt -no SOURCE "$T") in /dev/mapper/luks*) ;; *) die "the target's root isn't on /dev/mapper/luks*" ;; esac
echo "UMASK=0077" >"$T/etc/initramfs-tools/conf.d/initramfs-permissions"
in_root apt-get -y install cryptsetup-initramfs cryptsetup keyutils >"$W/apt-crypt.log" 2>&1 ||
    { tail -n 5 "$W/apt-crypt.log"; echo "installing cryptsetup-initramfs failed (the helper goes on too)"; }
in_root apt -y install grub-efi-amd64 >"$W/apt-grub.log" 2>&1 ||
    { tail -n 10 "$W/apt-grub.log"; echo "installing grub-efi-amd64 failed (the helper goes on too)"; }
grep -E '^(Setting up|Installing|Unpacking) ' "$W/apt-grub.log" | sed 's/^/    /' | head -n 20 || true
[[ $(in_root dpkg-query -W -f '${db:Status-Status}' grub-efi-amd64 2>/dev/null) == installed ]] ||
    die "grub-efi-amd64 isn't installed: the bootloader module's grub-install would fail"
[[ -f $T/etc/default/grub ]] || die "grub-efi-amd64's install made no /etc/default/grub"
live sed -i "s/#GRUB_DISABLE_OS_PROBER=false/# OS_PROBER re-enabled by Debian Calamares installation:\nGRUB_DISABLE_OS_PROBER=false/g" "$TL/etc/default/grub"
in_root /usr/sbin/update-grub >"$W/update-grub.log" 2>&1 || { tail -n 5 "$W/update-grub.log"; echo "update-grub failed (the helper's last command: its exit is the job's)"; }

# --- grubcfg ----------------------------------------------------------------------------
step "grubcfg, the boot loader"
plymouth=no; in_root sh -c 'which plymouth' >/dev/null 2>&1 && plymouth=yes
sdnaming=no; in_root sh -c 'which dracut' >/dev/null 2>&1 && sdnaming=yes
if in_root sh -c 'grep -q "^HOOKS.*systemd" /etc/mkinitcpio.conf' 2>/dev/null; then sdnaming=yes; fi
[[ $sdnaming == no ]] || die "the image has dracut or a systemd mkinitcpio: grubcfg would write rd.luks.uuid="
GRUB_DEFAULTS=$T/etc/default/grub
# shellcheck disable=SC2046
cmdline=$(grub_cmdline "$LUKS_UUID" "$MAP" "$plymouth" "$sdnaming" $(grub_default_params "$GRUB_DEFAULTS"))
grub_default_rewrite "$GRUB_DEFAULTS" "$cmdline" "$DISTRIBUTOR" yes >"$W/grub.default"
rm "$GRUB_DEFAULTS"
cat "$W/grub.default" >"$GRUB_DEFAULTS"
grep -E '^GRUB_(CMDLINE_LINUX_DEFAULT|DISTRIBUTOR|ENABLE_CRYPTODISK|SAVEDEFAULT|DISABLE_OS_PROBER)=' "$GRUB_DEFAULTS" | sed 's/^/    /'

# --- bootloader -------------------------------------------------------------------------
in_root grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=$EFI_ID --force
# installEFIFallback false: no bootx64.efi copy (the EFI/boot directory is
# made, in whatever case the ESP has).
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
# GRUB's image opens the volume itself (GRUB_ENABLE_CRYPTODISK): its
# embedded configuration names it.
nodash=${LUKS_UUID//-/}
if grep -qaE "cryptomount -u ($nodash|$LUKS_UUID)" "$efi_dir/$EFI_ID/grubx64.efi"; then
    echo "GRUB's image: cryptomount -u $(grep -aoE "cryptomount -u ($nodash|$LUKS_UUID)" "$efi_dir/$EFI_ID/grubx64.efi" | head -n 1 | cut -d' ' -f3)"
else
    echo "GRUB's image: no cryptomount line found in EFI/$EFI_ID/grubx64.efi (unverified until rehearsal)"
fi
in_root grub-mkconfig -o /boot/grub/grub.cfg 2>"$W/grub-mkconfig.log" || { tail -n 10 "$W/grub-mkconfig.log"; die "grub-mkconfig failed"; }
cfg=$T/boot/grub/grub.cfg
grub_cfg_boots "$cfg" "$kver" || die "/boot/grub/grub.cfg doesn't boot /boot/vmlinuz-$kver"
grep -qE "^[[:space:]]*cryptomount -u ($nodash|$LUKS_UUID)" "$cfg" || die "/boot/grub/grub.cfg has no cryptomount for the root's volume"
! grep -q '^[[:space:]]*menuentry .*(on /dev/' "$cfg" || die "/boot/grub/grub.cfg lists another disk's system (os-prober ran)"
partuuid=$(blkid -s PARTUUID -o value "$ESP")
efibootmgr -v | grep -iF "\\EFI\\$EFI_ID\\grubx64.efi" | grep -qiF "$partuuid" ||
    die "grub-install made no NVRAM entry for EFI/$EFI_ID/grubx64.efi on $ESP ($partuuid)"

# --- plymouthcfg (no conf: nothing), initramfscfg, initramfs --------------------------------
step "initramfscfg's encrypt_hook, initramfs"
cp --preserve=mode,timestamps "$L$MODDIR/initramfscfg/encrypt_hook" "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
chown 0:0 "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
chmod 755 "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
printf 'UMASK=0077\n' >"$T/etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf"
in_root update-initramfs -k all -c -t >"$W/initramfs.log" 2>&1 || { tail -n 10 "$W/initramfs.log"; die "update-initramfs failed"; }
# check_initrd: the image opens the root with the key file, as crypttab says.
check_initrd() {
    local list
    [[ -s $T/boot/initrd.img-$kver ]] || die "no /boot/initrd.img-$kver"
    [[ $(stat -c %a "$T/boot/initrd.img-$kver") == 600 ]] || die "/boot/initrd.img-$kver isn't mode 600 (UMASK=0077)"
    list=$(in_root lsinitramfs "/boot/initrd.img-$kver")
    grep -qE '^(\./)?cryptroot/crypttab$' <<<"$list" || die "the initramfs has no cryptroot/crypttab: it couldn't open the root"
    grep -qE '^(\./)?crypto_keyfile\.bin$' <<<"$list" || die "the initramfs has no crypto_keyfile.bin (encrypt_hook)"
    grep -qE '^(\./)?etc/crypttab$' <<<"$list" || die "the initramfs has no etc/crypttab (encrypt_hook)"
    grep -qE '^(\./)?(usr/)?bin/cat$' <<<"$list" || die "the initramfs has no cat, crypttab's keyscript"
}
check_initrd

# --- dpkg-unsafe-io-undo, sources-media-unmount ------------------------------------------
step "dpkg-unsafe-io-undo, sources-media-unmount, sources-final"
rm "$T/etc/dpkg/dpkg.cfg.d/calamares-force-unsafe-io"
sync
# The helper's -u finds no medium path (/run/live/medium now shows twice in
# mount's output), so its umount and rmdirs fail and the bind stays until
# the umount module; its file moves work.
rm "$T/etc/apt/sources.list.d/parrot-live-media.list"
for s in list sources; do
    if [[ -e $T/etc/apt/parrot.$s.disabled ]]; then mv "$T/etc/apt/parrot.$s.disabled" "$T/etc/apt/sources.list.d/parrot.$s"; fi
done
mv "$T/etc/apt/sources.list.installer" "$T/etc/apt/sources.list"

# --- sources-final --------------------------------------------------------------------------
in_root sh -c 'dpkg -l openssh-server | grep -e "^ii" && (rm /etc/ssh/ssh_host_*; dpkg-reconfigure openssh-server)' >/dev/null 2>&1 || true
in_root sh -c 'dpkg-reconfigure ssl-cert' >/dev/null 2>&1 || true
in_root sh -c 'systemctl disable ssh' >/dev/null 2>&1 || true
in_root sh -c 'apt-mark showhold | while read pkg; do apt-mark unhold $pkg; done' || true
if [[ $(live stat -f -c %T "$TL/boot") == btrfs ]]; then
    live btrfs property set "$TL/boot" compression ""
    live chattr +C +m "$TL/boot"
    live btrfs filesystem defrag -vr "$TL/boot" >"$W/defrag.log" 2>&1 || true
    live sh -c 'TEMP=$(mktemp -d) && cd "$1/boot" && for file in $(ls vmlinuz* initrd*); do
                    cp "$1/boot/$file" "$TEMP/"; dd if="$TEMP/$file" of="$1/boot/$file" conv=fsync bs=4M status=none
                done' sh "$TL"
else
    die "the target's /boot isn't btrfs"
fi
echo parrot >"$T/etc/hostname"
final_hosts_text parrot >"$T/etc/hosts"
final_sources_text >"$T/etc/apt/sources.list"
rm "$T/etc/lightdm/lightdm.conf.d/live-autologin.conf" 2>/dev/null || true
# The helper writes this to the live session's own /etc (not the target's):
# replayed onto the live root's overlay, which the target never sees.
printf '[Seat:*]\ngreeter-hide-users=false\ngreeter-allow-guest=false\n#autologin-guest=false\n#autologin-user=\n#autologin-user-timeout=0\n#exit-on-failure=false\n' \
    >"$L/etc/lightdm/lightdm.conf"
in_root sh -c 'apt -y purge live-boot live-config live-config-doc live-config-systemd live-tools calamares-settings-parrot' >"$W/purge.log" 2>&1 ||
    { tail -n 5 "$W/purge.log"; echo "the purge failed (the helper goes on too)"; }
in_root sh -c 'apt -y autopurge' >>"$W/purge.log" 2>&1 || { tail -n 5 "$W/purge.log"; echo "autopurge failed (the helper goes on too)"; }
grep -E '^(Purging|Removing) ' "$W/purge.log" | sed 's/^/    /' || true
check_initrd
check_writes

# --- umount: the medium's bind (the rest at the end) ------------------------------------
umount "$T/run/live/medium"

# --- BackShot1 ------------------------------------------------------------------------------
step "BackShot1: host name $HOST (sources-final wrote parrot)"
echo "$HOST" >"$T/etc/hostname"
final_hosts_text "$HOST" >"$T/etc/hosts"

step "SSH for BackShot1: openssh-server from $PARROT_URI echo-backports, root by key only, the fixed host key"
# Parrot's own repository, by its keyring, through apt directories in the
# target's /run (a tmpfs), so its lists, caches and sources stay as the
# installer left them; the stick's resolver bound over the target's empty
# /etc/resolv.conf while apt runs.
A=/run/bko-apt
mkdir -p "$T$A/lists/partial" "$T$A/cache/archives/partial" "$T$A/sources.list.d"
for s in $PARROT_SUITES; do
    printf 'deb [signed-by=%s] %s %s main\n' "$PARROT_KEYRING" "$PARROT_URI" "$s"
done >"$T$A/sources.list.d/parrot.list"
cp -L /etc/resolv.conf "$W/resolv.conf"
mount --bind "$W/resolv.conf" "$T/etc/resolv.conf"
apt_bko() { in_root apt-get -o "Dir::State::Lists=$A/lists" -o "Dir::Cache=$A/cache" -o Dir::Etc::SourceList=/dev/null \
    -o "Dir::Etc::SourceParts=$A/sources.list.d" "$@"; }
apt_bko update >"$W/apt-bko.log" 2>&1 || { tail -n 5 "$W/apt-bko.log"; die "apt-get update of $PARROT_URI ($PARROT_SUITES) failed: does the stick have a network?"; }
# shellcheck disable=SC2086
apt_bko -y install $SSH_PKGS >>"$W/apt-bko.log" 2>&1 || { tail -n 10 "$W/apt-bko.log"; die "installing openssh-server failed"; }
grep -E '^(Setting up) ' "$W/apt-bko.log" | sed 's/^/    /' || true
umount "$T/etc/resolv.conf"
check_writes
v=$(in_root dpkg-query -W -f '${Version} ${Package}\n' openssh-server openssh-sftp-server openssh-client) || die "dpkg-query can't tell openssh's versions"
echo "$v" | sed 's/^/    /'
[[ $(awk '{ print $1 }' <<<"$v" | sort -u | wc -l) -eq 1 ]] || die "openssh-server, openssh-sftp-server and openssh-client aren't one version"
rm -rf "${T:?}$A"
cmp -s "$L/etc/resolv.conf" "$T/etc/resolv.conf" || die "/etc/resolv.conf isn't networkcfg's copy any more"
for u in ssh avahi-daemon; do
    [[ -e $T/usr/lib/systemd/system/$u.service || -e $T/lib/systemd/system/$u.service ]] || die "the system has no $u.service"
done
grep -qE '^[[:space:]]*Include[[:space:]]+/etc/ssh/sshd_config\.d/\*\.conf' "$T/etc/ssh/sshd_config" ||
    die "the system's /etc/ssh/sshd_config doesn't include sshd_config.d/*.conf"
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -d -m 755 "$T/etc/ssh/sshd_config.d"
printf '# BackShot1: root by key only (parrot-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
    >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_root ssh-keygen -A >/dev/null
in_root systemctl enable ssh.service >/dev/null 2>&1 || true
in_root systemctl enable avahi-daemon.service >/dev/null 2>&1 || true
for u in ssh avahi-daemon; do
    [[ $(in_root systemctl is-enabled "$u.service" 2>/dev/null) == enabled ]] || die "$u.service isn't enabled"
done

step "tidying the build's own files, and checking"
rm -f "$T/usr/sbin/policy-rc.d" "$no_prober"
cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" &&
    cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
[[ $(stat -c %a "$T/crypto_keyfile.bin") == 600 ]] || die "/crypto_keyfile.bin isn't mode 600"
[[ ! -e $T/etc/dpkg/dpkg.cfg.d/calamares-force-unsafe-io ]] || die "dpkg's force-unsafe-io is still set"
[[ ! -e $T/etc/apt/sources.list.installer && ! -e $T/etc/apt/sources.list.d/parrot-live-media.list ]] ||
    die "sources-media's files are still there"
# The passphrase in no file of the new system's /etc, /root or /boot (read
# by grep from the key file: never a command line).
leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" 2>/dev/null || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"
left=$(in_root dpkg-query -W -f '${db:Status-Status} ${Package}\n' live-boot live-config calamares-settings-parrot calamares 2>/dev/null | awk '$1 == "installed" { print $2 }' || true)
echo "installed after sources-final's purge: $(paste -sd ' ' - <<<"${left:-none}") (the installer leaves calamares itself)"
# efibootmgr comes only as grub-efi-amd64-bin's Recommends (from the ISO's
# pool; no apt.conf.d of the image turns Recommends off), and autopurge
# keeps it while that recommends it.  BackShot1's bs1-to-stick needs it,
# and bs1-adopt has no Parrot case for it (the system's parrot.sources
# would need the network up when it runs).
[[ $(in_root dpkg-query -W -f '${db:Status-Status}' efibootmgr 2>/dev/null) == installed ]] ||
    die "efibootmgr isn't installed (grub-efi-amd64-bin's Recommends): BackShot1 needs it"

step "facts"
lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE "$DISK"
live cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID|Cipher name|Cipher mode|Hash spec|MK bits):|^Key Slot [0-9]: ENABLED' || true
live btrfs subvolume list "$TL"
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS -R "$T" | grep -vE " (proc|sysfs|tmpfs|efivarfs|devtmpfs|devpts) " | sed "s|^$T|/|; s|^//|/|"
grep -E '^GRUB_(DISTRIBUTOR|CMDLINE_LINUX_DEFAULT|CMDLINE_LINUX|ENABLE_CRYPTODISK|DISABLE_OS_PROBER)=' "$GRUB_DEFAULTS" "$T"/etc/default/grub.d/*.cfg | sed "s|^$T||"
grep -m 3 -E '^\s*(cryptomount|linux|initrd)\s' "$cfg"
find "$T/boot/efi" -type f | sed "s|^$T||" | sort
efibootmgr -v | grep -Ev '^ +(dp|data):' || true
echo "/boot's attributes: $(live lsattr -d "$TL/boot" 2>/dev/null | cut -d' ' -f1); compression property: $(live btrfs property get "$TL/boot" compression 2>/dev/null || true)"
echo "default target: $(in_root systemctl get-default 2>&1 || true)"
for u in ssh avahi-daemon NetworkManager display-manager lightdm sddm; do echo "$u: $(in_root systemctl is-enabled "$u" 2>&1 || true)"; done
readlink "$T/etc/systemd/system/display-manager.service" || true
in_root id "$USERNAME"
ls -l "$T/crypto_keyfile.bin" "$T/root/tester-password" "$T/boot/initrd.img-$kver" "$T/etc/resolv.conf"
ssh-keygen -lf "$T/etc/ssh/ssh_host_ed25519_key.pub" 2>/dev/null || cat "$T/etc/ssh/ssh_host_ed25519_key.pub"
df -h "$T" "$T/boot/efi"

step "unmounting"
sync
trap - EXIT
teardown
close_map || die "the install is complete, but $MAP is still open: nothing else can use $DISK until it's closed"
MAP=""
rmdir "$W"
sync
echo BKO-PARROT-INSTALL-OK
