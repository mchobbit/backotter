#!/bin/bash
# Install Peppermint OS, the Devuan edition (peppermint_devuan-amd64.iso:
# Devuan 6 excalibur, XFCE), with runit as init, on a real machine from
# another running Linux (the BackOtter rescue stick), the way its own
# installer, Calamares 3.3.14 with kpmcore 24.12.3, does "Erase disk" with
# "Encrypt system" and runit ticked on its package page, for BackShot1
# (docs/design/peppermint.md).  The installer's exec sequence (the ISO's
# /etc/calamares/settings.conf) is replayed step by step from its settings
# and module code, Peppermint's own Python modules (pep-grub-tool,
# pep-cleanup-tool) included, and the tools it runs on the live system
# (sfdisk, mkfs, cryptsetup, rsync, sed) are the live system's own: the ISO's
# live/live.squashfs under a tmpfs overlay, chrooted into, as the live
# session is.  As root, on the rescue, with a wired network:
#
#   peppermint-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       peppermint_devuan-amd64.iso; its size and SHA-512 (the one
#             Peppermint publishes and signs) are checked here
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the volume's passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at the
#             installer's "Encrypt system", and at GRUB's prompt at each boot)
#
# The disk, as Calamares 3.3.14 and kpmcore 24.12.3 make it (UEFI, GPT; the
# partition module's doAutopartition; partition.conf: ESP 300M named EFI,
# initialSwapChoice none, ext4, no partitionLayout, luksGeneration unset:
# luks1):
#   p1  at 2 MiB, 300 MiB, GPT name EFI, FAT32 (mkfs.fat -F32 -I -v), no
#       file system label, /boot/efi
#   p2  the rest, to the 67th sector from the end, GPT name root: LUKS1
#       (kpmcore's luksFormat: -s 512 --type luks1, cryptsetup's other
#       defaults), opened as luks-<LUKS UUID>, holding ext4 (mkfs.ext4 -qF),
#       no label, at /.  /boot is in it: GRUB opens it (cryptodisk).
# No swap.  mount.conf has no mountOptions, so every mount and fstab line
# takes "defaults"; /tmp a tmpfs when the root's disk is an SSD (fstab.conf's
# tmpOptions; the A100's NVMe is one).
#
# As shipped this install can't boot (docs/design/peppermint.md); this
# script makes these changes to the installer's sequence, and no others but
# those listed further down:
#   1. cryptsetup-initramfs, which the ISO lacks (no cryptroot hook: nothing
#      in the initramfs could open the root), goes in before initramfscfg:
#      the exact .deb that matches the image's cryptsetup (2:2.7.5-2),
#      fetched from Devuan's or Debian's archive by the image's curl, its
#      size and SHA-256 checked (the ones the image's signed apt lists give),
#      then dpkg -i in the target.
#   2. pep-grub-tool: GRUB_ENABLE_CRYPTODISK=y added to /etc/default/grub
#      first (no grubcfg module runs, so nothing else sets it, and
#      grub-install refuses an encrypted /boot without it); its grub-install
#      (--target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=
#      peppermint --recheck --removable --force) and update-grub must
#      succeed (the module ignores both statuses).  --removable: GRUB, behind
#      shim, in EFI/BOOT/ only, and no NVRAM entry.  Its BIOS branch (which
#      guesses the disk, and can take the stick) is never taken: this script
#      refuses a machine not booted by UEFI.
#   3. luksbootkeyfile runs before fstab, not after packages: /crypto_keyfile.bin
#      (2048 random bytes, mode 600) is in the target and in a second key
#      slot when the fstab module writes crypttab (so its key field is the
#      file: luks-<UUID> UUID=<UUID> /crypto_keyfile.bin luks,keyscript=/bin/cat)
#      and when initramfscfg's encrypt_hook copies it into the initramfs;
#      after the packages module, update-initramfs -u -k all makes the
#      initramfs once more and it is checked: cryptroot's crypttab and the
#      key file are in it, so GRUB's is the only prompt.
#   4. pep-cleanup-tool removes /etc/sudoers.d/pep-live, a name the image
#      doesn't have: the file it means, 99-pep-live (pep-live ALL=(ALL)
#      NOPASSWD:ALL, for the live user it deletes), is removed too.
#
# Then (the rest of the sequence): users "tester" in users.conf's
# defaultGroups (UID 1001: the live user pep-live still holds 1000 when the
# users module runs, and pep-cleanup-tool deletes it after), no autologin
# (doAutologin's default, off), a random password in /root/tester-password
# (mode 600, printed nowhere), yescrypt; root's stays locked
# (setRootPassword false); the locale en_US.UTF-8, the time zone
# Europe/Paris, the US keyboard.  The packages module removes live-* and
# calamares: its whole list, as the installer passes it (apt-get says of
# the four names the image hasn't installed "not installed, so not removed"
# and exits 0; live-config-systemd, not in Devuan's archive, is still a name
# apt's cache has, from refractasnapshot-base's Recommends), then
# autoremoves (calamares's KDE and Qt libraries, rsync, squashfs-tools and
# more), then installs runit-init (the package page's runit, a non-critical
# group: try_install, from the image's own apt lists, so from the network;
# runit-init replaces sysvinit-core, and live-config-sysvinit with it).  A stock installer-made
# system otherwise: GRUB asks for the passphrase before Linux (LUKS1,
# cryptodisk), and the initramfs opens the volume with the key file, so that
# is the only prompt; BackShot1 can't make it hands-free (family A, as
# Sparky's: docs/design/peppermint.md).  Then, for BackShot1 only:
# openssh-server from Devuan's archive (the image has no sshd), root by key
# only over SSH, the fixed host key; avahi-daemon (the image's, started at
# boot) for HOSTNAME.local.  The passphrase is read only by cryptsetup, from
# KEYS_DIR on its stdin: never printed, logged, copied or put on a command
# line, and checked to be in no file of the new system's /etc, /root or
# /boot.  Prints BKO-PEPPERMINT-INSTALL-OK.
#
# Where this is not the installer, besides the four changes:
#   - mount.conf's /dev entry has "options: bind" as a string, which the
#     mount module joins to "b,i,n,d": its mount fails with a warning, and
#     pep-grub-tool binds /dev (and /dev/pts, /proc, /sys) only for itself.
#     Here /dev and /dev/pts are bound from the mount step on: cryptroot's
#     hook (change 1) and apt need the devices.  efivarfs isn't mounted in
#     the target, as by the installer (3.3's mount module no longer reads
#     extraMountsEfi)
#   - machineid's entropy-copy would copy the live session's random seeds;
#     fresh 512-byte ones (mode 600) stand in for them
#   - networkcfg copies the live session's /etc/resolv.conf (its DHCP one):
#     the rescue's, its contents as a plain file, stands in
#   - every apt-get and dpkg run in the target gets DEBIAN_FRONTEND=
#     noninteractive, no terminal and a policy-rc.d (no daemon started in
#     the chroot); the downloaded .debs are removed after (the image's own
#     in /var/cache/apt/archives stay).  runit-helper's postinst returns at
#     once when policy-rc.d denies the start, before it links the service
#     into /etc/runit/runsvdir/default: so after each install, each
#     runit-helper postinst call of the new packages' postinsts (runit's
#     default-syslog, getty-run's gettys, openssh-server's ssh) runs again,
#     as dpkg would have run it, the policy-rc.d gone (runit_enable).  It
#     starts nothing: the target's /run has no runit.stopit, so it isn't
#     runit's.  The third rehearsal booted without them: no sshd
#   - should runit-init not install from the image's apt lists (a .deb gone
#     from the archive since 2026-07-09), apt-get update and once more, the
#     image's lists put back after (the user chose runit: it must go in);
#     openssh-server the same way
#   - luksopenswaphookcfg (no swap), plymouthcfg (no theme configured) and
#     shellprocess (no configuration anywhere) do nothing; umount copies no
#     log; none of them is run
# What only the ISO can tell is checked here and stops the run when it
# differs: the ISO's size and SHA-512, then each installer file this replay
# was written from, by its SHA-256 (INSTALLER_SUMS), and the versions of
# calamares, kpmcore and cryptsetup in the image.

