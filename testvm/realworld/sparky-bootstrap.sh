#!/bin/bash
# Install SparkyLinux 8.4 "Seven Sisters" (the Xfce edition,
# sparkylinux-8.4-x86_64-xfce.iso; Debian 13 trixie) on a real machine from
# another running Linux (the BackOtter rescue stick), the way Sparky's own
# installer, Calamares 3.3.14 with kpmcore 24.12.3, does "Erase disk" with
# "Encrypt system", for BackShot1 (docs/design/sparky.md).  The installer's
# exec sequence (the ISO's /usr/share/calamares/settings.conf) is replayed
# step by step from its settings and module code, Sparky's own process
# modules (grubefiinstall, sparkyhooks, securebootinstall, securebootfix:
# shell scripts) included, and the tools it runs on the live system (sfdisk,
# mkfs, cryptsetup, rsync, sed) are the live system's own: the ISO's
# live/filesystem.squashfs under a tmpfs overlay, chrooted into, as the live
# session is.  As root, on the rescue, with a wired network:
#
#   sparky-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       sparkylinux-8.4-x86_64-xfce.iso; its sha256 is checked here
#             (the one in xfce.allsums.txt, which Sparky's key signs)
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the volume's passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at the
#             installer's "Encrypt system", and at GRUB's prompt at each boot)
#
# The disk, as Calamares 3.3.14 and kpmcore 24.12.3 make it (UEFI, GPT; the
# partition module's doAutopartition, Sparky's partition.conf: efi block
# with label "EFI" and 300 MiB, luksGeneration luks1, initialSwapChoice
# none, ext4, no partitionLayout):
#   p1  at 2 MiB, 300 MiB, GPT name EFI, FAT32 (mkfs.fat -F32 -I -v), no
#       file system label, /boot/efi
#   p2  the rest, to the 67th sector from the end (3.3.14 has no 4 KiB end
#       alignment), GPT name root (applyDefaultLabel): LUKS1 (kpmcore's
#       luksFormat: -s 512 --type luks1, cryptsetup's other defaults),
#       opened as luks-<LUKS UUID>, holding ext4 (mkfs.ext4 -qF), no label,
#       at /.  /boot is in it: GRUB opens it (cryptodisk).
# No swap.  Mount options: mount.conf has no mountOptions, so every mount
# and every fstab line takes "defaults"; /tmp a tmpfs when the root's disk
# is an SSD (the fstab module's rule; the A100's NVMe is one).  crypttab:
# luks-<UUID> UUID=<UUID> none luks,discard,keyscript=/bin/cat (fstab.conf's
# crypttabOptions; the fstab module runs before luksbootkeyfile, so no key
# file yet).  The packages module purges sparky-backup-*, live-* and
# calamares (apt-get, as packages.conf says) after grubefiinstall has put
# the ISO's offline grub-efi packages in (dpkg -i, grub-pc out: grub-efi-amd64
# conflicts with and replaces it).  luksbootkeyfile makes /crypto_keyfile.bin
# (2048 random bytes, mode 600) and adds it as a second key slot (cryptsetup
# luksAddKey, the passphrase on its stdin); sparkyhooks then puts it in
# crypttab's key field (awk's gsub of "none", the old file kept as
# /etc/crypttab.bak), copies the live /etc/skel into the user's home and
# chowns it.  securebootinstall (the live session has a SecureBoot EFI
# variable, as every UEFI machine does, Secure Boot on or off) installs the
# ISO's signed shim, GRUB, fwupd and mokutil packages the same way.
# initramfscfg puts Calamares's encrypt_hook in initramfs-tools (it copies
# /crypto_keyfile.bin and /etc/crypttab into the image), and initramfs runs
# update-initramfs -k all -c -t with UMASK=0077.  grubcfg (overwrite false,
# /etc/default/grub present) sets GRUB_CMDLINE_LINUX_DEFAULT ('quiet
# cryptdevice=UUID=<UUID>:luks-<UUID> root=/dev/mapper/luks-<UUID> splash':
# no dracut, Plymouth there), GRUB_DISTRIBUTOR ('Sparky') and appends
# GRUB_ENABLE_CRYPTODISK=y (the root is LUKS and /boot isn't apart).  The
# bootloader module: grub-install --target=x86_64-efi --efi-directory=/boot/efi
# --bootloader-id=Sparky --force, the fallback copy of EFI/Sparky/grubx64.efi
# to EFI/boot/bootx64.efi, grub-mkconfig -o /boot/grub/grub.cfg (os-prober
# off: grub-mkconfig's own default, the image's line commented out);
# securebootfix copies EFI/sparky/* to EFI/debian/ (the signed GRUB's
# prefix).
#
# A stock installer-made system: GRUB asks for the passphrase before Linux
# (LUKS1, cryptodisk), and the initramfs opens the volume with the key file
# (cryptroot, keyscript=/bin/cat /crypto_keyfile.bin), so that is the only
# prompt; BackShot1 can't make it hands-free (family A:
# docs/design/sparky.md).  The user "tester" in Sparky's defaultGroups (wheel
# made with groupadd --system), plus autologin (doAutologin's default: on,
# its group made), a random password in /root/tester-password (mode 600,
# printed nowhere), root's the same (setRootPassword, doReusePassword), both
# yescrypt; the locale en_US.UTF-8, the time zone Europe/Paris, the US
# keyboard.  Then, for BackShot1 only: openssh-server from Debian's archive
# (the image has no sshd: this needs the network), root by key only over
# SSH, the fixed host key, ssh and avahi-daemon enabled (HOSTNAME.local).
# The passphrase is read only by cryptsetup, from KEYS_DIR on its stdin:
# never printed, logged, copied or put on a command line, and checked to be
# in no file of the new system's /etc, /root or /boot.  Prints
# BKO-SPARKY-INSTALL-OK.
#
# Where this is not the installer:
#   - the process modules' scripts are replayed here, line by line, not run:
#     they find the target by "mount | grep proc | grep calamares", which
#     sees this rescue's mount table, and read the live medium at
#     /run/live/medium (here: the loop-mounted ISO)
#   - the dpkg runs inside the target (grubefiinstall, securebootinstall,
#     BackShot1's openssh-server) get DEBIAN_FRONTEND=noninteractive and no
#     terminal; the installer's have the live session's environment
#   - machineid's entropy-copy would copy the live session's random seeds;
#     fresh 512-byte ones (mode 600) stand in for them, in both
#     entropy-files (the new /var/lib/urandom/ made for the first, as by the
#     installer)
#   - networkcfg copies the live session's NetworkManager connections (the
#     image's, none, stand in) and its /etc/resolv.conf (NetworkManager's,
#     from DHCP): the rescue's, its contents as a plain file, stands in
#   - for openssh-server: apt-get update (the image has no package lists),
#     a policy-rc.d while apt runs (no daemon started in the chroot), the
#     lists and the .debs removed after
#   - Calamares writes its own log nowhere in the target (no preservefiles
#     in the exec sequence), nor does this
# What only the ISO can tell is checked here and stops the run when it
# differs: the ISO's sha256, then each installer file this replay was
# written from, by its sha256 (INSTALLER_SUMS).

set -euo pipefail
USAGE="usage: sparky-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_SHA256=7103af4d18741842202fca3cbe838855c51724d66563931c24522c0437796537
ISO_BYTES=2089811968
ISO_NAME=sparkylinux-8.4-x86_64-xfce.iso
# The installer's layout (partition.conf's efi block: 300 MiB, label EFI;
# Calamares's 2 MiB gap before the ESP on UEFI; the 67 sectors it leaves for
# the backup GPT).
ESP_START_MIB=2
ESP_MIB=300
GPT_OVERHEAD=67
ESP_NAME=EFI
ROOT_NAME=root
GUID_ESP=C12A7328-F81F-11D2-BA4B-00A0C93EC93B
GUID_LINUX=0FC63DAF-8483-4772-8E79-3D69D8477DE4
KEYFILE_BYTES=2048
CRYPTTAB_OPTIONS=luks,discard,keyscript=/bin/cat
# The branding's bootloaderEntryName, which is also the EFI directory's name.
DISTRIBUTOR=Sparky
EFI_ID=Sparky
# The kernel in the image.
KVER=6.12.101+deb13-amd64
# users.conf's defaultGroups, in its order (users twice, as it lists it), and
# its autologinGroup.
GROUPS_WANTED="users wheel audio bluetooth cdrom dialout dip floppy lpadmin netdev plugdev scanner sudo video users"
AUTOLOGIN_GROUP=autologin
# settings.conf's exec sequence, which this script replays.
EXEC_SEQUENCE="partition mount unpackfs machineid fstab locale keyboard localecfg users displaymanager networkcfg hwclock services-systemd grubefiinstall packages luksbootkeyfile sparkyhooks securebootinstall initramfscfg initramfs grubcfg bootloader securebootfix umount"
# What a person picks in the installer's pages.
TZONE=Europe/Paris
LOCALE=en_US.UTF-8
KEYMAP=us
USERNAME=tester
W=/run/bko-sparky
umask 022    # the installer's: the files written below get its modes

die() { echo "sparky-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# The installer's files this replay was written from (in the live root),
# by sha256: if one differs, the replay below is not that installer's.
INSTALLER_SUMS="
a8b30ba04140b6005c2ad509f3d1074fad80ea81f9bfb11390a6d36ab20ed960 usr/share/calamares/settings.conf
56e998a57d378761b25b635db02f1c7cd9d1e921a7793904764158336cf4de9f usr/share/calamares/branding/sparky/branding.desc
efe8d35991df57154a4abfd5a793d2515ced5e9ff4c702f2f606f99c512d1d27 usr/share/calamares/modules/partition.conf
849ffdc7b3cd2a5e9aaa23fc3228d529fe58573a570a34c1e5b2e5ca7153085b usr/share/calamares/modules/mount.conf
814acd6da802520668408d179380f22ceadee897513307e7d59f9bb0e660e16d usr/share/calamares/modules/unpackfs.conf
12af65269141e0090a9fe6cdcbe3bbe4bf7e1e3d81711af019991f86c6809ea2 usr/share/calamares/modules/machineid.conf
a17151e15cf27d6b65b069d3fecd5fbbdfd21864c228990b11c0b1b0ecb8c4d4 usr/share/calamares/modules/fstab.conf
52ef7f2d464150ae9efcbbb6fd58af05b1ff773cfe78779ff529906b8b23932c usr/share/calamares/modules/locale.conf
f60c4364559ec43f62a4bb9e912bbab3df7660a6f137ee3163eb6281ecbd1961 usr/share/calamares/modules/keyboard.conf
4187d216b5c104b8c10a71af2362adae5eab5518bdbb9901247defc673409c6e usr/share/calamares/modules/users.conf
8b582e77614e69d42ed7be8683487b7c4013efe6c1a168cb6e09c57984fa9fa9 usr/share/calamares/modules/displaymanager.conf
f90d1a734d6e3ea4bc84680192b2ee3b3afd02164eb4cfd2e67d3a506ab68d75 usr/share/calamares/modules/bootloader.conf
b433f611a0b7ddcbc07fbdad8febd889f666a40956a87e09c4473148001a787c usr/share/calamares/modules/grubcfg.conf
a7236809441624be3765d643fd4017cd602cc2aad3e1eb5f0b1409452044c312 usr/share/calamares/modules/packages.conf
f0e87bfb21a6eb884155ba59fbfd739ca3ff0191451375179b111d1ecba4e66f usr/share/calamares/modules/luksbootkeyfile.conf
f1c4a83ed0b9e2f1de748ec67c71e7a4c550c075521408cdbb67bab71ad66a4f usr/share/calamares/modules/initramfs.conf
c44abfc5692800b15db1987cb373e8187c8133c130038108bf4d14ca0b4e6b04 usr/share/calamares/modules/services-systemd.conf
70d81a4cba0680b9bdff4d237aab758bd250d05d85c300a810f230fd77760843 usr/share/calamares/modules/umount.conf
65d8b13ec90c5e21bc2d7083a6536641c82a52fb3cd452c4cb0188475bcf5fb0 usr/lib/x86_64-linux-gnu/calamares/modules/grubefiinstall/bootloader-eficonfig
c122a72f296c6363951c3838088ee2c129eafb752eb44f4a5d205f7975d8625e usr/lib/x86_64-linux-gnu/calamares/modules/sparkyhooks/sparkyhooks
602a5c66395e3ff89bab9f6bf6c5fdecec7b44eb9aad5894251ccf0aca9f7fe4 usr/lib/x86_64-linux-gnu/calamares/modules/securebootinstall/secure-boot-install
01ca40148fa5b24daa1ae9bc4abdfd61f3bd6f16a78210b4fb7f54658cf5db7f usr/lib/x86_64-linux-gnu/calamares/modules/securebootfix/secure-boot-fix
d854512fe36321c7b9512c5e3d59b8897be6e7ab743bc02246b0e390bd3520ee usr/lib/x86_64-linux-gnu/calamares/modules/initramfscfg/main.py
01efa9fbb2405003b75dc3924de3b08d7e99e20bcb7558c7d29b691fef8c3395 usr/lib/x86_64-linux-gnu/calamares/modules/initramfscfg/encrypt_hook
d9f6e5f455c783f18d17ee07383807d41b5dc6a097b024d4c97ddc9c0ae51a17 usr/lib/x86_64-linux-gnu/calamares/modules/fstab/main.py
1b0a71f719cd23da00a945cf068921e5945e37be6bc32db6e53a7585247c849f usr/lib/x86_64-linux-gnu/calamares/modules/grubcfg/main.py
473dd23406c0b5fae944883bc5542ec8ca6ced4cccf30a3849da37ef4041f50b usr/lib/x86_64-linux-gnu/calamares/modules/bootloader/main.py
55276ab7b4b0811cc225c17c76e8f6346f482caa9858f9d79b54b8a4f54f9351 usr/lib/x86_64-linux-gnu/calamares/modules/displaymanager/main.py
f331943ac14fe90c51d9c1906de59f58760feaa51df5e143add4885aa068a5cc usr/lib/x86_64-linux-gnu/calamares/modules/localecfg/main.py
421d5ff47bb050e828fae449312e262c9f98b75de1b1c999b57fa5a41f7a926d usr/lib/x86_64-linux-gnu/calamares/modules/networkcfg/main.py
54c7381979743cb859a6671549fa4ddddf0ec7b1b5a774c6c346eba817132823 usr/lib/x86_64-linux-gnu/calamares/modules/packages/main.py
32d4d724506271f519f004a8f23cd27ecb714216dfd39e31040ebe978aff4e26 usr/lib/x86_64-linux-gnu/calamares/modules/unpackfs/main.py
3bb0b534844cac76035b8b0519d2e439dfa03aa05ccbd93be10426786fbe11cb usr/lib/x86_64-linux-gnu/calamares/modules/mount/main.py
b9821643c4e177741dd24a8663ec3dfd198d9d1e2ed0c0136afa16824d78aea0 usr/lib/x86_64-linux-gnu/calamares/modules/hwclock/main.py
"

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
# input.  The root runs to doAutopartition's last sector, total - 67 (no
# end alignment in 3.3.14).
layout_sfdisk() {
    local mib=$((1048576 / $1)) s1 s2 last
    s1=$((ESP_START_MIB * mib))
    s2=$((s1 + ESP_MIB * mib))
    last=$(($2 - GPT_OVERHEAD))
    echo "label: gpt"
    echo "start=$s1, size=$((ESP_MIB * mib)), type=$GUID_ESP, name=\"$ESP_NAME\""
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
# order (the mount module's options: all "defaults"; check 2 for the ESP, 1
# for /), and /tmp on a tmpfs when the root's disk is an SSD.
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
    if [[ $3 == yes ]]; then fstab_line tmpfs /tmp tmpfs defaults,noatime,mode=1777 0; fi
}

# crypttab_text MAPPER LUKS_UUID OPTIONS: /etc/crypttab as the fstab module
# writes it: the root's line, password none (no /crypto_keyfile.bin yet) and
# crypttabOptions (the root is LUKS and /boot isn't apart).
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
    crypttab_line "$1" "UUID=$2" none "$3"
}