set -euo pipefail
USAGE="usage: peppermint-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_SHA512=79a0acb217ac341f5dbb08f20be77a18f98dd04d99602d01f50942c947832a9be4a03298569cc70c0fff700ad2c6a98a193536932fd9fda8e66fe09d81ef418c
ISO_BYTES=1984790528
ISO_NAME=peppermint_devuan-amd64.iso
# The installer's layout (partition.conf: the ESP 300M named EFI;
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
# fstab.conf's crypttabOptions.
CRYPTTAB_OPTIONS=luks,keyscript=/bin/cat
# pep-grub-tool's grub-install, as it runs it (--removable: the id names
# nothing on the ESP).
EFI_ID=peppermint
# The kernel in the image.
KVER=6.12.86+deb13-amd64
# users.conf's defaultGroups, in its order; sudoersGroup.
GROUPS_WANTED="cdrom floppy sudo audio dip video plugdev netdev lpadmin scanner bluetooth"
SUDO_GROUP=sudo
# The live user, which pep-cleanup-tool deletes.
LIVE_USER=pep-live
# packages.conf's remove list, as it has it (live-config-systemd twice),
# and the names in it the image has installed (sorted), which the remove
# purges, and only those: the rest (live-config-systemd, live-task-*,
# calamares-settings-debian) apt-get leaves as not installed.
PKG_REMOVE="live-boot live-boot-doc live-config live-config-doc live-config-systemd live-config-systemd live-tools live-task-localisation live-task-recommended calamares-settings-debian calamares"
PKG_INSTALLED="calamares live-boot live-boot-doc live-config live-config-doc live-tools"
# netinstall-packages.yaml's runit entry.
INIT_PKG=runit-init
# Change 1: the image's cryptsetup, and the cryptsetup-initramfs that goes
# with it, as the image's apt lists (signed by Devuan's InRelease) give it.
CRYPTSETUP_VERSION=2:2.7.5-2
CI_DEB=cryptsetup-initramfs_2.7.5-2_all.deb
CI_BYTES=41676
CI_SHA256=da032fdf8c260a33af292b42c248e82da715b9570addcccbd7e3bfe3789dcb38
CI_URLS="http://deb.devuan.org/merged/pool/DEBIAN/main/c/cryptsetup/$CI_DEB
http://deb.debian.org/debian/pool/main/c/cryptsetup/$CI_DEB
https://snapshot.debian.org/archive/debian/20250815T000000Z/pool/main/c/cryptsetup/$CI_DEB"
# The image's own D-Bus machine ID (it has no /etc/machine-id).
IMAGE_MACHINE_ID=db459b69dd0d7f987d87281e6a4f4ed7
# settings.conf's exec sequence, which this script replays.
EXEC_SEQUENCE="partition mount unpackfs machineid fstab locale keyboard localecfg users displaymanager networkcfg hwclock initramfscfg initramfs pep-grub-tool pep-cleanup-tool packages luksbootkeyfile luksopenswaphookcfg plymouthcfg shellprocess umount"
# What a person picks in the installer's pages.
TZONE=Europe/Paris
LOCALE=en_US.UTF-8
KEYMAP=us
USERNAME=tester
W=/run/bko-peppermint
umask 022    # the installer's: the files written below get its modes

die() { echo "peppermint-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# The installer's files this replay was written from (in the live root),
# by sha256: if one differs, the replay below is not that installer's.
INSTALLER_SUMS="
bd7c91598e46f93b36f1423d87a1fb23e194438a7a49f9c49f752dd721458884 etc/calamares/settings.conf
34f4b74ff5d6682af6af35a8636122fbfa120def0363dacaa86ab6f859e47557 usr/share/calamares/branding/peppermint/branding.desc
5f13102f80fbbf1656abc68673119ff452976e3c2f9638c529580bcc51be9248 etc/calamares/modules/partition.conf
10f63aece641dad67697d83d7fcb372ea2026baa12b02bc07e21811e41fce39a etc/calamares/modules/mount.conf
a5ca21a0d34fcbd6215868ef0bd6882513bc748dbfe38e8eaa845ee2cd13a6d9 etc/calamares/modules/unpackfs.conf
260a0f974c7e11bf1231613bedd314f18e69f3a324504c1be8e2a18c622245fe etc/calamares/modules/machineid.conf
51a09ea9f5b083792ae1da20672f1abb64c6b8b96cfffb9e1f761ffabd37f538 etc/calamares/modules/fstab.conf
487b8e5d9a159f4bcc08fc1198a000303f2cf46ae04a9cfcf0f20a70d2749c1a etc/calamares/modules/locale.conf
d40393666ba05c24fc69bdc1c54be6e0c99b50d45819db5d46efa312a93fbad0 etc/calamares/modules/users.conf
8b582e77614e69d42ed7be8683487b7c4013efe6c1a168cb6e09c57984fa9fa9 etc/calamares/modules/displaymanager.conf
fffb96e47bddc842c443ea5f2315cd7082791bab8010d02a6047791c722565e2 etc/calamares/modules/packages.conf
7e2c0f98696df5acd014d267813a9a5d74cdccbd008ca11b4e18278662dd7e10 etc/calamares/modules/netinstall-packages.conf
b81ce13fd0e0e85e31a8d19da20a8602790984a41e556a326f23fb43d7a07f9a etc/calamares/modules/netinstall-packages.yaml
8f98b3607b394ef6c46012376b3bb177da502f5674ab6c307b84f3f37878840f etc/calamares/modules/luksopenswaphookcfg.conf
3c1476cbd45a46fb1e3dac810f26cb6f1476bef1dfd0625e55c0a86c7032aa52 etc/calamares/modules/bootloader.conf
81b6d748d6665f4dfdfc16668aa8149406bd05962e86574ab6abe32f900b11ef usr/lib/x86_64-linux-gnu/calamares/modules/pep-grub-tool/main.py
fa6c9ba3ec3b24f331d2e691cebed3cc00186ea2c25dd8340785486655b522a2 usr/lib/x86_64-linux-gnu/calamares/modules/pep-cleanup-tool/main.py
d854512fe36321c7b9512c5e3d59b8897be6e7ab743bc02246b0e390bd3520ee usr/lib/x86_64-linux-gnu/calamares/modules/initramfscfg/main.py
01efa9fbb2405003b75dc3924de3b08d7e99e20bcb7558c7d29b691fef8c3395 usr/lib/x86_64-linux-gnu/calamares/modules/initramfscfg/encrypt_hook
d9f6e5f455c783f18d17ee07383807d41b5dc6a097b024d4c97ddc9c0ae51a17 usr/lib/x86_64-linux-gnu/calamares/modules/fstab/main.py
55276ab7b4b0811cc225c17c76e8f6346f482caa9858f9d79b54b8a4f54f9351 usr/lib/x86_64-linux-gnu/calamares/modules/displaymanager/main.py
f331943ac14fe90c51d9c1906de59f58760feaa51df5e143add4885aa068a5cc usr/lib/x86_64-linux-gnu/calamares/modules/localecfg/main.py
421d5ff47bb050e828fae449312e262c9f98b75de1b1c999b57fa5a41f7a926d usr/lib/x86_64-linux-gnu/calamares/modules/networkcfg/main.py
54c7381979743cb859a6671549fa4ddddf0ec7b1b5a774c6c346eba817132823 usr/lib/x86_64-linux-gnu/calamares/modules/packages/main.py
32d4d724506271f519f004a8f23cd27ecb714216dfd39e31040ebe978aff4e26 usr/lib/x86_64-linux-gnu/calamares/modules/unpackfs/main.py
3bb0b534844cac76035b8b0519d2e439dfa03aa05ccbd93be10426786fbe11cb usr/lib/x86_64-linux-gnu/calamares/modules/mount/main.py
b9821643c4e177741dd24a8663ec3dfd198d9d1e2ed0c0136afa16824d78aea0 usr/lib/x86_64-linux-gnu/calamares/modules/hwclock/main.py
63064802793fd9b0aa19ce6864b153527552fc605a22dacd68bdbccc7a95a703 usr/lib/x86_64-linux-gnu/calamares/modules/plymouthcfg/main.py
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
    ! LC_ALL=C grep -q '[^ -~]' "$1" || die "$1 has a character that isn't printable ASCII: it must be typeable at GRUB's prompt"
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
# for /), and /tmp on a tmpfs when the root's disk is an SSD (tmpOptions'
# ssd entry).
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

# crypttab_text MAPPER LUKS_UUID PASSWORD OPTIONS: /etc/crypttab as the
# fstab module writes it: the root's line, PASSWORD /crypto_keyfile.bin when
# that file is in the target (else none), and crypttabOptions (the root is
# LUKS and /boot isn't apart).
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
    crypttab_line "$1" "UUID=$2" "$3" "$4"
}