# sparky_crypttab_fix FILE: sparkyhooks' fix of crypttab, once
# /crypto_keyfile.bin is there: awk '{gsub("none", "/crypto_keyfile.bin",
# $0); print}' over every line (the record isn't split again, so the
# spacing stays).
sparky_crypttab_fix() {
    awk '{gsub("none", "/crypto_keyfile.bin", $0); print}' "$1"
}

# grub_cmdline LUKS_UUID MAPPER PLYMOUTH SYSTEMD_NAMING [EXISTING...]: the
# grubcfg module's kernel parameters: kernel_params (quiet), the root's
# LUKS parameters (systemd naming, with dracut or mkinitcpio's systemd hook:
# rd.luks.uuid; else cryptdevice= and root=), splash with Plymouth, then
# each existing GRUB_CMDLINE_LINUX_DEFAULT parameter whose name isn't there
# yet, nor quiet, resume or splash.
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
# the first line whose key (leading #s dropped) is GRUB_CMDLINE_LINUX_DEFAULT,
# GRUB_DISTRIBUTOR or, with CRYPTODISK yes, GRUB_ENABLE_CRYPTODISK becomes
# KEY=VALUE; keys no line had are appended, in that order.  (GRUB_SAVEDEFAULT
# only for a btrfs, f2fs or zfs root: never here.)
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