# grub_enable_cryptodisk FILE: FILE with GRUB_ENABLE_CRYPTODISK=y (change
# 2): the first line setting it (or a commented-out one) becomes
# GRUB_ENABLE_CRYPTODISK=y, else the line is appended; every other line as
# it was.
grub_enable_cryptodisk() {
    awk '{ l = $0; sub(/^[ \t]*#*[ \t]*/, "", l)
           if (!done && l ~ /^GRUB_ENABLE_CRYPTODISK[ \t]*=/) { print "GRUB_ENABLE_CRYPTODISK=y"; done = 1; next }
           print }
         END { if (!done) print "GRUB_ENABLE_CRYPTODISK=y" }' "$1"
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

# lightdm_autologin_off FILE: the displaymanager module's DMlightdm
# set_autologin with autologin off: "[Seat:*]" put first unless some line
# (as readlines gives it, its newline kept) is "[Seat:*]" or
# "[SeatDefaults]", which only an unterminated last line can be; every line
# holding "autologin-user=" becomes "#autologin-user=".
lightdm_autologin_off() {
    local add=yes nl=yes
    [[ ! -s $1 || $(tail -c 1 "$1" | od -An -tx1 | tr -d ' \n') == 0a ]] || nl=no
    if [[ $nl == no ]] && tail -n 1 "$1" | grep -qxE '\[(Seat:\*|SeatDefaults)\]'; then add=no; fi
    [[ $add == no ]] || printf '[Seat:*]\n'
    # Each line as it was, its newline too (a last line without one stays
    # so, unless it is replaced: the module writes "#autologin-user=\n").
    awk -v nl="$nl" '{ if (NR > 1) print prev; r = index($0, "autologin-user=") > 0; prev = r ? "#autologin-user=" : $0 }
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

# deb_ok FILE BYTES SHA256: FILE is that size and has that SHA-256.
deb_ok() {
    [[ -f $1 && $(wc -c <"$1" | tr -d ' ') == "$2" && $(sha256sum "$1" | awk '{ print $1 }') == "$3" ]]
}

# --- Arguments --------------------------------------------------------------------------
[[ $# -eq 4 ]] || die "$USAGE"
SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
[[ $EUID -eq 0 ]] || die "run it as root"
# pep-grub-tool's BIOS branch guesses the disk (the first of vd*, sd*,
# nvme*: possibly the stick); UEFI only, so it is never taken.
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
[[ $(cat /sys/firmware/efi/fw_platform_size 2>/dev/null || echo 64) == 64 ]] || die "the firmware isn't 64-bit: pep-grub-tool installs GRUB for x86_64-efi only"
[[ -s $ISO ]] || die "no $ISO"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
KEY=$KEYS/disk-passphrase
check_passphrase "$KEY"
for t in lsblk findmnt blkid blockdev wipefs udevadm sha512sum sha256sum chroot losetup cryptsetup find realpath cmp od tac stat; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true

step "checking $(basename "$ISO")"
[[ $(stat -c %s "$ISO") -eq $ISO_BYTES ]] || die "$ISO is $(stat -c %s "$ISO") bytes, not $ISO_BYTES ($ISO_NAME)"
sum=$(sha512sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA512" ]] || die "$ISO's SHA-512 is $sum, not $ISO_SHA512 ($ISO_NAME)"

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

# --- The live system: the ISO's live.squashfs under a tmpfs, chrooted into ----------------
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
        echo "peppermint-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-peppermint "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
SQFS=$W/iso/live/live.squashfs
[[ -f $SQFS && -f $W/iso/live/vmlinuz ]] || die "$ISO has no /live/live.squashfs or /live/vmlinuz"
mount -t squashfs -o loop,ro "$SQFS" "$W/lower"
SQ=$W/lower L=$W/live
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
osr=$L/usr/lib/os-release
grep -qx 'ID="peppermint"' "$osr" 2>/dev/null && grep -qx 'VERSION_CODENAME="excalibur"' "$osr" ||
    die "the ISO's live root isn't Peppermint's Devuan edition (no ID=\"peppermint\" and VERSION_CODENAME=\"excalibur\" in its os-release)"
# shellcheck disable=SC1090  # the ISO's os-release
echo "image: $(. "$osr" && echo "${PRETTY_NAME:-$NAME}") ($ISO_NAME)"
CAL=$L/etc/calamares
MODS=$L/usr/lib/x86_64-linux-gnu/calamares/modules
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
mkdir -p "$L/run/lock"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
# live-boot's place for the medium (unpackfs.conf's source is
# /run/live/medium/live/live.squashfs).
mkdir -p "$L/run/live/medium"
mount --bind "$W/iso" "$L/run/live/medium"
live() { chroot "$L" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
for t in sfdisk mkfs.fat mkfs.ext4 cryptsetup rsync sed mktemp dpkg-query; do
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
# The modules this replay takes at their built-in defaults have no
# configuration anywhere Calamares looks.
[[ ! -e $L/usr/share/calamares/settings.conf && ! -e $L/usr/share/calamares/modules ]] ||
    die "the live root has /usr/share/calamares/settings.conf or modules/"
for c in keyboard localecfg networkcfg hwclock initramfscfg initramfs luksbootkeyfile plymouthcfg shellprocess umount; do
    [[ ! -e $CAL/modules/$c.conf ]] || die "the live root has /etc/calamares/modules/$c.conf, which this script doesn't replay"
done
pkg_ver() { live dpkg-query -W -f '${db:Status-Status} ${Version}' "$1" 2>/dev/null | awk '$1 == "installed" { print $2 }'; }
[[ $(pkg_ver calamares) == 3.3.14-1 ]] || die "the live root's calamares isn't 3.3.14-1"
[[ $(pkg_ver libkpmcore12) == 24.12.3-2 ]] || die "the live root's kpmcore isn't 24.12.3-2"
[[ $(pkg_ver cryptsetup) == "$CRYPTSETUP_VERSION" ]] || die "the live root's cryptsetup isn't $CRYPTSETUP_VERSION (change 1's .deb goes with that one)"
[[ -z $(pkg_ver cryptsetup-initramfs) && ! -e $L/usr/share/initramfs-tools/hooks/cryptroot ]] ||
    die "the image has cryptsetup-initramfs already: change 1 isn't what this ISO needs"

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
# mountOptions, so "defaults" for each.  /dev: see the header (bound here,
# its /dev/pts too).  The installer's mount point is tempfile.mkdtemp's.
TL=$(live mktemp -d /tmp/calamares-root-XXXXXXXX)
T=$L$TL
step "mounting the target at $TL"
mount -t ext4 -o defaults "/dev/mapper/$MAP" "$T"
mkdir -p "$T/boot/efi"; mount -t vfat -o defaults "$ESP" "$T/boot/efi"
mkdir -p "$T/dev"; mount --bind /dev "$T/dev"
mkdir -p "$T/dev/pts"; mount --bind /dev/pts "$T/dev/pts"
mkdir -p "$T/proc"; mount -t proc -o defaults proc "$T/proc"
mkdir -p "$T/run"; mount -t tmpfs -o defaults tmpfs "$T/run"
mkdir -p "$T/sys"; mount -t sysfs -o defaults sys "$T/sys"

# --- unpackfs ---------------------------------------------------------------------------
step "unpackfs: rsync of live/live.squashfs to /"
mkdir -p "$L/tmp/bko-squashfs"; mount --bind "$SQ" "$L/tmp/bko-squashfs"
t0=$(date +%s)
set +e
live rsync -aHAXSr '--filter=-x trusted.overlay.*' --exclude /proc/ --exclude /sys/ --exclude /dev/ --exclude /run/ \
    /tmp/bko-squashfs/ "$TL/"
rc=$?
set -e
# 23: xattrs the ESP's FAT can't hold, which the installer lets pass.
[[ $rc -eq 0 || $rc -eq 23 ]] || die "rsync failed with $rc"
umount "$L/tmp/bko-squashfs"; rmdir "$L/tmp/bko-squashfs"
[[ $(stat -c %a "$T") != 777 ]] || chmod 755 "$T"
echo "copy took $(( $(date +%s) - t0 )) s (rsync $rc), $(du -sh -x "$T" | cut -f1) in /"
# Paths written below from outside the target (by this shell, or by the live
# root's tools, whose / isn't the target's) must land inside the target as
# this shell follows their links, so that no link (absolute, a relative one
# climbing out, or a linked parent directory) lands a write on the stick's
# or the live root's own files.  WRITE_FILES are written through (their own
# link followed): each must resolve inside the target.  WRITE_DIRS are the
# directories files are made, replaced or removed in: each must resolve
# inside the target.  A file this shell removes before it writes one anew
# (rm -f takes a link, not what it points at: /etc/resolv.conf, the random
# seeds, the D-Bus ID, the host keys, /tmp/$CI_DEB, the live session's files)
# counts by its directory only.  What only the target's own tools write
# (in_root, chroot: /etc/localtime, the image's absolute link to its
# zoneinfo; /crypto_keyfile.bin; GRUB's files) follows the target's links
# inside the target, and isn't listed.
# Checked here and again after the image's own packages have run.
TR=$(realpath "$T")
WRITE_FILES="etc/fstab etc/crypttab etc/locale.gen etc/locale.conf etc/default/locale etc/timezone
    etc/hostname etc/hosts etc/vconsole.conf etc/X11/xorg.conf.d/00-keyboard.conf etc/default/keyboard
    etc/default/grub etc/sudoers.d/10-installer etc/lightdm/lightdm.conf root/tester-password usr/sbin/policy-rc.d
    etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf usr/share/initramfs-tools/hooks/encrypt_hook
    root/.ssh/authorized_keys etc/ssh/sshd_config.d/10-backshot1.conf"
WRITE_DIRS="etc etc/default etc/lightdm etc/ssh etc/ssh/sshd_config.d root root/.ssh etc/NetworkManager/system-connections
    var/lib/urandom var/lib/systemd var/lib/dbus var/lib/apt var/lib/apt/lists var/cache/apt/archives tmp usr/sbin
    etc/X11/xorg.conf.d etc/initramfs-tools/conf.d usr/share/initramfs-tools/hooks etc/sudoers.d
    etc/polkit-1/rules.d usr/share/applications"
check_writes() {
    local f r
    for f in $WRITE_FILES $WRITE_DIRS; do
        r=$(realpath -m -- "$T/$f") || die "the image's /$f doesn't resolve (a link loop?)"
        [[ $r == "$TR"/* ]] || die "the image's /$f resolves to $r, outside the target"
    done
}
check_writes
# in_root CMD...: in the target, as the installer's target_env_call runs it;
# stdin from nowhere (no terminal).
in_root() { chroot "$T" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root LANG=C.UTF-8 DEBIAN_FRONTEND=noninteractive "$@" </dev/null; }
for t in dpkg dpkg-query apt-get update-initramfs lsinitramfs grub-install grub-mkdevicemap update-grub \
    locale-gen useradd usermod userdel chpasswd chown dbus-uuidgen ssh-keygen curl which; do
    in_root sh -c "command -v $t" >/dev/null || die "the image has no $t"
done
[[ -f $T/boot/vmlinuz-$KVER && -d $T/usr/lib/modules/$KVER ]] || die "the image has no /boot/vmlinuz-$KVER and its modules"
GRUB_DEFAULTS=$T/etc/default/grub
[[ -f $GRUB_DEFAULTS ]] || die "the image has no /etc/default/grub"
[[ -f $T/etc/lightdm/lightdm.conf ]] || die "the image has no /etc/lightdm/lightdm.conf"
in_root getent passwd "$LIVE_USER" >/dev/null || die "the image has no $LIVE_USER (pep-cleanup-tool's userdel)"
dpkg_state() { in_root dpkg-query -W -f '${db:Status-Status} ${Package}\n' 2>/dev/null | awk '$1 == "installed" { print $2 }' | LC_ALL=C sort; }
# The image's own .debs in /var/cache/apt/archives, which stay.
image_debs=$(find "$T/var/cache/apt/archives" -maxdepth 1 -name '*.deb' -printf '%f\n' | LC_ALL=C sort)
# no_daemons, daemons_back: a policy-rc.d while the image's package scripts
# run (nothing started in the chroot).
no_daemons() { printf '#!/bin/sh\nexit 101\n' >"$T/usr/sbin/policy-rc.d"; chmod 755 "$T/usr/sbin/policy-rc.d"; }
daemons_back() { rm -f "$T/usr/sbin/policy-rc.d"; }
# runit_enable PKG...: each runit-helper postinst call in the new packages'
# postinsts (NAME='..' ENABLE='..' ONUPGRADE='..' runit-helper postinst
# "$@"), run again in the target as dpkg's configure of a fresh install ran
# it, now that no policy-rc.d denies the start: under the policy-rc.d it
# returned before cpsv's supervise and log links and, for ENABLE=yes, the
# service's link in /etc/runit/runsvdir/default (without which runit starts
# no sshd: the third rehearsal).  It starts nothing, as the target's /run
# (a tmpfs of this script's) has no runit.stopit.  Each ENABLE=yes service
# must be linked after.
q="'"
RUNIT_HELPER_RE="^[[:space:]]*NAME=${q}([A-Za-z0-9._@-]+)${q} ENABLE=${q}(yes|no)${q} ONUPGRADE=${q}([a-z]*)${q} /usr/lib/runit-helper/runit-helper postinst \"[\$]@\"[[:space:]]*\$"
unset q
runit_enable() {
    local p f line name enable onupgrade calls linked=()
    [[ ! -e $T/usr/sbin/policy-rc.d ]] || die "runit_enable: the policy-rc.d is still there"
    [[ ! -e $T/run/runit.stopit ]] || die "the target's /run has runit.stopit: runit-helper would start services"
    for p in "$@"; do
        f=$T/var/lib/dpkg/info/$p.postinst
        [[ -f $f ]] || continue
        calls=$(grep -c 'runit-helper/runit-helper postinst' "$f") || true
        while IFS= read -r line; do
            [[ $line =~ $RUNIT_HELPER_RE ]] || continue
            name=${BASH_REMATCH[1]} enable=${BASH_REMATCH[2]} onupgrade=${BASH_REMATCH[3]}
            calls=$((calls - 1))
            in_root NAME="$name" ENABLE="$enable" ONUPGRADE="$onupgrade" /usr/lib/runit-helper/runit-helper postinst configure \
                >>"$W/runit-helper.log" 2>&1 || { tail -n 5 "$W/runit-helper.log"; die "runit-helper postinst $name ($p) failed"; }
            [[ $enable == yes ]] || continue
            [[ -L $T/etc/runit/runsvdir/default/$name ]] || die "runit-helper didn't link $name ($p) into /etc/runit/runsvdir/default"
            linked+=("$name")
        done <"$f"
        ((calls == 0)) || die "$p's postinst calls runit-helper postinst in a way this script doesn't know"
    done
    echo "    runit-helper again, no policy-rc.d: ${linked[*]:-nothing} in /etc/runit/runsvdir/default"
    # runit's postinst (configure, and triggered by a package's files in
    # /usr/sbin, /etc/init.d and the like) and runit-services' configure run
    # trigger_sv setup, which links runit-services' run scripts for what is
    # installed: denied by the policy-rc.d too (runit's stage 2 runs it again
    # at every boot).  Its upgrade does nothing where runit isn't running.
    if [[ -x $T/lib/runit/trigger_sv ]]; then
        in_root /lib/runit/trigger_sv setup >>"$W/runit-helper.log" 2>&1 || { tail -n 5 "$W/runit-helper.log"; die "trigger_sv setup failed"; }
        in_root /lib/runit/trigger_sv upgrade >>"$W/runit-helper.log" 2>&1 || { tail -n 5 "$W/runit-helper.log"; die "trigger_sv upgrade failed"; }
    fi
}
# apt_net PKG...: apt-get install PKG... from the image's own lists (as the
# installer would); if that fails, apt-get update and once more, the image's
# lists put back after.  The log in $W/apt.log.
apt_net() {
    local rc=0
    in_root apt-get -q -y install "$@" >>"$W/apt.log" 2>&1 && return 0
    echo "    apt-get install $* failed from the image's apt lists; again after apt-get update"
    tail -n 3 "$W/apt.log" | sed 's/^/      /'
    rm -rf "$W/apt-lists"
    cp -a "$T/var/lib/apt/lists" "$W/apt-lists"
    in_root apt-get -q update >>"$W/apt.log" 2>&1 || echo "    (apt-get update reported errors: $(tail -n 1 "$W/apt.log"))"
    in_root apt-get -q -y install "$@" >>"$W/apt.log" 2>&1 || rc=$?
    rm -rf "$T/var/lib/apt/lists"
    cp -a "$W/apt-lists" "$T/var/lib/apt/lists"
    rm -rf "$W/apt-lists"
    return $rc
}

# --- machineid --------------------------------------------------------------------------
step "machineid (D-Bus only), luksbootkeyfile, fstab, crypttab"
# machineid.conf: systemd false, dbus true, symlink true, entropy-copy true.
# MachineIdJob: the entropy files and the D-Bus ID removed, the seeds
# written (their directories made), then, there being no /etc/machine-id to
# link to, dbus-uuidgen --ensure in the target.
ENTROPY_FILES="var/lib/urandom/random-seed var/lib/systemd/random-seed"
[[ ! -e $T/etc/machine-id ]] || die "the image has an /etc/machine-id: the D-Bus ID would be linked to it"
for e in $ENTROPY_FILES var/lib/dbus/machine-id; do rm -f "$T/$e"; done
for e in $ENTROPY_FILES; do
    mkdir -p "$T/${e%/*}" || die "can't make /${e%/*} for the random seed"
    (umask 077; head -c 512 /dev/urandom >"$T/$e")
done
in_root dbus-uuidgen --ensure=/var/lib/dbus/machine-id
[[ -s $T/var/lib/dbus/machine-id ]] || die "dbus-uuidgen made no /var/lib/dbus/machine-id"
[[ $(<"$T/var/lib/dbus/machine-id") != "$IMAGE_MACHINE_ID" ]] || die "the new D-Bus machine ID is the image's ($IMAGE_MACHINE_ID)"

# --- luksbootkeyfile (moved: change 3) ----------------------------------------------------
# The module's commands, in the target: the key file, its mode, a second key
# slot (the passphrase on cryptsetup's stdin).
dump=$(in_root cryptsetup luksDump "$ROOTP")
[[ $(sed -n 's/^Version:[[:space:]]*//p' <<<"$dump") == 1 ]] || die "$ROOTP isn't LUKS1"
in_root dd if=/dev/urandom of=/crypto_keyfile.bin bs=512 count=4 status=none
in_root chmod g-rwx,o-rwx /crypto_keyfile.bin
[[ $(stat -c %s.%a "$T/crypto_keyfile.bin") == "$KEYFILE_BYTES.600" ]] || die "/crypto_keyfile.bin isn't $KEYFILE_BYTES bytes, mode 600"
chroot "$T" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin cryptsetup luksAddKey --key-file=- "$ROOTP" /crypto_keyfile.bin <"$KEY"
in_root cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin "$ROOTP" || die "/crypto_keyfile.bin doesn't open $ROOTP"
[[ $(in_root cryptsetup luksDump "$ROOTP" | grep -c '^Key Slot [0-7]: ENABLED') == 2 ]] || die "$ROOTP hasn't two key slots"

# --- fstab ------------------------------------------------------------------------------
fstab_ssd=$(disk_ssd /sys/block "$(fstab_module_disk "$ROOTP")")
echo "fstab module: $(fstab_module_disk "$ROOTP") ssd=$fstab_ssd"
fstab_text "$ESP_UUID" "$MAP" "$fstab_ssd" >"$T/etc/fstab"
# The module's own test: the key file is in the target, so it is the key.
[[ -f $T/crypto_keyfile.bin ]] || die "no /crypto_keyfile.bin for the fstab module"
crypttab_text "$MAP" "$LUKS_UUID" /crypto_keyfile.bin "$CRYPTTAB_OPTIONS" >"$T/etc/crypttab"
sed 's/^/    /' "$T/etc/fstab" | grep -v '^    #'
sed 's/^/    /' "$T/etc/crypttab" | grep -v '^    #'

# --- locale (the time zone), keyboard, localecfg ------------------------------------------
step "time zone $TZONE, keyboard $KEYMAP, locale $LOCALE"
[[ -e $T/usr/share/zoneinfo/$TZONE ]] || die "the image has no zoneinfo for $TZONE"
in_root ln -s -f "/usr/share/zoneinfo/$TZONE" /etc/localtime
echo "$TZONE" >"$T/etc/timezone"
# keyboard (no keyboard.conf: the module's defaults): KEYMAP= in
# vconsole.conf, the X11 file, and /etc/default/keyboard (pc105, us: byte
# for byte the image's own).
vconsole_rewrite "$T/etc/vconsole.conf" "$KEYMAP" >"$W/vconsole.conf"
cat "$W/vconsole.conf" >"$T/etc/vconsole.conf"
mkdir -p "$T/etc/X11/xorg.conf.d"
x11_keyboard_text "$KEYMAP" "" >"$T/etc/X11/xorg.conf.d/00-keyboard.conf"
keyboard_default_text pc105 "$KEYMAP" >"$W/keyboard"
cat "$W/keyboard" >"$T/etc/default/keyboard"
# localecfg: the target's /etc/locale.gen rewritten, locale-gen; then
# locale.conf, and /etc/default/locale (the image's link to ../locale.conf:
# written through, as open() does).
locale_gen_rewrite "$T/etc/locale.gen" "$LOCALE" >"$W/locale.gen"
cat "$W/locale.gen" >"$T/etc/locale.gen"
in_root locale-gen >/dev/null
locale_conf_text "$LOCALE" >"$T/etc/locale.conf"
locale_conf_text "$LOCALE" >"$T/etc/default/locale"

# --- users ------------------------------------------------------------------------------
step "users: $USERNAME (no autologin), host name $HOST"
# SetupGroupsJob: each of defaultGroups made if missing (the image has them
# all), then CreateUserJob and the groups.
made=()
for g in $GROUPS_WANTED; do
    in_root getent group "$g" >/dev/null && continue
    in_root groupadd "$g"; made+=("$g")
done
echo "groups made: ${made[*]:-none}"
in_root useradd -m -U -s /bin/bash -c "$USERNAME" "$USERNAME"
in_root usermod -aG "$(tr ' ' ',' <<<"$GROUPS_WANTED")" "$USERNAME"
in_root chown -R "$USERNAME:$USERNAME" "/home/$USERNAME"
echo "$USERNAME is UID $(in_root id -u "$USERNAME") ($LIVE_USER still holds $(in_root id -u "$LIVE_USER"))"
printf '%%%s ALL=(ALL) ALL\n' "$SUDO_GROUP" >"$T/etc/sudoers.d/10-installer"
chmod 440 "$T/etc/sudoers.d/10-installer"
# The password, hashed by libxcrypt's default method as SetPasswordJob's
# crypt_gensalt(NULL, ...) gives it (yescrypt); root's stays the image's
# locked one (setRootPassword false).
umask 077
pw=$(head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20)
printf '%s\n' "$pw" >"$T/root/tester-password"
umask 022
chmod 600 "$T/root/tester-password"
printf '%s:%s\n' "$USERNAME" "$pw" | chroot "$T" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin chpasswd -c YESCRYPT ||
    die "chpasswd -c YESCRYPT failed: the image's shadow can't make the installer's yescrypt hash"
unset pw
[[ $(in_root getent shadow "$USERNAME" | cut -d: -f2) == '$y$'* ]] || die "$USERNAME's password isn't a yescrypt hash"
echo "$HOST" >"$T/etc/hostname"
hosts_text "$HOST" >"$T/etc/hosts"

# --- displaymanager, networkcfg, hwclock ----------------------------------------------
step "displaymanager (lightdm), networkcfg, hwclock"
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
# live system), then set_autologin with autologin off.
live sed -i -e "s/^.*user-session=.*/user-session=xfce/" "$TL/etc/lightdm/lightdm.conf"
live sed -i -e "s/^.*greeter-session=.*/greeter-session=$greeter/" "$TL/etc/lightdm/lightdm.conf"
lightdm_autologin_off "$T/etc/lightdm/lightdm.conf" >"$W/lightdm.conf"
cat "$W/lightdm.conf" >"$T/etc/lightdm/lightdm.conf"
grep -E '^(\[Seat:\*\]|user-session=|greeter-session=|#?autologin-user=)' "$T/etc/lightdm/lightdm.conf" | sed 's/^/    lightdm.conf: /'
# networkcfg: the live session's NetworkManager connections (the image's
# stand in: none) and its /etc/resolv.conf: the rescue's, by its contents,
# stands in.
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

# --- cryptsetup-initramfs (change 1) ------------------------------------------------------
step "cryptsetup-initramfs $CRYPTSETUP_VERSION, the .deb that goes with the image's cryptsetup"
got=""
for u in $CI_URLS; do
    rm -f "$T/tmp/$CI_DEB"
    if in_root curl -fsSL --retry 3 --max-time 300 -o "/tmp/$CI_DEB" "$u" 2>>"$W/fetch.log" &&
        deb_ok "$T/tmp/$CI_DEB" "$CI_BYTES" "$CI_SHA256"; then
        got=$u; break
    fi
    echo "    not from $u"
done
[[ -n $got ]] || die "couldn't fetch $CI_DEB ($CI_BYTES bytes, sha256 $CI_SHA256) from any of: $(paste -sd ' ' - <<<"$CI_URLS") (no network?)"
echo "    from $got: $CI_BYTES bytes, sha256 good"
no_daemons
in_root dpkg -i "/tmp/$CI_DEB" >"$W/cryptsetup-initramfs.log" 2>&1 || { tail -n 15 "$W/cryptsetup-initramfs.log"; die "dpkg -i $CI_DEB failed"; }
daemons_back
rm -f "$T/tmp/$CI_DEB"
[[ $(in_root dpkg-query -W -f '${db:Status-Status} ${Version}' cryptsetup-initramfs) == "installed $CRYPTSETUP_VERSION" ]] ||
    die "cryptsetup-initramfs $CRYPTSETUP_VERSION isn't installed"
[[ -x $T/usr/share/initramfs-tools/hooks/cryptroot ]] || die "cryptsetup-initramfs put no cryptroot hook in"
check_writes

# --- initramfscfg, initramfs --------------------------------------------------------------
step "initramfscfg (encrypt_hook) and initramfs (update-initramfs -k all -c -t)"
cp --preserve=mode,timestamps "$MODS/initramfscfg/encrypt_hook" "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
chown 0:0 "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
chmod 755 "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
printf 'UMASK=0077\n' >"$T/etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf"
in_root update-initramfs -k all -c -t >"$W/initramfs.log" 2>&1 || { tail -n 15 "$W/initramfs.log"; die "update-initramfs failed"; }
grep -iE 'warning|error' "$W/initramfs.log" | head -n 5 | sed 's/^/    /' || true
INITRD=/boot/initrd.img-$KVER
[[ -s $T$INITRD ]] || die "no $INITRD"

# --- pep-grub-tool (change 2) -------------------------------------------------------------
step "pep-grub-tool: GRUB_ENABLE_CRYPTODISK=y, grub-install --removable, update-grub"
grub_enable_cryptodisk "$GRUB_DEFAULTS" >"$W/grub.default"
cat "$W/grub.default" >"$GRUB_DEFAULTS"
grep -E '^GRUB_(CMDLINE_LINUX_DEFAULT|DISTRIBUTOR|ENABLE_CRYPTODISK|THEME)=' "$GRUB_DEFAULTS" | sed 's/^/    /'
# The tool binds /proc, /sys, /dev and /dev/pts for itself (here they are
# already), then: grub-mkdevicemap -n (its status ignored), grub-install,
# update-grub.
in_root grub-mkdevicemap -n >/dev/null 2>&1 || true
in_root grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=$EFI_ID --recheck --removable --force \
    >"$W/grub-install.log" 2>&1 || { tail -n 15 "$W/grub-install.log"; die "grub-install failed"; }
grep -iE 'warning|error|secure boot|shim' "$W/grub-install.log" | head -n 5 | sed 's/^/    /' || true
in_root update-grub >"$W/update-grub.log" 2>&1 || { tail -n 15 "$W/update-grub.log"; die "update-grub failed"; }
cfg=$T/boot/grub/grub.cfg
nodash=${LUKS_UUID//-/}
# KVER's "." and "+" taken as themselves in the patterns.
kre=$(sed 's/[.+]/\\&/g' <<<"$KVER")
grep -qE "^[[:space:]]*linux[[:space:]]+/boot/vmlinuz-${kre}[[:space:]]" "$cfg" || die "/boot/grub/grub.cfg doesn't boot /boot/vmlinuz-$KVER"
grep -qE "^[[:space:]]*initrd[[:space:]](.*[[:space:]])?/boot/initrd\.img-${kre}\$" "$cfg" || die "/boot/grub/grub.cfg doesn't load $INITRD"
grep -qE "^[[:space:]]*cryptomount -u ($nodash|$LUKS_UUID)" "$cfg" || die "/boot/grub/grub.cfg has no cryptomount for the root's volume"
! grep -q '^[[:space:]]*menuentry .*(on /dev/' "$cfg" || die "/boot/grub/grub.cfg lists another disk's system (os-prober ran)"
# The removable path, in whatever case FAT gave it; what opens the volume
# before grub.cfg: the signed GRUB behind shim reads grub-install's early
# grub.cfg, an unsigned one has it built in.
efi=$T/boot/efi
cased() {
    local c
    for c in "$1"/*; do
        [[ -e $c && $(printf '%s' "${c##*/}" | tr 'A-Z' 'a-z') == "$2" ]] && { echo "$c"; return; }
    done
    echo "$1/$2"
}
efi_dir=$(cased "$efi" efi)
boot_dir=$(cased "$efi_dir" boot)
bootx64=$(cased "$boot_dir" bootx64.efi)
[[ -s $bootx64 ]] || die "grub-install put no EFI/BOOT/BOOTX64.EFI on the ESP"
signed=no; cmp -s "$bootx64" "$T/usr/lib/shim/shimx64.efi.signed" && signed=yes
early=$(grep -rlaE "cryptomount -u ($nodash|$LUKS_UUID)" "$efi_dir" 2>/dev/null | sed "s|^$efi/||" | paste -sd ' ' -) || true
[[ -n $early ]] || die "nothing on the ESP runs cryptomount for the root's volume: GRUB couldn't read /boot"
echo "GRUB: BOOTX64.EFI is shim: $signed; cryptomount -u for the root's volume in: $early"

# --- pep-cleanup-tool (and change 4) ------------------------------------------------------
step "pep-cleanup-tool: userdel -r $LIVE_USER, its files"
in_root userdel -r "$LIVE_USER" >"$W/cleanup.log" 2>&1 || true
for f in etc/sudoers.d/pep-live etc/polkit-1/rules.d/10-calamares.rules usr/share/applications/install-peppermint.desktop; do
    [[ ! -e $T/$f ]] || rm -f "$T/$f"
done
# Change 4: the sudoers file the tool means.
[[ -f $T/etc/sudoers.d/99-pep-live ]] || die "the image has no /etc/sudoers.d/99-pep-live"
rm -f "$T/etc/sudoers.d/99-pep-live"
! in_root getent passwd "$LIVE_USER" >/dev/null || die "$LIVE_USER is still a user"
[[ ! -e $T/home/$LIVE_USER ]] || die "/home/$LIVE_USER is still there"

# --- packages -----------------------------------------------------------------------------
step "packages: apt-get --purge remove the live system and calamares, autoremove; try_install $INIT_PKG"
# PMApt.remove: apt-get --purge -q -y remove LIST (the whole list, as the
# module passes it), then apt-get --purge -q -y autoremove; either failing
# stops the installer.  What the remove purges is checked both ways.
before=$(dpkg_state)
present=$(grep -xF -f <(tr ' ' '\n' <<<"$PKG_REMOVE") <<<"$before" | paste -sd ' ' -) || true
[[ $present == "$PKG_INSTALLED" ]] || die "of packages.conf's remove list, the image has \"$present\" installed (this script expects \"$PKG_INSTALLED\")"
no_daemons
# shellcheck disable=SC2086  # the list's words
in_root apt-get --purge -q -y remove $PKG_REMOVE >"$W/packages.log" 2>&1 ||
    { tail -n 15 "$W/packages.log"; die "the packages module's remove failed"; }
grep -E "^Package '.*' is not installed, so not removed" "$W/packages.log" | sed 's/^/    /' || true
mid=$(dpkg_state)
purged=$(LC_ALL=C comm -23 <(echo "$before") <(echo "$mid") | paste -sd ' ' -)
[[ $purged == "$PKG_INSTALLED" ]] || die "the packages module's remove took \"$purged\" (this script expects \"$PKG_INSTALLED\")"
in_root apt-get --purge -q -y autoremove >>"$W/packages.log" 2>&1 ||
    { tail -n 15 "$W/packages.log"; die "the packages module's autoremove failed"; }
after=$(dpkg_state)
echo "    packages out: $(comm -23 <(echo "$before") <(echo "$after") | paste -sd ' ' -)"
# netinstall's runit (non-critical: try_install, one package at a time;
# apt-get -q -y install).  The user chose runit: it must go in.
before=$after
apt_net "$INIT_PKG" || { tail -n 15 "$W/apt.log"; die "apt-get install $INIT_PKG failed, from the image's lists and after apt-get update"; }
daemons_back
after=$(dpkg_state)
pkgs_in=$(comm -13 <(echo "$before") <(echo "$after") | paste -sd ' ' -)
echo "    packages in: $pkgs_in"
echo "    packages out: $(comm -23 <(echo "$before") <(echo "$after") | paste -sd ' ' -)"
grep -qx "$INIT_PKG" <<<"$after" || die "$INIT_PKG isn't installed"
! grep -qx sysvinit-core <<<"$after" || die "sysvinit-core is still installed"
# shellcheck disable=SC2086  # the list's words
runit_enable $pkgs_in
check_writes
# luksbootkeyfile ran before fstab (change 3).  luksopenswaphookcfg: no
# swap; plymouthcfg: no plymouth_theme; shellprocess: no configuration;
# umount: the teardown.  None writes anything.

# --- update-initramfs -u -k all (change 3) ------------------------------------------------
step "update-initramfs -u -k all, now that the packages have changed"
in_root update-initramfs -u -k all >"$W/initramfs-2.log" 2>&1 || { tail -n 15 "$W/initramfs-2.log"; die "update-initramfs -u -k all failed"; }
grep -iE 'warning|error' "$W/initramfs-2.log" | head -n 5 | sed 's/^/    /' || true
initrd_list=$(in_root lsinitramfs "$INITRD")
grep -qE '^(\./)?cryptroot/crypttab$' <<<"$initrd_list" || die "the initramfs has no cryptroot/crypttab: it couldn't unlock the root"
grep -qE '^(\./)?etc/crypttab$' <<<"$initrd_list" || die "the initramfs has no etc/crypttab (encrypt_hook)"
grep -qE '^(\./)?crypto_keyfile\.bin$' <<<"$initrd_list" || die "the initramfs has no crypto_keyfile.bin (encrypt_hook): the root's would be a second prompt"
grep -qE '^(\./)?(usr/)?sbin/cryptsetup$' <<<"$initrd_list" || die "the initramfs has no cryptsetup"
! grep -qE '^(\./)?(lib/live/|scripts/live$)' <<<"$initrd_list" || echo "    (the initramfs still has live-boot's scripts)"
[[ $(stat -c %a "$T$INITRD") == 600 ]] || die "$INITRD isn't mode 600 (calamares-safe-initramfs.conf's UMASK)"
echo "    $INITRD: cryptroot/crypttab, etc/crypttab, crypto_keyfile.bin, cryptsetup"

# --- BackShot1's SSH ---------------------------------------------------------------------
step "SSH for BackShot1: openssh-server, root by key only, the fixed host key"
no_daemons
extra=()
for p in openssh-server avahi-daemon; do
    [[ $(in_root dpkg-query -W -f '${db:Status-Status}' "$p" 2>/dev/null) == installed ]] || extra+=("$p")
done
before=$(dpkg_state)
if [[ ${#extra[@]} -gt 0 ]]; then
    echo "installing ${extra[*]}"
    apt_net "${extra[@]}" || { tail -n 10 "$W/apt.log"; die "apt-get install ${extra[*]} failed (no network?)"; }
fi
daemons_back
pkgs_in=$(comm -13 <(echo "$before") <(dpkg_state) | paste -sd ' ' -)
echo "    packages in: ${pkgs_in:-none}"
# shellcheck disable=SC2086  # the list's words
runit_enable $pkgs_in
# The .debs this run downloaded (the image's own stay).
while read -r d; do
    [[ -n $d ]] || continue
    grep -qxF "$d" <<<"$image_debs" || rm -f "$T/var/cache/apt/archives/$d"
done < <(find "$T/var/cache/apt/archives" -maxdepth 1 -name '*.deb' -printf '%f\n')
check_writes
grep -qE '^[[:space:]]*Include[[:space:]]+/etc/ssh/sshd_config\.d/\*\.conf' "$T/etc/ssh/sshd_config" ||
    die "the image's /etc/ssh/sshd_config doesn't include sshd_config.d/*.conf"
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -d -m 755 "$T/etc/ssh/sshd_config.d"
printf '# BackShot1: root by key only (peppermint-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
    >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_root ssh-keygen -A >/dev/null
# Started at boot by runit: ssh by its link to openssh-server's /etc/sv/ssh
# in /etc/runit/runsvdir/default (runit_enable).  runit's sysv emulation
# skips /etc/rc2.d's S..ssh: runit-default calls a service with an /etc/sv
# directory and no /etc/service link disabled.  avahi-daemon by
# runit-services' run script, which trigger_sv links in at boot (or a link
# in default already).
[[ -e $T/etc/sv/ssh/run && $(readlink "$T/etc/runit/runsvdir/default/ssh") == /etc/sv/ssh ]] ||
    die "nothing starts ssh at boot: no /etc/runit/runsvdir/default/ssh -> /etc/sv/ssh"
[[ -L $T/etc/runit/runsvdir/default/avahi-daemon || -e $T/usr/share/runit/sv/avahi-daemon/run ]] ||
    die "nothing starts avahi-daemon at boot: no runit service for it (runit-services' or a link in /etc/runit/runsvdir/default)"

step "tidying and checking"
cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" &&
    cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
[[ $(stat -c %a "$T/crypto_keyfile.bin") == 600 ]] || die "/crypto_keyfile.bin isn't mode 600"
[[ ! -e $T/usr/sbin/policy-rc.d ]] || die "the build's policy-rc.d is still there"
grep -qx GRUB_ENABLE_CRYPTODISK=y "$GRUB_DEFAULTS" || die "/etc/default/grub lost GRUB_ENABLE_CRYPTODISK=y"
# The passphrase in no file of the new system's /etc, /root or /boot (read
# by grep from the key file: never a command line).
leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" 2>/dev/null || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"
gone=$(in_root dpkg-query -W -f '${db:Status-Status} ${Package}\n' calamares live-boot live-config live-tools 2>/dev/null | awk '$1 == "installed"' || true)
[[ -z $gone ]] || die "the packages module's packages are still installed: $gone"

step "facts"
lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE "$DISK"
live cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID|Cipher name|Cipher mode|Hash spec|MK bits):|^Key Slot [0-9]: ENABLED' || true
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS -R "$T" | grep -vE " (proc|sysfs|tmpfs|efivarfs|devtmpfs|devpts) " | sed "s|^$T|/|; s|^//|/|"
grep -v '^#' "$T/etc/crypttab"
grep -E '^GRUB_(DISTRIBUTOR|CMDLINE_LINUX_DEFAULT|CMDLINE_LINUX|ENABLE_CRYPTODISK)=' "$GRUB_DEFAULTS"
grep -m 3 -E '^\s*(cryptomount|linux|initrd)\s' "$cfg"
find "$T/boot/efi" -type f | sed "s|^$T||" | sort
in_root dpkg-query -W -f '${db:Status-Status} ${Package} ${Version}\n' runit-init runit sysvinit-core cryptsetup cryptsetup-initramfs \
    grub-efi-amd64 grub-efi-amd64-signed shim-signed openssh-server avahi-daemon 2>/dev/null || true
in_root id "$USERNAME"
ls -l "$T/crypto_keyfile.bin" "$T/etc/crypttab" "$T/root/tester-password" "$T$INITRD"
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
echo BKO-PEPPERMINT-INSTALL-OK