# keyboard_default_text MODEL LAYOUT: the keyboard module's
# writeDefaultKeyboardData (/etc/default/keyboard), no variant, no options.
keyboard_default_text() {
    printf '# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\n'
    printf 'XKBMODEL="%s"\nXKBLAYOUT="%s"\nXKBVARIANT=""\nXKBOPTIONS=""\n\nBACKSPACE="guess"\n' "$1" "$2"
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

# lightdm_autologin_rewrite FILE USER: the displaymanager module's
# DMlightdm.set_autologin with autologin on: "[Seat:*]" put first unless
# a line of readlines() IS "[Seat:*]" or "[SeatDefaults]" (only a last line
# with no newline can be: every other one ends in its newline), and each
# line holding "autologin-user=" replaced by "autologin-user=USER".
lightdm_autologin_rewrite() {
    local add=yes nl=yes
    [[ ! -s $1 || $(tail -c 1 "$1" | od -An -tx1 | tr -d ' \n') == 0a ]] || nl=no
    if [[ $nl == no ]] && tail -n 1 "$1" | grep -qxE '\[(Seat:\*|SeatDefaults)\]'; then add=no; fi
    [[ $add == no ]] || printf '[Seat:*]\n'
    # Each line as it was, its newline too (a last line without one stays
    # so, unless it is replaced: the module writes "autologin-user=USER\n").
    awk -v u="$2" -v nl="$nl" '{ if (NR > 1) print prev; r = index($0, "autologin-user=") > 0; prev = r ? "autologin-user=" u : $0 }
                               END { if (NR) printf "%s%s", prev, (nl == "yes" || r ? "\n" : "") }' "$1"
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

# process_script NAME: the in-chroot script grubefiinstall (efi-install)
# and securebootinstall (signed-install) write to /tmp and run, as their
# here-documents write it (the unquoted FOO expands nothing in it).
process_script() {
    printf '#!/bin/bash\n#cd debs\ndpkg -i /debs/*.deb\ndpkg --configure -a\napt install -f -y\n#cd ..\n'
}

# sparkyfix_script USER: sparkyhooks' /tmp/sparkyfix (its $MYCODE unset).
sparkyfix_script() {
    printf '#!/bin/bash\nchown -R %s:%s /home/%s\n# \n' "$1" "$1" "$1"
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
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot losetup cryptsetup find realpath cmp od tac stat; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true

step "checking $(basename "$ISO")"
[[ $(stat -c %s "$ISO") -eq $ISO_BYTES ]] || die "$ISO is $(stat -c %s "$ISO") bytes, not $ISO_BYTES ($ISO_NAME)"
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
ESP=$(part 1) ROOTP=$(part 2)

# --- The live system: the ISO's filesystem.squashfs under a tmpfs, chrooted into ----------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.  The target is mounted inside the live root, at the
# installer's /tmp/calamares-root-*, so the live tools see it.
MAP=""
PROBE_MOVED=""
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
    # grub-probe back if a failure came while the process modules' stub
    # stood in for it.
    if [[ -n $PROBE_MOVED && -n ${T:-} && -e $T/usr/sbin/grub-probe.bak ]]; then
        rm -f "$T/usr/sbin/grub-probe"; mv -T "$T/usr/sbin/grub-probe.bak" "$T/usr/sbin/grub-probe"
    fi
    teardown
    if [[ -n $MAP && -e /dev/mapper/$MAP ]]; then cryptsetup close "$MAP"; fi
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "sparky-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-sparky "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
SQFS=$W/iso/live/filesystem.squashfs
[[ -f $SQFS ]] || die "$ISO has no /live/filesystem.squashfs"
for d in offline offlinesigned; do [[ -d $W/iso/$d ]] || die "$ISO has no /$d (the process modules' packages)"; done
mount -t squashfs -o loop,ro "$SQFS" "$W/lower"
SQ=$W/lower L=$W/live
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
osr=$L/etc/os-release; [[ -e $osr ]] || osr=$L/usr/lib/os-release
grep -qx 'ID=sparky' "$osr" 2>/dev/null || die "the ISO's live root isn't SparkyLinux (no ID=sparky in its os-release)"
# shellcheck disable=SC1090  # the ISO's os-release
echo "image: $(. "$osr" && echo "${PRETTY_NAME:-$NAME}") ($ISO_NAME; $(head -n 1 "$W/iso/.disk/info" 2>/dev/null || echo 'no .disk/info'))"
CAL=$L/usr/share/calamares
MODS=$L/usr/lib/x86_64-linux-gnu/calamares/modules
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
mkdir -p "$L/run/lock"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
# live-boot's places: the medium at /run/live/medium, the squashfs's
# contents at /run/live/rootfs/filesystem.squashfs (unpackfs.conf's source).
mkdir -p "$L/run/live/medium" "$L/run/live/rootfs/filesystem.squashfs"
mount --bind "$W/iso" "$L/run/live/medium"
mount --bind "$SQ" "$L/run/live/rootfs/filesystem.squashfs"
live() { chroot "$L" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
for t in sfdisk mkfs.fat mkfs.ext4 cryptsetup rsync systemd-machine-id-setup sed mktemp; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done

# --- What only the ISO can tell: its installer's files, as replayed below ---------------
step "checking the installer's files against what this script replays"
while read -r want f; do
    [[ -n $f ]] || continue
    [[ -f $L/$f ]] || die "the live root has no /$f"
    got=$(sha256sum "$L/$f" | awk '{ print $1 }')
    [[ $got == "$want" ]] || die "the live root's /$f isn't the one this script replays (sha256 $got)"
done <<<"$INSTALLER_SUMS"
seq_got=$(exec_sequence "$CAL/settings.conf")
[[ $seq_got == "$EXEC_SEQUENCE" ]] || die "settings.conf's exec sequence is \"$seq_got\", not \"$EXEC_SEQUENCE\""
[[ ! -e $L/etc/calamares ]] || die "the live root has /etc/calamares, which Calamares would read before /usr/share/calamares"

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
step "partitioning: $ESP_NAME ${ESP_MIB} MiB at ${ESP_START_MIB} MiB, $ROOT_NAME the rest ($total sectors of $lss bytes)"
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
# the binds).  The installer's mount point is tempfile.mkdtemp's.
TL=$(live mktemp -d /tmp/calamares-root-XXXXXXXX)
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

# --- unpackfs ---------------------------------------------------------------------------
step "unpackfs: rsync of live/filesystem.squashfs to /"
t0=$(date +%s)
set +e
live rsync -aHAXSr '--filter=-x trusted.overlay.*' --exclude /proc/ --exclude /sys/ --exclude /dev/ \
    --exclude /run/ --exclude /run/udev/ --exclude /sys/firmware/efi/efivars/ --exclude /dev/pts/ \
    /run/live/rootfs/filesystem.squashfs/ "$TL/"
rc=$?
set -e
# 23: xattrs the ESP's FAT can't hold, which the installer lets pass.
[[ $rc -eq 0 || $rc -eq 23 ]] || die "rsync failed with $rc"
[[ $(stat -c %a "$T") != 777 ]] || chmod 755 "$T"
echo "copy took $(( $(date +%s) - t0 )) s (rsync $rc), $(du -sh -x "$T" | cut -f1) in /"
# Paths written below from outside the target (by this shell, or by the live
# root's tools, whose / isn't the target's) must land inside the target as
# this shell follows their links, so that no link (absolute, a relative one
# climbing out, or a linked parent directory) lands a write on the stick's
# or the live root's own files.  WRITE_FILES are written through (and some
# read first), their own link followed, as the installer's open() and QFile
# follow it: each must resolve inside the target, its parent directories'
# links and its own followed as this shell would follow them.  PLACE_FILES
# are never written through: removed first (rm -f takes a link, not what it
# points at), renamed over (mv -T: a link, even one to a directory, is
# replaced, not entered), or made only by the target's own tools in the
# chroot (in_root, whose links resolve against the target's /).  Their own
# link may point anywhere (the image's /etc/localtime is an absolute link to
# its zoneinfo, an /etc/resolv.conf is often one to /run, and the D-Bus
# machine ID is made one to /etc/machine-id): only their directory, its
# links followed, must resolve inside the target.  WRITE_DIRS are
# directories files are written in.  Checked here and again after the
# image's own packages have run (the process modules, the packages module),
# before the later writes.
TR=$(realpath "$T")
WRITE_FILES="etc/fstab etc/crypttab etc/locale.gen etc/locale.conf etc/default/locale etc/timezone
    etc/hostname etc/hosts etc/vconsole.conf etc/X11/xorg.conf.d/00-keyboard.conf etc/default/keyboard
    etc/default/grub etc/sudoers.d/10-installer etc/lightdm/lightdm.conf root/tester-password usr/sbin/policy-rc.d
    tmp/efi-install tmp/signed-install tmp/sparkyfix etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf
    usr/share/initramfs-tools/hooks/encrypt_hook root/.ssh/authorized_keys etc/ssh/sshd_config.d/10-backshot1.conf"
PLACE_FILES="etc/localtime etc/resolv.conf etc/crypttab.bak crypto_keyfile.bin var/lib/urandom/random-seed
    var/lib/systemd/random-seed etc/machine-id var/lib/dbus/machine-id usr/sbin/grub-probe usr/sbin/grub-probe.bak
    etc/ssh/ssh_host_ed25519_key etc/ssh/ssh_host_ed25519_key.pub"
WRITE_DIRS="etc etc/default etc/ssh etc/ssh/sshd_config.d root/.ssh etc/NetworkManager/system-connections etc/netplan
    var/lib/dbus var/lib/apt/lists var/cache/apt/archives debs tmp home/$USERNAME etc/X11/xorg.conf.d
    etc/initramfs-tools/conf.d usr/share/initramfs-tools/hooks etc/sudoers.d boot/efi/EFI boot/grub"
check_writes() {
    local f d r
    for f in $WRITE_FILES $WRITE_DIRS; do
        r=$(realpath -m -- "$T/$f") || die "the image's /$f doesn't resolve (a link loop?)"
        [[ $r == "$TR"/* ]] || die "the image's /$f resolves to $r, outside the target"
    done
    for f in $PLACE_FILES; do
        d=.
        [[ $f != */* ]] || d=${f%/*}
        r=$(realpath -m -- "$T/$d") || die "the image's /$d doesn't resolve (a link loop?)"
        [[ $r == "$TR" || $r == "$TR"/* ]] || die "the image's /$d (for /$f) resolves to $r, outside the target"
    done
}
check_writes
# in_root CMD...: in the target, as the installer's target_env_call (and the
# process modules' chroot) run it; stdin from nowhere (no terminal).
in_root() { chroot "$T" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root LANG=C.UTF-8 DEBIAN_FRONTEND=noninteractive "$@" </dev/null; }
for t in dpkg apt apt-get update-initramfs lsinitramfs grub-install grub-mkconfig grub-probe locale-gen groupadd \
    useradd usermod chpasswd chown systemctl ssh-keygen which; do
    in_root sh -c "command -v $t" >/dev/null || die "the image has no $t"
done
[[ -f $T/boot/vmlinuz-$KVER && -d $T/usr/lib/modules/$KVER ]] || die "the image has no /boot/vmlinuz-$KVER and its modules"
GRUB_DEFAULTS=$T/etc/default/grub
[[ -f $GRUB_DEFAULTS ]] || die "the image has no /etc/default/grub (grubcfg would write its own)"
[[ -f $T/etc/lightdm/lightdm.conf ]] || die "the image has no /etc/lightdm/lightdm.conf"
[[ ! -e $T/etc/crypttab.bak && ! -L $T/etc/crypttab.bak ]] || die "the image has an /etc/crypttab.bak, which sparkyhooks' mv would overwrite"
dpkg_state() { in_root dpkg-query -W -f '${db:Status-Status} ${Package}\n' 2>/dev/null | awk '$1 == "installed" { print $2 }' | LC_ALL=C sort; }

# --- machineid --------------------------------------------------------------------------
step "machineid, fstab, crypttab"
# MachineIdJob::exec's order: every entropy file, then the systemd and the
# D-Bus machine IDs, removed first; then the seeds written (each one's
# directory made: the image has no /var/lib/urandom), then
# systemd-machine-id-setup, then the link.  The image's D-Bus file is a
# regular file holding its fixed ID: left there, systemd-machine-id-setup
# would take it ("Initializing machine ID from D-Bus machine ID") and every
# install would share the ISO's ID.
IMAGE_MACHINE_ID=ff8057572243789f9012bd8251a353af
ENTROPY_FILES="var/lib/urandom/random-seed var/lib/systemd/random-seed"
for e in $ENTROPY_FILES etc/machine-id var/lib/dbus/machine-id; do rm -f "$T/$e"; done
# entropy-files: the live session's seeds would be copied; fresh ones here.
for e in $ENTROPY_FILES; do
    mkdir -p "$T/${e%/*}" || die "can't make /${e%/*} for the random seed"
    (umask 077; head -c 512 /dev/urandom >"$T/$e")
done
live systemd-machine-id-setup --root="$TL" >/dev/null
[[ -s $T/etc/machine-id ]] || die "systemd-machine-id-setup made no /etc/machine-id"
[[ $(<"$T/etc/machine-id") != "$IMAGE_MACHINE_ID" ]] || die "the new /etc/machine-id is the image's ($IMAGE_MACHINE_ID)"
mkdir -p "$T/var/lib/dbus"
in_root ln -sf /etc/machine-id /var/lib/dbus/machine-id

# --- fstab ------------------------------------------------------------------------------
fstab_ssd=$(disk_ssd /sys/block "$(fstab_module_disk "$ROOTP")")
echo "fstab module: $(fstab_module_disk "$ROOTP") ssd=$fstab_ssd"
fstab_text "$ESP_UUID" "$MAP" "$fstab_ssd" >"$T/etc/fstab"
crypttab_text "$MAP" "$LUKS_UUID" "$CRYPTTAB_OPTIONS" >"$T/etc/crypttab"
sed 's/^/    /' "$T/etc/fstab" | grep -v '^    #'
sed 's/^/    /' "$T/etc/crypttab" | grep -v '^    #'

# --- locale (the time zone), keyboard, localecfg ------------------------------------------
step "time zone $TZONE, keyboard $KEYMAP, locale $LOCALE"
[[ -e $T/usr/share/zoneinfo/$TZONE ]] || die "the image has no zoneinfo for $TZONE"
# SetTimezoneJob (doChroot: no timedatectl): rm -f, its status not looked
# at, then ln -s, both in the target; then /etc/timezone through QFile
# (WriteOnly | Truncate: written through).
in_root rm -f /etc/localtime || true
in_root ln -s "/usr/share/zoneinfo/$TZONE" /etc/localtime
echo "$TZONE" >"$T/etc/timezone"
# keyboard: KEYMAP= in vconsole.conf (no converted xkb keymaps on the live
# system: the legacy kbd-model-map gives us for us), the X11 file, and
# /etc/default/keyboard (writeEtcDefaultKeyboard's default, true).
vconsole_rewrite "$T/etc/vconsole.conf" "$KEYMAP" >"$W/vconsole.conf"
cat "$W/vconsole.conf" >"$T/etc/vconsole.conf"
mkdir -p "$T/etc/X11/xorg.conf.d"
x11_keyboard_text "$KEYMAP" "" >"$T/etc/X11/xorg.conf.d/00-keyboard.conf"
keyboard_default_text pc105 "$KEYMAP" >"$W/keyboard"
cat "$W/keyboard" >"$T/etc/default/keyboard"
# localecfg: the live system has /etc/locale.gen, so the target's is
# rewritten and locale-gen runs; then locale.conf, and /etc/default/locale
# (the image's link to ../locale.conf: written through, as open() does).
locale_gen_rewrite "$T/etc/locale.gen" "$LOCALE" >"$W/locale.gen"
cat "$W/locale.gen" >"$T/etc/locale.gen"
in_root locale-gen >/dev/null
locale_conf_text "$LOCALE" >"$T/etc/locale.conf"
locale_conf_text "$LOCALE" >"$T/etc/default/locale"

# --- users ------------------------------------------------------------------------------
step "users: $USERNAME (autologin), host name $HOST"
# SetupGroupsJob: users must exist; wheel is made as a system group; then the
# autologin group (doAutologin), a plain one.
in_root getent group users >/dev/null || die "the image has no group users (users.conf: must_exist)"
made=()
for g in $GROUPS_WANTED; do
    in_root getent group "$g" >/dev/null && continue
    if [[ $g == wheel ]]; then in_root groupadd --system "$g"; else in_root groupadd "$g"; fi
    made+=("$g")
done
if ! in_root getent group "$AUTOLOGIN_GROUP" >/dev/null; then in_root groupadd "$AUTOLOGIN_GROUP"; made+=("$AUTOLOGIN_GROUP"); fi
echo "groups made: ${made[*]:-none}"
in_root useradd -m -U -s /bin/bash -c "$USERNAME" "$USERNAME"
in_root usermod -aG "$(tr ' ' ',' <<<"$GROUPS_WANTED $AUTOLOGIN_GROUP")" "$USERNAME"
in_root chown -R "$USERNAME:$USERNAME" "/home/$USERNAME"
printf '%%wheel ALL=(ALL) ALL\n' >"$T/etc/sudoers.d/10-installer"
chmod 440 "$T/etc/sudoers.d/10-installer"
# The password: one, for the user and for root (doReusePassword), hashed by
# libxcrypt's default method as SetPasswordJob's crypt_gensalt(NULL, ...)
# gives it (yescrypt); chpasswd -c YESCRYPT here.
umask 077
pw=$(head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20)
printf '%s\n' "$pw" >"$T/root/tester-password"
umask 022
chmod 600 "$T/root/tester-password"
printf '%s:%s\nroot:%s\n' "$USERNAME" "$pw" "$pw" | chroot "$T" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin chpasswd -c YESCRYPT ||
    die "chpasswd -c YESCRYPT failed: the image's shadow can't make the installer's yescrypt hash"
unset pw
for u in "$USERNAME" root; do
    [[ $(in_root getent shadow "$u" | cut -d: -f2) == '$y$'* ]] || die "$u's password isn't a yescrypt hash"
done
echo "$HOST" >"$T/etc/hostname"
hosts_text "$HOST" >"$T/etc/hosts"

# --- displaymanager, networkcfg, hwclock ----------------------------------------------
step "displaymanager (lightdm), networkcfg, hwclock; services-systemd has no units"
for dm in slim sddm gdm mdm lxdm kdm; do
    [[ ! -e $T/usr/bin/$dm && ! -e $T/usr/sbin/$dm ]] || die "the image has $dm too: the displaymanager module would set it up as well"
done
[[ -e $T/usr/sbin/lightdm || -e $T/usr/bin/lightdm ]] || die "the image has no lightdm"
# The desktop environment: the first of the module's list that is installed
# (its .desktop and its executable or TryExec); this script knows Xfce's,
# the list's xfce entry, and that none before it is there.
for d in plasma kde-plasma budgie-desktop gnome cinnamon mate enlightenment LXDE lxqt pekwm pantheon deepin; do
    [[ ! -e $T/usr/share/xsessions/$d.desktop && ! -e $T/usr/share/wayland-sessions/$d.desktop ]] ||
        die "the image has a $d session: the displaymanager module might pick it before Xfce"
done
[[ -f $T/usr/share/xsessions/xfce.desktop && -e $T/usr/bin/startxfce4 ]] || die "the image's Xfce isn't found as the displaymanager module looks for it"
# The greeter: the first .desktop in /usr/share/xgreeters (Python's sorted
# listdir: byte order; no preferred_greeters).
greeter=$(find "$T/usr/share/xgreeters" -mindepth 1 -maxdepth 1 -name '*.desktop' -printf '%f\n' 2>/dev/null | LC_ALL=C sort | head -n 1)
[[ -n $greeter ]] || die "the image has no greeter in /usr/share/xgreeters"
greeter=${greeter%.desktop}
# desktop_environment_setup, greeter_setup (the module's os.system sed on the
# live system), then set_autologin.
live sed -i -e "s/^.*user-session=.*/user-session=xfce/" "$TL/etc/lightdm/lightdm.conf"
live sed -i -e "s/^.*greeter-session=.*/greeter-session=$greeter/" "$TL/etc/lightdm/lightdm.conf"
lightdm_autologin_rewrite "$T/etc/lightdm/lightdm.conf" "$USERNAME" >"$W/lightdm.conf"
cat "$W/lightdm.conf" >"$T/etc/lightdm/lightdm.conf"
grep -E '^(\[Seat:\*\]|user-session=|greeter-session=|autologin-user=)' "$T/etc/lightdm/lightdm.conf" | sed 's/^/    lightdm.conf: /'
# networkcfg: the live session's NetworkManager connections (the image's
# stand in: none) and netplan files, and its /etc/resolv.conf: the
# rescue's, by its contents, stands in for NetworkManager's.
if [[ -d $L/etc/NetworkManager/system-connections && -d $T/etc/NetworkManager/system-connections ]]; then
    for c in "$L"/etc/NetworkManager/system-connections/*; do
        [[ -e $c || -L $c ]] || continue
        [[ ${c##*/} != LTSP && ! -e $T/etc/NetworkManager/system-connections/${c##*/} ]] || continue
        cp -P "$c" "$T/etc/NetworkManager/system-connections/"
    done
fi
[[ ! -d $L/etc/netplan ]] || die "the live root has /etc/netplan: networkcfg would write netplan files, which this script doesn't"
if [[ -s /etc/resolv.conf ]]; then
    rm -f "$T/etc/resolv.conf"
    cp -L /etc/resolv.conf "$T/etc/resolv.conf"
    chmod 644 "$T/etc/resolv.conf"
fi
in_root hwclock --systohc --utc 2>/dev/null || in_root hwclock --systohc --utc --directisa 2>/dev/null ||
    echo "hwclock: neither the RTC nor the ISA method worked (the installer goes on too)"

# --- grubefiinstall (bootloader-eficonfig): the ISO's offline grub-efi packages -----------
step "grubefiinstall: grub-efi from the ISO's /offline (dpkg -i, grub-pc out)"
before=$(dpkg_state)
# probe_stub / probe_back: the process modules' grub-probe that exits 0.
probe_stub() {
    mv -T "$T/usr/sbin/grub-probe" "$T/usr/sbin/grub-probe.bak"
    PROBE_MOVED=yes
    echo "exit 0" >"$T/usr/sbin/grub-probe"
    chmod +x "$T/usr/sbin/grub-probe"
}
probe_back() {
    rm -f "$T/usr/sbin/grub-probe"
    mv -T "$T/usr/sbin/grub-probe.bak" "$T/usr/sbin/grub-probe"
    PROBE_MOVED=""
}
probe_stub
mkdir -p "$T/boot/efi/EFI/sparky"
mkdir -p "$T/debs"
# "if [ -f /lib/live/mount/medium/offline/*.deb ]" has seven words to test:
# false, so the else: /run/live/medium/offline/*.
cp "$W"/iso/offline/* "$T/debs/"
process_script >"$T/tmp/efi-install"
chmod +x "$T/tmp/efi-install"
# The job's status is its last command's (the mv of grub-probe back): what
# dpkg and apt say is only logged.
in_root /tmp/efi-install >"$W/efi-install.log" 2>&1 || true
rm -f "$T/tmp/efi-install"
rm -rf "$T/debs"
probe_back
after=$(dpkg_state)
echo "    packages in: $(comm -13 <(echo "$before") <(echo "$after") | paste -sd ' ' -)"
echo "    packages out: $(comm -23 <(echo "$before") <(echo "$after") | paste -sd ' ' -)"
grep -E '^(dpkg|E):|rror' "$W/efi-install.log" | head -n 8 | sed 's/^/    /' || true
[[ -d $T/usr/lib/grub/x86_64-efi ]] || { tail -n 15 "$W/efi-install.log"; die "grub-efi-amd64-bin didn't go in: grub-install couldn't make an EFI GRUB"; }
in_root sh -c 'command -v efibootmgr' >/dev/null || { tail -n 15 "$W/efi-install.log"; die "efibootmgr didn't go in"; }

# --- packages ---------------------------------------------------------------------------
step "packages: apt-get --purge remove sparky-backup-* live-* calamares, autoremove"
before=$(dpkg_state)
in_root apt-get --purge -q -y remove 'sparky-backup-*' 'live-*' calamares >"$W/packages.log" 2>&1 ||
    { tail -n 15 "$W/packages.log"; die "the packages module's remove failed (the installer would stop here)"; }
in_root apt-get --purge -q -y autoremove >>"$W/packages.log" 2>&1 ||
    { tail -n 15 "$W/packages.log"; die "the packages module's autoremove failed (the installer would stop here)"; }
after=$(dpkg_state)
echo "    packages out: $(comm -23 <(echo "$before") <(echo "$after") | paste -sd ' ' -)"
check_writes

# --- luksbootkeyfile --------------------------------------------------------------------
step "luksbootkeyfile: /crypto_keyfile.bin in a second key slot"
dump=$(in_root cryptsetup luksDump "$ROOTP")
[[ $(sed -n 's/^Version:[[:space:]]*//p' <<<"$dump") == 1 ]] || die "$ROOTP isn't LUKS1"
in_root dd if=/dev/urandom of=/crypto_keyfile.bin bs=512 count=4 status=none
in_root chmod g-rwx,o-rwx /crypto_keyfile.bin
[[ $(stat -c %s.%a "$T/crypto_keyfile.bin") == "$KEYFILE_BYTES.600" ]] || die "/crypto_keyfile.bin isn't $KEYFILE_BYTES bytes, mode 600"
chroot "$T" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin cryptsetup luksAddKey --key-file=- "$ROOTP" /crypto_keyfile.bin <"$KEY"
in_root cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin "$ROOTP" || die "/crypto_keyfile.bin doesn't open $ROOTP"

# --- sparkyhooks ------------------------------------------------------------------------
step "sparkyhooks: / 755, crypttab's key field, /etc/skel into the user's home"
chmod 755 "$T"
# CHECKGRUB is a grep's output, never " ": GRUB_ENABLE_CRYPTODISK isn't
# appended here (grubcfg does it, below).
[[ -f $T/crypto_keyfile.bin ]] || die "no /crypto_keyfile.bin for sparkyhooks"
mv -T "$T/etc/crypttab" "$T/etc/crypttab.bak"
sparky_crypttab_fix "$T/etc/crypttab.bak" >"$T/etc/crypttab"
grep -v '^#' "$T/etc/crypttab" | sed 's/^/    crypttab: /'
# TARGETUSER: /etc/passwd's lines holding 1000, their first field.
tu=$(grep 1000 "$T/etc/passwd" | awk -F ":" '{print $1}' || true)
[[ $tu == "$USERNAME" ]] || die "sparkyhooks would take \"$(paste -sd ' ' - <<<"$tu")\" for the user (the lines of /etc/passwd holding 1000)"
mkdir -p "$T/home/$tu"
live sh -c 'cd /etc/skel && rsync -ar . "$1"' sh "$TL/home/$tu"
sparkyfix_script "$tu" >"$T/tmp/sparkyfix"
chmod +x "$T/tmp/sparkyfix"
in_root /tmp/sparkyfix
rm -f "$T/tmp/sparkyfix"

# --- securebootinstall ------------------------------------------------------------------
# "[ -f /sys/firmware/efi/efivars/SecureBoot-* ]": the variable is there
# whether Secure Boot is on or off.
sb_var=no
compgen -G '/sys/firmware/efi/efivars/SecureBoot-*' >/dev/null && sb_var=yes
if [[ $sb_var == yes ]]; then
    step "securebootinstall: the ISO's /offlinesigned (shim, signed GRUB, fwupd, mokutil)"
    before=$(dpkg_state)
    mkdir -p "$T/debs"
    cp "$W"/iso/offlinesigned/* "$T/debs/"
    probe_stub
    process_script >"$T/tmp/signed-install"
    chmod +x "$T/tmp/signed-install"
    in_root /tmp/signed-install >"$W/signed-install.log" 2>&1 || true
    rm -f "$T/tmp/signed-install"
    rm -rf "$T/debs"
    if [[ ! -d $T/boot/efi/EFI/debian ]]; then
        mkdir -p "$T/boot/efi/EFI/debian"
        cp "$T"/boot/efi/EFI/sparky/* "$T/boot/efi/EFI/debian/" 2>/dev/null || true
    fi
    probe_back
    after=$(dpkg_state)
    echo "    packages in: $(comm -13 <(echo "$before") <(echo "$after") | paste -sd ' ' -)"
    grep -E '^(dpkg|E):|rror|Failed: grub-install' "$W/signed-install.log" | head -n 8 | sed 's/^/    /' || true
else
    step "securebootinstall: no SecureBoot EFI variable on this machine, nothing to do"
fi
check_writes

# --- initramfscfg, initramfs ------------------------------------------------------------
step "initramfscfg (encrypt_hook) and initramfs (update-initramfs -k all -c -t)"
cp --preserve=mode,timestamps "$MODS/initramfscfg/encrypt_hook" "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
chown 0:0 "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
chmod 755 "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
printf 'UMASK=0077\n' >"$T/etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf"
in_root update-initramfs -k all -c -t >"$W/initramfs.log" 2>&1 || { tail -n 15 "$W/initramfs.log"; die "update-initramfs failed"; }
grep -iE 'warning|error' "$W/initramfs.log" | head -n 5 | sed 's/^/    /' || true
INITRD=/boot/initrd.img-$KVER
[[ -s $T$INITRD ]] || die "no $INITRD"
initrd_list=$(in_root lsinitramfs "$INITRD")
grep -qE '^(\./)?cryptroot/crypttab$' <<<"$initrd_list" || die "the initramfs has no cryptroot/crypttab: it couldn't unlock the root"
grep -qE '^(\./)?etc/crypttab$' <<<"$initrd_list" || die "the initramfs has no etc/crypttab (encrypt_hook)"
grep -qE '^(\./)?crypto_keyfile\.bin$' <<<"$initrd_list" || die "the initramfs has no crypto_keyfile.bin (encrypt_hook): the root's would be a second prompt"
! grep -qE '^(\./)?(lib/live/|scripts/live$)' <<<"$initrd_list" || echo "    (the initramfs still has live-boot's scripts)"
echo "    $INITRD: cryptroot/crypttab, etc/crypttab, crypto_keyfile.bin"

# --- grubcfg ----------------------------------------------------------------------------
step "grubcfg, the boot loader"
plymouth=no; in_root sh -c 'which plymouth' >/dev/null 2>&1 && plymouth=yes
sdnaming=no; in_root sh -c 'which dracut' >/dev/null 2>&1 && sdnaming=yes
if in_root sh -c 'grep -q "^HOOKS.*systemd" /etc/mkinitcpio.conf' 2>/dev/null; then sdnaming=yes; fi
[[ $sdnaming == no ]] || die "the image has dracut on PATH: grubcfg would write rd.luks.uuid=, which this script doesn't expect"
# shellcheck disable=SC2046
cmdline=$(grub_cmdline "$LUKS_UUID" "$MAP" "$plymouth" "$sdnaming" $(grub_default_params "$GRUB_DEFAULTS"))
grub_default_rewrite "$GRUB_DEFAULTS" "$cmdline" "$DISTRIBUTOR" yes >"$W/grub.default"
rm "$GRUB_DEFAULTS"
cat "$W/grub.default" >"$GRUB_DEFAULTS"
grep -E '^GRUB_(CMDLINE_LINUX_DEFAULT|DISTRIBUTOR|ENABLE_CRYPTODISK|DISABLE_OS_PROBER)=' "$GRUB_DEFAULTS" | sed 's/^/    /'

# --- bootloader -------------------------------------------------------------------------
in_root grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=$EFI_ID --force
# installEFIFallback: EFI/Sparky/grubx64.efi copied (shutil.copy2) to
# bootx64.efi in the ESP's EFI/boot directory, in whatever case it has (the
# FAT's lookups ignore case: EFI/Sparky is grubefiinstall's EFI/sparky).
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
in_root grub-mkconfig -o /boot/grub/grub.cfg 2>"$W/grub-mkconfig.log" || { tail -n 10 "$W/grub-mkconfig.log"; die "grub-mkconfig failed"; }
cfg=$T/boot/grub/grub.cfg
nodash=${LUKS_UUID//-/}
# KVER's "." and "+" taken as themselves in the patterns.
kre=$(sed 's/[.+]/\\&/g' <<<"$KVER")
grep -qE "^[[:space:]]*linux[[:space:]]+/boot/vmlinuz-${kre}[[:space:]]" "$cfg" || die "/boot/grub/grub.cfg doesn't boot /boot/vmlinuz-$KVER"
grep -qE "^[[:space:]]*initrd[[:space:]](.*[[:space:]])?/boot/initrd\.img-${kre}\$" "$cfg" || die "/boot/grub/grub.cfg doesn't load $INITRD"
grep -qE "^[[:space:]]*cryptomount -u ($nodash|$LUKS_UUID)" "$cfg" || die "/boot/grub/grub.cfg has no cryptomount for the root's volume"
! grep -q '^[[:space:]]*menuentry .*(on /dev/' "$cfg" || die "/boot/grub/grub.cfg lists another disk's system (os-prober ran)"
# What opens the volume before grub.cfg: the signed GRUB (shim beside it)
# reads EFI/<id>/grub.cfg (grub-install's), an unsigned one has it built in.
signed=no; [[ -s $efi_dir/$EFI_ID/shimx64.efi ]] && signed=yes
early=""
for f in "$efi_dir/$EFI_ID/grub.cfg" "$efi_dir/$EFI_ID/grubx64.efi"; do
    [[ -s $f ]] && grep -qaE "cryptomount -u ($nodash|$LUKS_UUID)" "$f" && { early=${f#"$efi/"}; break; }
done
echo "GRUB: shim beside it: $signed; cryptomount -u for the root's volume in: ${early:-nothing found (unverified until rehearsal)}"
partuuid=$(blkid -s PARTUUID -o value "$ESP")
nvram=$(in_root efibootmgr -v)
grep -iE "\\\\EFI\\\\$EFI_ID\\\\(shim|grub)x64\\.efi" <<<"$nvram" | grep -i "$partuuid" >/dev/null ||
    die "grub-install made no NVRAM entry for EFI/$EFI_ID/{shim,grub}x64.efi on $ESP ($partuuid)"

# --- securebootfix ----------------------------------------------------------------------
# '[ ! -f "$DEVCHROOT/boot/efi/EFI/debian/*.efi" ]' tests that very name: always
# true, so EFI/sparky/'s files are always copied (cp without -r: no
# directories).
if [[ $sb_var == yes ]]; then
    step "securebootfix: EFI/sparky/* to EFI/debian/"
    mkdir -p "$T/boot/efi/EFI/debian"
    cp "$T"/boot/efi/EFI/sparky/* "$T/boot/efi/EFI/debian/" 2>/dev/null || true
fi

# umount (C++, emergency true) copies no log; the teardown below unmounts.

# --- BackShot1's SSH ---------------------------------------------------------------------
step "SSH for BackShot1: openssh-server, root by key only, the fixed host key"
printf '#!/bin/sh\nexit 101\n' >"$T/usr/sbin/policy-rc.d"
chmod 755 "$T/usr/sbin/policy-rc.d"
extra=()
for p in openssh-server avahi-daemon; do
    [[ $(in_root dpkg-query -W -f '${db:Status-Status}' "$p" 2>/dev/null) == installed ]] || extra+=("$p")
done
if [[ ${#extra[@]} -gt 0 ]]; then
    echo "installing ${extra[*]} (apt-get update first: the image has no package lists)"
    in_root apt-get -q update >"$W/apt.log" 2>&1 || { tail -n 10 "$W/apt.log"; die "apt-get update failed (no network?)"; }
    in_root apt-get -y -q install "${extra[@]}" >>"$W/apt.log" 2>&1 || { tail -n 10 "$W/apt.log"; die "apt-get install ${extra[*]} failed"; }
fi
rm -f "$T/usr/sbin/policy-rc.d"
find "$T/var/lib/apt/lists" -maxdepth 1 -type f ! -name lock -delete
rm -f "$T"/var/cache/apt/archives/*.deb "$T"/var/cache/apt/*.bin
check_writes
grep -qE '^[[:space:]]*Include[[:space:]]+/etc/ssh/sshd_config\.d/\*\.conf' "$T/etc/ssh/sshd_config" ||
    die "the image's /etc/ssh/sshd_config doesn't include sshd_config.d/*.conf"
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -d -m 755 "$T/etc/ssh/sshd_config.d"
printf '# BackShot1: root by key only (sparky-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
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

step "tidying and checking"
cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" &&
    cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
[[ $(stat -c %a "$T/crypto_keyfile.bin") == 600 ]] || die "/crypto_keyfile.bin isn't mode 600"
[[ -z $PROBE_MOVED && ! -e $T/usr/sbin/grub-probe.bak ]] || die "grub-probe wasn't put back"
[[ ! -e $T/usr/sbin/policy-rc.d ]] || die "the build's policy-rc.d is still there"
# The passphrase in no file of the new system's /etc, /root or /boot (read
# by grep from the key file: never a command line).
leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" 2>/dev/null || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"
gone=$(in_root dpkg-query -W -f '${db:Status-Status} ${Package}\n' calamares live-boot live-config live-tools sparky-backup-core 2>/dev/null | awk '$1 == "installed"' || true)
[[ -z $gone ]] || die "the packages module's packages are still installed: $gone"

step "facts"
lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE "$DISK"
live cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID|Cipher name|Cipher mode|Hash spec|MK bits):|^Key Slot [0-9]: ENABLED' || true
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS -R "$T" | grep -vE " (proc|sysfs|tmpfs|efivarfs|devtmpfs|devpts) " | sed "s|^$T|/|; s|^//|/|"
grep -v '^#' "$T/etc/crypttab"
grep -E '^GRUB_(DISTRIBUTOR|CMDLINE_LINUX_DEFAULT|CMDLINE_LINUX|ENABLE_CRYPTODISK)=' "$GRUB_DEFAULTS"
grep -m 3 -E '^\s*(cryptomount|linux|initrd)\s' "$cfg"
find "$T/boot/efi" -type f | sed "s|^$T||" | sort
cmp -s "$efi_dir/$EFI_ID/grubx64.efi" "$boot_dir/bootx64.efi" && echo "the fallback ${boot_dir#"$T"}/ holds GRUB (grubx64.efi)"
in_root efibootmgr -v | grep -Ev '^ +(dp|data):' || true
in_root dpkg-query -W -f '${db:Status-Status} ${Package} ${Version}\n' grub-pc grub-efi-amd64 grub-efi-amd64-signed shim-signed \
    efibootmgr fwupd mokutil openssh-server 2>/dev/null || true
echo "default target: $(in_root systemctl get-default 2>&1 || true)"
for u in ssh avahi-daemon NetworkManager lightdm display-manager; do echo "$u: $(in_root systemctl is-enabled "$u" 2>&1 || true)"; done
in_root id "$USERNAME"
ls -l "$T/crypto_keyfile.bin" "$T/etc/crypttab" "$T/etc/crypttab.bak" "$T/root/tester-password" "$T$INITRD"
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
echo BKO-SPARKY-INSTALL-OK
