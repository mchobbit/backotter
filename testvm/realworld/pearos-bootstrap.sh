#!/bin/bash
# Install pearOS NiceC0re 2026.11 (pearOS-NiceC0re-2026.11-x86_64.iso) on a
# real machine from another running Linux (the BackOtter rescue stick), the
# way pearOS's own installer, Calamares 3.4.2 with kpmcore 26.08.3, does
# "Erase disk" with "Encrypt system", for BackShot1 (docs/design/pearos.md).
# The installer's exec sequence (the ISO's /etc/calamares/settings.conf) is
# replayed step by step from its settings, its module code and pearOS's own
# scripts, and the tools it runs on the live system (sfdisk, mkfs,
# cryptsetup, rsync, arch-chroot) are the live system's own: the ISO's
# arch/x86_64/airootfs.sfs under a tmpfs overlay, chrooted into, as the live
# session is.  As root, on the rescue:
#
#   pearos-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       pearOS-NiceC0re-2026.11-x86_64.iso; its sha256 is checked here
#             (the project's download page, https://pearos.xyz/nicecore/,
#             signs its links; there is no GPG signature)
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the volume's passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at the
#             installer's "Encrypt system", and at GRUB's prompt at each boot)
#
# The disk, as Calamares 3.4.2 and kpmcore 26.08.3 make it (UEFI, GPT; the
# partition module's doAutopartition, pearOS's partition.conf: efi label
# "EFI", 300 MiB, no partitionLayout, no luksGeneration, initialSwapChoice
# none, ext4, no LVM):
#   p1  at 2 MiB, 300 MiB, GPT name EFI (efi.label), FAT32 (mkfs.fat -F32
#       -I), no file system label, /boot/efi
#   p2  the rest, to the last 4 KiB-aligned sector before the backup GPT's
#       67 (alignEndSectorTo4K), GPT name root (applyDefaultLabel): LUKS1
#       (kpmcore's luksFormat: -s 512 --type luks1, cryptsetup's other
#       defaults; partition.conf: "The default is luks1"), opened as
#       luks-<LUKS UUID>, holding ext4 (mkfs.ext4 -qF), no label, at /.
#       /boot is in it: GRUB opens it (cryptodisk).
# No swap.  The steps, in settings.conf's order:
#   partition  the table, LUKS1, the file systems (kpmcore's commands)
#   mount      / (defaults), /boot/efi (mount.conf's efi: defaults,umask=0077),
#              then mount.conf's extraMounts, all sorted by mount point
#   unpackfs   rsync -aHAXSr of airootfs.sfs to /, then the live kernel
#              (launch.sh points the second entry at /usr/lib/modules/
#              $(uname -r)/vmlinuz) to /boot/vmlinuz-linux-cachyos-lts
#   machineid  the entropy files (512 random bytes each), a new
#              /etc/machine-id (systemd-machine-id-setup --root), D-Bus's
#              machine-id a link to it
#   fstab      UUID=<ESP> /boot/efi vfat defaults,umask=0077 0 2,
#              /dev/mapper/luks-<UUID> / ext4 defaults 0 1, and /tmp a tmpfs
#              (defaults,noatime,mode=1777) when the root's disk is an SSD
#              (fstab.conf's tmpOptions; the A100's NVMe is one); crypttab:
#              luks-<UUID> UUID=<UUID> none luks (no key file yet)
#   locale     /etc/localtime a link to the zone, /etc/timezone
#   keyboard   /etc/vconsole.conf KEYMAP=us, the X11 00-keyboard.conf, and
#              /etc/default/keyboard (writeEtcDefaultKeyboard's default)
#   localecfg  locale.gen (en_US.UTF-8 is already on), locale-gen,
#              /etc/locale.conf and /etc/default/locale
#   luksbootkeyfile  /crypto_keyfile.bin (2048 random bytes, mode 600) in a
#              second key slot (cryptsetup luksAddKey, the passphrase on its
#              stdin)
#   luksopenswaphookcfg  nothing: no swap
#   shellprocess@algmkinitcpio  pearOS's alg-preset (the live presets and
#              kernels' leftovers go; GRUB's rootflags only on btrfs) and
#              alg-remove-nvidia (the NVIDIA stack goes when lspci shows no
#              NVIDIA card), in the target
#   initcpiocfg  /etc/mkinitcpio.conf from the LIVE one, HOOKS=(base udev
#              autodetect microcode kms modconf block keyboard keymap
#              consolefont plymouth encrypt filesystems fsck), MODULES=(),
#              FILES=(/crypto_keyfile.bin), BINARIES=()
#   initcpio   mkinitcpio -p linux-cachyos-lts
#   removeuser userdel -f -r liveuser
#   shellprocess@pear-autouser  pearOS's commands, on the live system: its
#              installer files and first-login autostart, the user "default"
#              (password "pearos", wheel and autologin), %wheel's sudoers
#              line, "default ALL=(ALL) NOPASSWD:ALL" appended to /etc/sudoers
#   displaymanager  plasmalogin's and SDDM's [Autologin]: no User, Session=plasma
#   networkcfg the live system's NetworkManager connections and resolv.conf
#   hwclock    hwclock --systohc --utc
#   services-systemd  nothing (units: [])
#   packages   pacman -Rs of calamares, hwinfo, squashfs-tools, linux-atm,
#              mkinitcpio-archiso, arch-install-scripts, ckbcomp and
#              pearos-livecd-desktop, one by one, failures only warned
#   shellprocess@chwd  chwd-install in the target (arch-chroot): the kernel's
#              headers and dkms from the archive, chwd -a -f, mkinitcpio -P;
#              every failure tolerated (it needs the network)
#   grubcfg    GRUB_CMDLINE_LINUX_DEFAULT 'quiet cryptdevice=UUID=<UUID>:
#              luks-<UUID> root=/dev/mapper/luks-<UUID> splash loglevel=3' (no
#              dracut, no systemd hook: the cryptdevice= form),
#              GRUB_DISTRIBUTOR 'pearOS NiceC0re', GRUB_ENABLE_CRYPTODISK=y
#   shellprocess@remove-livecd  pearOS's alg-finalisation, in the target: the
#              live session's sudoers, autologin and polkit files go, a fresh
#              pacman keyring, GRUB_DISTRIBUTOR="pearOS NiceC0re", /etc/sddm.conf
#              autologin for "default", pacman -R of what isn't installed
#              (fails), the yay build (fails: no git)
#   bootloader grub-install --target=x86_64-efi --efi-directory=/boot/efi
#              --bootloader-id=pearOS_NiceC0re --force, the fallback copy of
#              EFI/pearOS_NiceC0re/grubx64.efi to EFI/boot/bootx64.efi,
#              grub-mkconfig -o /boot/grub/grub.cfg
#   umount     no log copied
#
# A stock installer-made system: GRUB asks for the passphrase before Linux
# (LUKS1, cryptodisk), and the initramfs's encrypt hook opens the volume
# with /crypto_keyfile.bin, which FILES put in it; no BackShot1 hook
# (BackShot1 can't make this one hands-free: docs/design/pearos.md).  It
# boots into Plasma as "default" (SDDM's autologin) and starts pearOS's
# first-login setup (bin_post), which makes the real user and removes
# "default"; that setup is a person's, at the desktop, and isn't run here.
# Stock, written down and left alone: root's password is empty (the image's
# /etc/shadow); "default"'s password is "pearos", with sudo and no password
# (NOPASSWD), sshd (enabled in the image) takes passwords, and tty1 logs
# root in with no password (archiso's getty@tty1 autologin.conf drop-in,
# which nothing in the install removes).  The locale
# en_US.UTF-8, the time zone Europe/Paris, the US keyboard.  The passphrase
# is read only by cryptsetup, from KEYS_DIR on its stdin: never printed,
# logged, copied or put on a command line, and checked to be in no file of
# the new system.  Prints BKO-PEAROS-INSTALL-OK.
#
# Where this is not the installer:
# - BackShot1's own, last: /etc/hostname is HOSTNAME (a stock install keeps
#   the image's "pearOS-Live-System": no users module; the first-login setup
#   would write the person's), root's authorized_keys, the fixed host key
#   (and ssh-keygen -A for the others, which sshdgenkeys would make at the
#   first boot), avahi-daemon enabled (HOSTNAME.local; installed, not
#   enabled in the image).  No sshd drop-in: the image's sshd_config has no
#   Include and already says PermitRootLogin prohibit-password.
# - The live session's /etc/resolv.conf (NetworkManager's, from its DHCP
#   answer) is stood in for by the stick's own, copied into the live
#   overlay: networkcfg copies it to the target and arch-chroot binds it for
#   chwd-install, as the live session's would be.
# - rsync's --progress, which only feeds Calamares's progress bar, is left
#   out; the squashfs is bind-mounted where unpackfs would loop-mount it.
# - Processes left in the chroots (gpg-agent, from alg-finalisation's
#   pacman-key) get TERM before the unmount, as they would at the live
#   session's shutdown.
# - The machine's network decides what chwd-install gets (the image's sync
#   databases are of 2026-11-11), as it does for the installer.
# What only the ISO can tell is checked here and stops the run when it
# differs: every installer file this replays, by sha256.

set -euo pipefail
USAGE="usage: pearos-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_SHA256=9f3cab6015c99cf013d4a0d62a04312809c6a2d21999a00463ebbb6ea125452c
ISO_NAME=pearOS-NiceC0re-2026.11-x86_64.iso
# The installer's layout (partition.conf's efi size and label, Calamares's
# 2 MiB gap before the ESP on UEFI, the 67 sectors it leaves for the backup
# GPT).
ESP_START_MIB=2
ESP_MIB=300
GPT_OVERHEAD=67
ESP_NAME=EFI
ROOT_NAME=root
GUID_ESP=C12A7328-F81F-11D2-BA4B-00A0C93EC93B
GUID_LINUX=0FC63DAF-8483-4772-8E79-3D69D8477DE4
KEYFILE_BYTES=2048
# machineid's new entropy: max(/proc/sys/kernel/random/poolsize, 512) bytes.
ENTROPY_MIN=512
ENTROPY_FILES="var/lib/urandom/random-seed var/lib/systemd/random-seed"
# The branding's bootloaderEntryName, and the bootloader module's EFI
# directory made of it (" /()" become "_-__").
DISTRIBUTOR="pearOS NiceC0re"
EFI_ID=pearOS_NiceC0re
# initcpio.conf's kernel; the one kernel in the image.
KERNEL_PKG=linux-cachyos-lts
KVER=6.18.60-2-cachyos-lts
LIVE_USER=liveuser
# settings.conf's exec sequence, which this script replays.
EXEC_SEQUENCE="partition mount unpackfs machineid fstab locale keyboard localecfg luksbootkeyfile luksopenswaphookcfg shellprocess@algmkinitcpio initcpiocfg initcpio removeuser shellprocess@pear-autouser displaymanager networkcfg hwclock services-systemd packages shellprocess@chwd grubcfg shellprocess@remove-livecd bootloader umount"
# packages.conf's try_remove, in its order.
PKG_REMOVE="calamares hwinfo squashfs-tools linux-atm mkinitcpio-archiso arch-install-scripts ckbcomp pearos-livecd-desktop"
# displaymanager.conf's list, in its order, by executable (gdm's names too).
DM_LIST="slim plasmalogin sddm lightdm gdm gdm3 mdm lxdm greetd"
# What a person picks in the installer's pages.
TZONE=Europe/Paris
LOCALE=en_US.UTF-8
KEYMAP=us
W=/run/bko-pearos
umask 022    # the installer's: the files written below get its modes

# Every installer file this script replays, as the ISO has it (sha256, path
# in the live root).  The ISO's own sha256 pins them already; these say
# which files the replay was written from, and stop it if one differs.
PINS="05061c097cdc1483eb7760a12c3e848adef0d054487272c9d902325182c6f691 etc/calamares/settings.conf
e33ff3c908d0f67406d29533870f6315b603005cb3dbd316c411089d0c85f574 etc/calamares/launch.sh
740a91d4d78e9640bedc34b2871d618a26866dca13ec92e67251f318b031df54 etc/calamares/branding/pearOS/branding.desc
514cca8d62a03939f946d5a4083ad7750e082a8a294ba39bd15c9c56771cb8e4 etc/calamares/modules/fstab.conf
b8dd0e60207efe7ed7dd4a96a66c07972fae410ec44c7d6665718ba2147b9af5 etc/calamares/modules/initcpio.conf
2d4fc21ff9d1d5881897ff1d9e2664300c8f181f081c28c23fb09d280f306a52 etc/calamares/modules/mount.conf
b397453b922bb4e62a4d03963c18ccda520de1b5b882dc1b5b04b8ac0784b0dd etc/calamares/modules/packages.conf
4df6422f89ecd301ccaeb2ceda2968ef389200f9a1e8561b8b547d3fc08247ce etc/calamares/modules/partition.conf
b4aa201cc3993c43b8411f83544805cc2da56c0dfa6811e2be179a2b55490329 etc/calamares/modules/removeuser.conf
b23c8b684e5571995d9e8e5c0cfd95db9042917e51f4b31d3da0a8ad66e7fffd etc/calamares/modules/shellprocess-alg-mkinitcpio.conf
152f7fb282ec6643cad549673bda45dfb987db42a68bfb3297f37002b19f6d27 etc/calamares/modules/shellprocess-chwd.conf
f4c9f1f4352af128096ee01ce4bfdc3a137bbdd5a29d0aa89a36e34582a40674 etc/calamares/modules/shellprocess-pear-autouser.conf
9f1cd576841f411542fc297280189b89fff3ba1a1f5fc88f5c944cd1dc698866 etc/calamares/modules/shellprocess-remove-livecd.conf
e116e2e11733f8eed13ba8834dfe011d942bfc8168e14fbd8d3e7d71fe993439 etc/calamares/modules/unpackfs.conf
e0abc329fb85a7f9c02992e66903bb08e04aada92235c923a359ad590640188d etc/calamares/scripts/chwd-install
818b0c9f692aa373c9a65331b8eb6aeb50b9bdfbd74381ce27f3e3b1cd7aad14 usr/local/bin/alg-preset
9bc50544849b9cec99b5df5bded67ea6d81167dbcaeef1dd928be00dae490954 usr/local/bin/alg-remove-nvidia
dd1a4f53cf077c90cd47e4b704217af53b0a1bae5f815e57b9ecc020059c4aee usr/local/bin/alg-finalisation
df2d020ee4a91129142032733ba284577228e5797fa9857082ad2c79ebd9ab00 etc/mkinitcpio.conf
12bf2f9902ac885f0b1cabf912b4981a0a1d7334012eb4f7a5add14a4a2a1f28 etc/default/grub
e8e97339a121bd7d57b548118ac6a1bc57afe0aff2129048ea8921c37fb6fa36 etc/locale.gen
8d9e0dd51d5f15669a39f9bb5e9123422f2c58aca152c416aea133661bda0a4f usr/share/calamares/modules/machineid.conf
c44abfc5692800b15db1987cb373e8187c8133c130038108bf4d14ca0b4e6b04 usr/share/calamares/modules/services-systemd.conf
f0e87bfb21a6eb884155ba59fbfd739ca3ff0191451375179b111d1ecba4e66f usr/share/calamares/modules/luksbootkeyfile.conf
457cc1aeedc483476c0ad9d6ed2dee9517ba796dc30668f23a7ae9e3bfcdcb50 usr/share/calamares/modules/luksopenswaphookcfg.conf
ebc680c8f13ea27c78d4d72b8e53f1f4147f9df3c7e15ed1930c52683438cd13 usr/share/calamares/modules/bootloader.conf
311cb860376b0a8a3f032cb03eaecdd8ff28522d2b4d3a4fbd0de875b0c4765b usr/share/calamares/modules/grubcfg.conf
70d81a4cba0680b9bdff4d237aab758bd250d05d85c300a810f230fd77760843 usr/share/calamares/modules/umount.conf
0f64ec803da4123d2e344cff536509d6f32b14cde7a0c88d234c1a1e007620d4 usr/share/calamares/modules/initcpiocfg.conf
b82617971ef9d6de7323b0953d061d6b9f14dfed1fe3ff4c6c545381f0bfa9d8 usr/share/calamares/modules/displaymanager.conf
e92c4bcaa8b74c3ad46ee3fabf8c2a0412cc3612a93c13d7b83f1004de721dcf usr/share/calamares/modules/keyboard.conf
c3dc7f67c48efb6745caee9f5146fda1dc46f6b08520e5e9e34c6ac38f30b8a5 usr/lib/calamares/modules/bootloader/main.py
334bc57fbe6ed10000aac527803609e6072d47d277e858e0fa36efe05382c785 usr/lib/calamares/modules/displaymanager/main.py
d9f6e5f455c783f18d17ee07383807d41b5dc6a097b024d4c97ddc9c0ae51a17 usr/lib/calamares/modules/fstab/main.py
612ea6295ff8ef486aae0cc8d137960d738c92cfb1f134155f0575f4c5707b12 usr/lib/calamares/modules/grubcfg/main.py
b9821643c4e177741dd24a8663ec3dfd198d9d1e2ed0c0136afa16824d78aea0 usr/lib/calamares/modules/hwclock/main.py
6ae958887f28dfaa0afe5794b73e360fd2271de9ff9eb36f04859d4263f9bf3b usr/lib/calamares/modules/initcpiocfg/main.py
f331943ac14fe90c51d9c1906de59f58760feaa51df5e143add4885aa068a5cc usr/lib/calamares/modules/localecfg/main.py
0e54cf5108591e6cc156c26678265314806d5d74a0cca5ac70aae49cf5c98aa7 usr/lib/calamares/modules/mount/main.py
421d5ff47bb050e828fae449312e262c9f98b75de1b1c999b57fa5a41f7a926d usr/lib/calamares/modules/networkcfg/main.py
54c7381979743cb859a6671549fa4ddddf0ec7b1b5a774c6c346eba817132823 usr/lib/calamares/modules/packages/main.py
32d4d724506271f519f004a8f23cd27ecb714216dfd39e31040ebe978aff4e26 usr/lib/calamares/modules/unpackfs/main.py"

die() { echo "pearos-bootstrap: $*" >&2; exit 1; }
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
    ! LC_ALL=C grep -q '[^ -~]' "$1" || die "$1 has a character that isn't printable ASCII: it must be typeable at GRUB's prompt"
}

# layout_sfdisk SECTOR_BYTES TOTAL_SECTORS: the partition table, as sfdisk
# input.  The root runs to doAutopartition's last usable sector:
# alignEndSectorTo4K(total - 67), which on 512-byte sectors rounds down to
# the last sector of a 4 KiB page and leaves other sizes alone.  The ESP's
# GPT name is partition.conf's efi label.
layout_sfdisk() {
    local mib=$((1048576 / $1)) s1 s2 e last
    s1=$((ESP_START_MIB * mib))
    s2=$((s1 + ESP_MIB * mib))
    e=$(($2 - GPT_OVERHEAD))
    if [[ $1 -eq 512 ]]; then last=$((e - (e + 1) % 8)); else last=$e; fi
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
# order (the mount module's options: mount.conf's efi entry for the ESP,
# its default for /; check 1 for /, 2 for the ESP), and /tmp on a tmpfs
# when the root's disk is an SSD (tmpOptions' ssd entry; its default entry
# says no tmpfs).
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
    fstab_line "UUID=$1" /boot/efi vfat defaults,umask=0077 2
    fstab_line "/dev/mapper/$2" / ext4 defaults 1
    if [[ $3 == yes ]]; then fstab_line tmpfs /tmp tmpfs defaults,noatime,mode=1777 0; fi
}

# crypttab_text MAPPER LUKS_UUID: /etc/crypttab, the root's line: password
# none (no /crypto_keyfile.bin when the fstab module runs) and the default
# crypttabOptions, luks (/boot is not apart).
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
# writeDefaultKeyboardData (/etc/default/keyboard) as 3.4.2 writes it
# (SetKeyboardLayoutJob.cpp): an XKBOPTIONS line only with an additional
# layout, none here, and BACKSPACE straight after XKBVARIANT.
default_keyboard_text() {
    printf '# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\n'
    printf 'XKBMODEL="%s"\nXKBLAYOUT="%s"\nXKBVARIANT="%s"\nBACKSPACE="guess"\n' "$1" "$2" "$3"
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

# initcpio_hooks PLYMOUTH: initcpiocfg's find_initcpio_features for this
# layout (useSystemdHook false; / in LUKS, /boot not apart, no swap, no LVM,
# ext4): base udev, its fixed list, keymap consolefont, plymouth when the
# target has it, encrypt, filesystems, fsck.  initcpiocfg.conf's "bogus",
# prepended, appended and removed, leaves nothing.
initcpio_hooks() {
    local h="base udev autodetect microcode kms modconf block keyboard keymap consolefont"
    [[ $1 != yes ]] || h="$h plymouth"
    echo "$h encrypt filesystems fsck"
}

# initcpio_rewrite FILE HOOKS FILES: initcpiocfg's write_mkinitcpio_lines:
# FILE's lines stripped, each starting HOOKS, BINARIES, MODULES or FILES
# (checked in that order) replaced by KEY=(...) with initcpiocfg's lists:
# HOOKS, none, none, FILES.
initcpio_rewrite() {
    awk -v hooks="$2" -v files="$3" '
        { sub(/^[ \t\r\n\f\v]+/, ""); sub(/[ \t\r\n\f\v]+$/, "") }
        /^HOOKS/ { print "HOOKS=(" hooks ")"; next }
        /^BINARIES/ { print "BINARIES=()"; next }
        /^MODULES/ { print "MODULES=()"; next }
        /^FILES/ { print "FILES=(" files ")"; next }
        { print }' "$1"
}

# grub_cmdline LUKS_UUID MAPPER PLYMOUTH SYSTEMD_NAMING [EXISTING...]: the
# grubcfg module's kernel parameters: grubcfg.conf's kernel_params (quiet),
# the root's LUKS parameters (systemd naming, with dracut or mkinitcpio's
# systemd hook: rd.luks.uuid; else cryptdevice= and root=), splash with
# Plymouth, then each existing GRUB_CMDLINE_LINUX_DEFAULT parameter whose
# name isn't there yet, nor quiet, resume or splash.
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

# exec_sequence FILE: settings.conf's "- exec:" module names, in order, on
# one line.
exec_sequence() {
    awk '/^- exec:/ { on = 1; next } /^- / { on = 0 } on && /^ *- / { sub(/^ *- */, ""); sub(/[ \t\r]+$/, ""); printf "%s%s", sep, $0; sep = " " }
         END { print "" }' "$1"
}

# stale_entries LABEL LOADER: from efibootmgr -v on stdin, "NUM<tab>LABEL"
# for each Boot#### labelled exactly LABEL or starting LOADER (its path as
# efibootmgr prints it, in any case).  ENVIRON, as awk -v would take the
# path's backslashes for escapes.
stale_entries() {
    WANT=$1 LOADER=$2 awk '
        BEGIN { want = ENVIRON["WANT"]; loader = tolower(ENVIRON["LOADER"]) }
        /^Boot[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f]/ {
            num = substr($1, 5, 4); line = $0
            sub(/^Boot[0-9A-Fa-f]+\*? ?/, "", line)
            t = index(line, "\t"); lbl = t ? substr(line, 1, t - 1) : line
            if (lbl == want || index(tolower(line), loader)) printf "%s\t%s\n", num, lbl
        }'
}

# entropy_bytes POOLSIZE: machineid's new entropy file size, the kernel's
# pool size (/proc/sys/kernel/random/poolsize) but at least 512.
entropy_bytes() {
    local n=${1:-0}
    [[ $n =~ ^[0-9]+$ ]] || n=0
    if (( n >= ENTROPY_MIN )); then echo "$n"; else echo "$ENTROPY_MIN"; fi
}

# shellprocess_expand COMMAND ROOT: CommandList's macro expansion of one
# command: ${ROOT} becomes the target's mount point; any other ${...} is
# one this script doesn't know (it fails).  The '${...}' are literal text.
# shellcheck disable=SC2016
shellprocess_expand() {
    local c=$1
    c=${c//'${ROOT}'/$2}
    case $c in *'${'*) return 1 ;; esac
    printf '%s\n' "$c"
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
# off) is on $DISK.  A ZFS dataset ("pool/ds", the rescue has ZFS) is on
# the disks under its pool's devices; any other source that is no block
# device (tmpfs, a network file system) is on no disk; a block device is
# on the disks under it (all of them: an md array or an LV may sit on
# several), a loop device on the one holding its backing file.
# zpool_vdevs [POOL]: the device paths of POOL's vdevs (all imported pools'
# without POOL), symlinks resolved.
zpool_vdevs() {
    zpool list -vHPL "$@" | awk -F'\t' '{ for (i = 1; i <= NF; i++) if ($i != "") { if ($i ~ /^\/dev\//) print $i; break } }'
}
on_disk() {
    local s=${1%%\[*} d t l bf
    [[ -n $s ]] || die "can't tell what $2 is mounted from"
    if [[ ! -b $s && $s != /* && -e /dev/zfs ]]; then
        d=$(zpool list -Ho name) || die "zpool can't list the imported pools ($2)"
        if grep -qxF -- "${s%%/*}" <<<"$d"; then
            d=$(zpool_vdevs "${s%%/*}") || die "zpool can't list pool ${s%%/*}'s devices ($2)"
            [[ -n $d ]] || die "can't tell which devices hold pool ${s%%/*} ($2)"
            while read -r l; do on_disk "$l" "$2"; done <<<"$d"
            return 0
        fi
    fi
    [[ -b $s ]] || return 0
    d=$(lsblk -snlpo NAME,TYPE "$s" | awk '$2 == "disk" || $2 == "loop" { print $2, $1 }') ||
        die "lsblk can't tell which disk holds $2 ($s)"
    [[ -n $d ]] || die "can't tell which disk holds $2 ($s)"
    while read -r t l; do
        if [[ $t == disk ]]; then [[ $l != "$DISK" ]] || die "$2 is on $DISK"; continue; fi
        bf=$(losetup -nO BACK-FILE "$l" | sed 's/[[:space:]]*$//') || die "can't tell what file backs $l ($2)"
        [[ $bf == /* ]] || die "can't tell what file backs $l ($2)"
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
# An imported ZFS pool's datasets show no mount point there: no imported
# pool may have a device on $DISK (wipefs would stop on it half-way).
if [[ -e /dev/zfs ]]; then
    zv=$(zpool_vdevs) || die "zpool can't list the imported pools' devices"
    while read -r v; do [[ -z $v ]] || on_disk "$v" "imported ZFS pool device $v"; done <<<"$zv"
fi
part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }
ESP=$(part 1) ROOTP=$(part 2)

# --- The live system: the ISO's airootfs.sfs under a tmpfs, chrooted into -----------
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
        echo "pearos-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-pearos "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
# unpackfs.conf's source, as launch.sh points it at the boot medium:
# /run/archiso/bootmnt/arch/x86_64/airootfs.sfs.
SQFS=$W/iso/arch/x86_64/airootfs.sfs
[[ -f $SQFS ]] || die "$ISO has no /arch/x86_64/airootfs.sfs"
mount -t squashfs -o loop,ro "$SQFS" "$W/lower"
SQ=$W/lower L=$W/live
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
osr=$L/etc/os-release; [[ -e $osr ]] || osr=$L/usr/lib/os-release
grep -qx 'NAME="pearOS NiceC0re"' "$osr" 2>/dev/null || die "the ISO's live root isn't pearOS NiceC0re 2026.11 (its os-release)"
grep -qx 'IMAGE_VERSION=2026.11' "$osr" || die "the ISO's live root isn't pearOS NiceC0re 2026.11 (its os-release)"
# shellcheck source=/dev/null
echo "image: $(. "$osr" && echo "${PRETTY_NAME:-$NAME} $IMAGE_VERSION") ($ISO_NAME)"
CAL=$L/etc/calamares
MODS=$CAL/modules
while read -r want f; do
    [[ -f $L/$f ]] || die "the live root has no /$f"
    got=$(sha256sum "$L/$f" | awk '{ print $1 }')
    [[ $got == "$want" ]] || die "the live root's /$f isn't the one this script replays (sha256 $got)"
done <<<"$PINS"
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
mkdir -p "$L/run/lock"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
live() { chroot "$L" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
for t in sfdisk mkfs.fat mkfs.ext4 cryptsetup rsync systemd-machine-id-setup python3 arch-chroot timeout; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done
live python3 -I -c 'import yaml' 2>/dev/null || die "the live root's python3 has no yaml"
# The live session's resolv.conf (networkcfg copies it; arch-chroot binds
# it): the stick's own stands in.
if [[ -s /etc/resolv.conf ]]; then
    rm -f "$L/etc/resolv.conf"
    cp -L /etc/resolv.conf "$L/etc/resolv.conf"
    chmod 644 "$L/etc/resolv.conf"
fi

# --- What only the ISO can tell: its installer's settings, as replayed below -----------
# The files are pinned above; these say what was read from them.
step "checking the installer's settings against what this script replays"
seq_got=$(exec_sequence "$CAL/settings.conf")
[[ $seq_got == "$EXEC_SEQUENCE" ]] || die "settings.conf's exec sequence is \"$seq_got\", not \"$EXEC_SEQUENCE\""
grep -qE '^dont-chroot:[[:space:]]*false' "$CAL/settings.conf" || die "settings.conf's dont-chroot isn't false"
for m in luksbootkeyfile.conf grubcfg.conf bootloader.conf machineid.conf displaymanager.conf keyboard.conf initcpiocfg.conf services-systemd.conf hwclock.conf networkcfg.conf; do
    [[ ! -e $MODS/$m ]] || die "the live root has /etc/calamares/modules/$m: the defaults this script replays aren't the ones in force"
done
# The live kernel, which launch.sh points unpackfs's second entry at
# (/usr/lib/modules/$(uname -r)/vmlinuz): the one the ISO boots.
kdirs=("$SQ"/usr/lib/modules/*/vmlinuz)
[[ ${#kdirs[@]} -eq 1 && ${kdirs[0]} == "$SQ/usr/lib/modules/$KVER/vmlinuz" ]] || die "the image's kernels aren't just $KVER"
cmp -s "${kdirs[0]}" "$W/iso/arch/boot/x86_64/vmlinuz-linux" || die "the ISO boots another kernel than /usr/lib/modules/$KVER/vmlinuz"
[[ $(cat "$SQ/usr/lib/modules/$KVER/pkgbase") == "$KERNEL_PKG" ]] || die "the image's kernel isn't $KERNEL_PKG's"
# shellprocess_cmds CONF: CONF's dontChroot, then each script entry's
# timeout and command (yaml's reading of it, as yaml-cpp's: the commands are
# plain strings), NUL-separated.
shellprocess_cmds() {
    live python3 -I - "/etc/calamares/modules/$1" <<'PY'
import sys, yaml
d = yaml.safe_load(open(sys.argv[1]))
t = d["timeout"]
out = ["true" if d["dontChroot"] else "false"]
for e in d["script"]:
    c, to = (e, t) if isinstance(e, str) else (e["command"], e.get("timeout", t))
    out.append("%d\t%s" % (int(to), c))
sys.stdout.write("\0".join(out) + "\0")
PY
}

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
# The partitions and mount.conf's extraMounts, sorted by mount point:
# / (mountOptions' default, defaults), /boot/efi (its efi entry), /dev
# (bind), /proc, /run (tmpfs), /run/udev (bind), /sys, the efivars (UEFI).
# The installer's mount point is tempfile.mkdtemp's.
TL=$(live mktemp -d /tmp/calamares-root-XXXXXXXX)
T=$L$TL
step "mounting the target at $TL"
mount -t ext4 -o defaults "/dev/mapper/$MAP" "$T"
mkdir -p "$T/boot/efi"; mount -t vfat -o defaults,umask=0077 "$ESP" "$T/boot/efi"
# A slave of the rescue's /dev, as $L/dev is: the image's arch-chroot (in
# pear-autouser and chwd, run on the live side) mounts devtmpfs, devpts
# and shm over $T/dev, and a plain bind of the shared /dev would carry
# them onto the rescue's own /dev while they last.
mkdir -p "$T/dev"; mount --bind /dev "$T/dev"; mount --make-rslave "$T/dev"
mkdir -p "$T/proc"; mount -t proc -o defaults proc "$T/proc"
mkdir -p "$T/run"; mount -t tmpfs -o defaults tmpfs "$T/run"
if [[ -d /run/udev ]]; then mkdir -p "$T/run/udev"; mount --bind /run/udev "$T/run/udev"; fi
mkdir -p "$T/sys"; mount -t sysfs -o defaults sys "$T/sys"
mount -t efivarfs -o defaults efivarfs "$T/sys/firmware/efi/efivars"

# --- unpackfs ---------------------------------------------------------------------------
step "unpackfs: rsync of airootfs.sfs to /, the live kernel to /boot"
mkdir -p "$L/tmp/bko-squashfs"; mount --bind "$SQ" "$L/tmp/bko-squashfs"
EXCLUDES=(--exclude /proc/ --exclude /sys/ --exclude /dev/ --exclude /run/ --exclude /run/udev/ --exclude /sys/firmware/efi/efivars/)
t0=$(date +%s)
set +e
live rsync -aHAXSr '--filter=-x trusted.overlay.*' "${EXCLUDES[@]}" /tmp/bko-squashfs/ "$TL"
rc=$?
set -e
# 23: xattrs the ESP's FAT can't hold, which the installer lets pass.
[[ $rc -eq 0 || $rc -eq 23 ]] || die "rsync failed with $rc"
umount "$L/tmp/bko-squashfs"; rmdir "$L/tmp/bko-squashfs"
[[ $(stat -c %a "$T") != 777 ]] || chmod 755 "$T"
set +e
live rsync -aHAXSr '--filter=-x trusted.overlay.*' "${EXCLUDES[@]}" "/usr/lib/modules/$KVER/vmlinuz" "$TL/boot/vmlinuz-$KERNEL_PKG"
rc2=$?
set -e
[[ $rc2 -eq 0 || $rc2 -eq 23 ]] || die "rsync of the kernel failed with $rc2"
echo "copy took $(( $(date +%s) - t0 )) s (rsync $rc, $rc2), $(du -sh -x "$T" | cut -f1) in /"
# Paths written below from outside the target (by this shell, or by the live
# root's tools, whose / isn't the target's), so that no link (absolute, a
# relative one climbing out, or a linked parent directory) lands a write on
# the stick's or the live root's own files.  Links are judged as this shell
# (or the live root) follows them, not as a chroot into the target would:
# from out here an absolute link leads out.
# - WRITE_FILES are written through (>, cp, install, Python's open): each
#   must resolve inside the target, its parent directories' links and its
#   own followed.
# - REPLACE_FILES are removed (rm -f, which never follows the last link)
#   right before they are made anew, and nothing out here reads or writes
#   them through a link: only their directory must resolve inside the
#   target, and a link of their own may point anywhere.  The image's
#   var/lib/dbus/machine-id -> /etc/machine-id (Arch's), and the same link
#   machineid makes in its place, are such links.
# - WRITE_DIRS are directories whose files are removed first and then
#   written: each must resolve inside the target.
# Checked here and again after each of the image's own steps (the
# shellprocess instances, the packages module).
TR=$(realpath "$T")
WRITE_FILES="etc/fstab etc/crypttab etc/locale.gen etc/locale.gen.bak etc/locale.conf etc/default/locale etc/timezone
    etc/vconsole.conf etc/X11/xorg.conf.d/00-keyboard.conf etc/default/keyboard etc/mkinitcpio.conf crypto_keyfile.bin
    etc/plasmalogin.conf etc/sddm.conf etc/default/grub etc/hostname root/.ssh/authorized_keys
    etc/ssh/ssh_host_ed25519_key etc/ssh/ssh_host_ed25519_key.pub boot/vmlinuz-$KERNEL_PKG"
REPLACE_FILES="$ENTROPY_FILES etc/machine-id var/lib/dbus/machine-id etc/resolv.conf"
WRITE_DIRS="etc etc/default etc/ssh root/.ssh etc/NetworkManager/system-connections var/lib/dbus var/lib/urandom
    var/lib/systemd etc/X11/xorg.conf.d boot boot/efi"
check_writes() {
    local f d r
    for f in $WRITE_FILES $WRITE_DIRS; do
        r=$(realpath -m -- "$T/$f") || die "the image's /$f doesn't resolve (a link loop?)"
        [[ $r == "$TR"/* ]] || die "the image's /$f resolves to $r, outside the target"
    done
    for f in $REPLACE_FILES; do
        d=${f%/*}
        [[ $d != "$f" ]] || d=.
        r=$(realpath -m -- "$T/$d") || die "the image's /$d doesn't resolve (a link loop?)"
        [[ $r == "$TR" || $r == "$TR"/* ]] || die "the image's /$d (holding /$f) resolves to $r, outside the target"
    done
}
check_writes
in_root() { chroot "$T" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root LANG=C.UTF-8 "$@"; }
for t in mkinitcpio lsinitcpio grub-install grub-mkconfig efibootmgr locale-gen pacman pacman-key userdel hwclock \
    systemctl ssh-keygen sshd which lspci findmnt timeout; do
    in_root sh -c "command -v $t" >/dev/null || die "the image has no $t"
done
GRUB_DEFAULTS=$T/etc/default/grub
[[ -f $GRUB_DEFAULTS ]] || die "the image has no /etc/default/grub (grubcfg would write its own)"
[[ ! -e $T/etc/sddm.conf || -f $T/etc/sddm.conf ]] || die "the image's /etc/sddm.conf isn't a file"

# shellprocess INSTANCE CONF WHERE: one shellprocess instance, as
# CommandList runs it: each command with ${ROOT} expanded, through
# /bin/sh -c, in the target (chroot; dontChroot false) or on the live
# system (dontChroot true), cut off after its timeout; a command whose
# text starts with "-" may fail, any other failure stops the install.
# WHERE (target or live) must be what CONF's dontChroot says.
shellprocess() {
    local inst=$1 conf=$2 where=$3 rec first=yes to cmd ign rc
    step "shellprocess@$inst ($conf)"
    shellprocess_cmds "$conf" >"$W/sp-$inst.list" || die "can't read /etc/calamares/modules/$conf"
    while IFS= read -r -d '' rec; do
        if [[ $first == yes ]]; then
            first=no
            case $rec:$where in true:live|false:target) continue ;; esac
            die "$conf's dontChroot is $rec: this script runs it on the $where"
        fi
        to=${rec%%$'\t'*} cmd=${rec#*$'\t'}
        ign=no
        if [[ $cmd == -* ]]; then ign=yes cmd=${cmd#-}; fi
        cmd=$(shellprocess_expand "$cmd" "$TL") || die "$conf has a command with a macro this script doesn't expand"
        echo "  \$ $cmd"
        set +e
        if [[ $where == target ]]; then
            in_root timeout "$to" /bin/sh -c "$cmd" </dev/null 2>&1 | sed 's/^/    | /'
            rc=${PIPESTATUS[0]}
        else
            live timeout "$to" /bin/sh -c "$cmd" </dev/null 2>&1 | sed 's/^/    | /'
            rc=${PIPESTATUS[0]}
        fi
        set -e
        if [[ $rc -ne 0 ]]; then
            [[ $ign == yes ]] || die "shellprocess@$inst: \"$cmd\" failed with $rc: the installer stops here"
            echo "    (exit $rc, ignored: the command's leading -)"
        fi
    done <"$W/sp-$inst.list"
    [[ $first == no ]] || die "$conf has no commands"
    check_writes
}

# --- machineid --------------------------------------------------------------------------
step "machineid, fstab, crypttab"
# REPLACE_FILES: removed first, so a link of the image's (D-Bus's
# machine-id) is never followed from out here.
for f in $ENTROPY_FILES; do rm -f "$T/$f"; done
rm -f "$T/var/lib/dbus/machine-id" "$T/etc/machine-id"
eb=$(entropy_bytes "$(cat /proc/sys/kernel/random/poolsize 2>/dev/null || echo 0)")
for f in $ENTROPY_FILES; do
    mkdir -p "$(dirname "$T/$f")"
    head -c "$eb" /dev/urandom >"$T/$f"
done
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

# --- locale (the time zone), keyboard, localecfg ---------------------------------------
step "time zone $TZONE, keyboard $KEYMAP, locale $LOCALE"
[[ -e $T/usr/share/zoneinfo/$TZONE ]] || die "the image has no zoneinfo for $TZONE"
in_root rm -f /etc/localtime
in_root ln -s "/usr/share/zoneinfo/$TZONE" /etc/localtime
echo "$TZONE" >"$T/etc/timezone"
# keyboard: KEYMAP= in vconsole.conf (the "us" layout's console keymap is
# us; /lib/kbd/keymaps/xkb, convertedKeymapPath, isn't on Arch, so the
# legacy table's), the X11 file, /etc/default/keyboard (the image has
# /etc/default; writeEtcDefaultKeyboard isn't set, so true).
vconsole_rewrite "$T/etc/vconsole.conf" "$KEYMAP" >"$W/vconsole.conf"
cat "$W/vconsole.conf" >"$T/etc/vconsole.conf"
mkdir -p "$T/etc/X11/xorg.conf.d"
x11_keyboard_text "$KEYMAP" "" >"$T/etc/X11/xorg.conf.d/00-keyboard.conf"
[[ -d $T/etc/default ]] || die "the image has no /etc/default"
default_keyboard_text pc105 "$KEYMAP" "" >"$T/etc/default/keyboard"
# localecfg: a locale.gen.bak put back first (the image has none), the
# rewrite (the live system has /etc/locale.gen), locale-gen in the target
# (its exit not checked), locale.conf, and /etc/default/locale.
if [[ -e $T/etc/locale.gen.bak ]]; then cp --preserve=mode,timestamps "$T/etc/locale.gen.bak" "$T/etc/locale.gen"; fi
locale_gen_rewrite "$T/etc/locale.gen" "$LOCALE" >"$W/locale.gen"
cat "$W/locale.gen" >"$T/etc/locale.gen"
in_root locale-gen >"$W/locale-gen.log" 2>&1 || { tail -n 5 "$W/locale-gen.log"; echo "locale-gen failed (the installer goes on too)"; }
locale_conf_text "$LOCALE" >"$T/etc/locale.conf"
locale_conf_text "$LOCALE" >"$T/etc/default/locale"

# --- luksbootkeyfile, luksopenswaphookcfg -------------------------------------------------
step "luksbootkeyfile: /crypto_keyfile.bin in a second key slot"
(umask 077; head -c "$KEYFILE_BYTES" /dev/urandom >"$T/crypto_keyfile.bin")
chmod 600 "$T/crypto_keyfile.bin"
[[ $(stat -c %s "$T/crypto_keyfile.bin") -eq $KEYFILE_BYTES ]] || die "/crypto_keyfile.bin isn't $KEYFILE_BYTES bytes"
dump=$(in_root cryptsetup luksDump "$ROOTP")
[[ $(sed -n 's/^Version:[[:space:]]*//p' <<<"$dump") == 1 ]] || die "$ROOTP isn't LUKS1"
in_root cryptsetup luksAddKey --key-file=- "$ROOTP" /crypto_keyfile.bin <"$KEY"
in_root cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin "$ROOTP" || die "/crypto_keyfile.bin doesn't open $ROOTP"
# luksopenswaphookcfg: no swap, so no /etc/openswap.conf.

# --- shellprocess@algmkinitcpio, initcpiocfg, initcpio ------------------------------------
shellprocess algmkinitcpio shellprocess-alg-mkinitcpio.conf target
step "initcpiocfg: /etc/mkinitcpio.conf from the live system's"
plymouth=no; in_root sh -c 'which plymouth' >/dev/null 2>&1 && plymouth=yes
files=; [[ -f $T/crypto_keyfile.bin ]] && files=/crypto_keyfile.bin
initcpio_rewrite "$L/etc/mkinitcpio.conf" "$(initcpio_hooks "$plymouth")" "$files" >"$W/mkinitcpio.conf"
cat "$W/mkinitcpio.conf" >"$T/etc/mkinitcpio.conf"
grep -E '^(MODULES|BINARIES|FILES|HOOKS)=' "$T/etc/mkinitcpio.conf" | sed 's/^/    /'
step "initcpio: mkinitcpio -p $KERNEL_PKG"
for f in "$T"/boot/initramfs*; do if [[ -f $f ]]; then chmod 600 "$f"; fi; done
in_root mkinitcpio -p "$KERNEL_PKG" >"$W/mkinitcpio.log" 2>&1 || { tail -n 20 "$W/mkinitcpio.log"; die "mkinitcpio -p $KERNEL_PKG failed: the installer stops here"; }
grep -E '==> (Building|Image generation|WARNING|ERROR)' "$W/mkinitcpio.log" | sed 's/^/    /' || true

# --- removeuser, shellprocess@pear-autouser --------------------------------------------------
step "removeuser: $LIVE_USER"
in_root userdel -f -r "$LIVE_USER" || echo "userdel -f -r $LIVE_USER failed (the installer only warns)"
shellprocess pear-autouser shellprocess-pear-autouser.conf live

# --- displaymanager, networkcfg, hwclock, services-systemd -----------------------------
step "displaymanager, networkcfg, hwclock, services-systemd"
dms=()
for dm in $DM_LIST; do
    [[ -e $T/usr/bin/$dm || -e $T/usr/sbin/$dm ]] && dms+=("$dm")
done
[[ ${dms[*]:-} == "plasmalogin sddm" ]] || die "the image's display managers are \"${dms[*]:-}\", not plasmalogin and sddm"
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
# set_autologin, as the module does it for each: configparser on the file,
# no autologin (no users module: no autoLoginUser), Session=plasma.
for conf in /etc/plasmalogin.conf /etc/sddm.conf; do
    [[ ! -e $T$conf || -f $T$conf ]] || die "the image's $conf isn't a file"
    live python3 -I - "$TL$conf" "$de" <<'PY'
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
done
# networkcfg: the live session's NetworkManager connections (none on the
# image) and its /etc/resolv.conf (the stick's, above), copied without
# following a link.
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
# services-systemd: units: [], nothing.

# --- packages ---------------------------------------------------------------------------
step "packages: pacman -Rs, one by one, failures warned"
for p in $PKG_REMOVE; do
    if in_root pacman -Rs --noconfirm "$p" >>"$W/pacman-remove.log" 2>&1; then echo "    pacman -Rs $p"
    else echo "    pacman -Rs $p: failed (the installer only warns)"; tail -n 2 "$W/pacman-remove.log" | sed 's/^/      /'; fi
done
check_writes

# --- shellprocess@chwd ------------------------------------------------------------------
shellprocess chwd shellprocess-chwd.conf live
[[ -s $T/boot/initramfs-$KERNEL_PKG.img ]] || die "no /boot/initramfs-$KERNEL_PKG.img after chwd: the system couldn't boot"

# --- grubcfg ----------------------------------------------------------------------------
step "grubcfg"
plymouth=no; in_root sh -c 'which plymouth' >/dev/null 2>&1 && plymouth=yes
sdnaming=no; in_root sh -c 'which dracut' >/dev/null 2>&1 && sdnaming=yes
if in_root sh -c 'grep -q "^HOOKS.*systemd" /etc/mkinitcpio.conf' 2>/dev/null; then sdnaming=yes; fi
[[ $sdnaming == no ]] || die "the image has dracut or mkinitcpio's systemd hook: grubcfg would write rd.luks.uuid="
# shellcheck disable=SC2046
cmdline=$(grub_cmdline "$LUKS_UUID" "$MAP" "$plymouth" "$sdnaming" $(grub_default_params "$GRUB_DEFAULTS"))
grub_default_rewrite "$GRUB_DEFAULTS" "$cmdline" "$DISTRIBUTOR" yes >"$W/grub.default"
rm "$GRUB_DEFAULTS"
cat "$W/grub.default" >"$GRUB_DEFAULTS"
grep -E '^GRUB_(CMDLINE_LINUX_DEFAULT|DISTRIBUTOR|ENABLE_CRYPTODISK)=' "$GRUB_DEFAULTS" | sed 's/^/    /'

# --- shellprocess@remove-livecd ----------------------------------------------------------
shellprocess remove-livecd shellprocess-remove-livecd.conf target

# --- bootloader -------------------------------------------------------------------------
step "the boot loader"
# Not the installer's: an earlier pearOS's entries go first.  GRUB 2.16's
# grub-install makes none when one with this loader's path is there ("GRUB
# already registered with EFI"), even if its partition was erased long ago.
nvram=$(in_root efibootmgr -v) || die "efibootmgr -v failed"
while IFS=$'\t' read -r n lbl; do
    echo "NVRAM: deleting Boot$n ($lbl)"
    in_root efibootmgr -q -b "$n" -B </dev/null || die "can't delete Boot$n"
done < <(stale_entries "$EFI_ID" "\\EFI\\$EFI_ID\\grubx64.efi" <<<"$nvram")
in_root grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=$EFI_ID --force
# installEFIFallback: EFI/pearOS_NiceC0re/grubx64.efi copied (shutil.copy2)
# to bootx64.efi in the ESP's EFI/boot directory, in whatever case it has.
efi=$T/boot/efi
cased() {
    local c
    for c in "$1"/*; do
        [[ -e $c && $(printf '%s' "${c##*/}" | tr '[:upper:]' '[:lower:]') == "$2" ]] && { echo "$c"; return; }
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
# grub-mkconfig as the installer runs it: GRUB 2.16 leaves os-prober off
# unless GRUB_DISABLE_OS_PROBER=false, which the image's file has only
# commented out.
in_root grub-mkconfig -o /boot/grub/grub.cfg 2>"$W/grub-mkconfig.log" || { tail -n 10 "$W/grub-mkconfig.log"; die "grub-mkconfig failed"; }
cfg=$T/boot/grub/grub.cfg
grep -qE "^[[:space:]]*linux[[:space:]]+/boot/vmlinuz-${KERNEL_PKG}[[:space:]]" "$cfg" || die "/boot/grub/grub.cfg doesn't boot /boot/vmlinuz-$KERNEL_PKG"
grep -qE "^[[:space:]]*initrd[[:space:]](.*[[:space:]])?/boot/initramfs-$KERNEL_PKG\.img\$" "$cfg" || die "/boot/grub/grub.cfg doesn't load /boot/initramfs-$KERNEL_PKG.img"
grep -qE "^[[:space:]]*cryptomount -u ($nodash|$LUKS_UUID)" "$cfg" || die "/boot/grub/grub.cfg has no cryptomount for the root's volume"
! grep -q '^[[:space:]]*menuentry .*(on /dev/' "$cfg" || die "/boot/grub/grub.cfg lists another disk's system (os-prober ran)"
partuuid=$(blkid -s PARTUUID -o value "$ESP")
nvram=$(in_root efibootmgr -v)
grep -iF "\\EFI\\$EFI_ID\\grubx64.efi" <<<"$nvram" | grep -i "$partuuid" >/dev/null ||
    die "grub-install made no NVRAM entry for EFI/$EFI_ID/grubx64.efi on $ESP ($partuuid)"

# umount copies no log: Calamares 3.4.2's C++ umount module ignores
# umount.conf's old srcLog/destLog keys, and preservefiles isn't in the
# exec sequence, so a stock install has no /var/log/Calamares.log either.

# --- BackShot1's host name and SSH -------------------------------------------------------
step "for BackShot1: host name $HOST, root by key only over SSH, the fixed host key, avahi"
check_writes
echo "$HOST" >"$T/etc/hostname"
for u in sshd avahi-daemon; do
    [[ -e $T/usr/lib/systemd/system/$u.service ]] || die "the image has no $u.service"
done
# sshd reads no drop-in (no Include) and lets root in by key only already.
! grep -qiE '^[[:space:]]*Include[[:space:]]' "$T/etc/ssh/sshd_config" ||
    die "the image's /etc/ssh/sshd_config has an Include: this script expected none"
[[ $(grep -iE '^[[:space:]]*PermitRootLogin[[:space:]]' "$T/etc/ssh/sshd_config" | head -n 1 | awk '{ print $2 }') == prohibit-password ]] ||
    die "the image's /etc/ssh/sshd_config doesn't start with PermitRootLogin prohibit-password"
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_root ssh-keygen -A >/dev/null
in_root systemctl enable avahi-daemon.service >/dev/null 2>&1 || true
for u in sshd avahi-daemon; do
    [[ $(in_root systemctl is-enabled "$u.service" 2>/dev/null) == enabled ]] || die "$u.service isn't enabled"
done

step "checking"
cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
[[ $(stat -c %a "$T/crypto_keyfile.bin") == 600 ]] || die "/crypto_keyfile.bin isn't mode 600"
INITRAMFS=/boot/initramfs-$KERNEL_PKG.img
in_root lsinitcpio "$INITRAMFS" >"$W/initrd-files.txt" 2>&1 || { tail -n 5 "$W/initrd-files.txt"; die "lsinitcpio can't list $INITRAMFS"; }
grep -qE '(^|/)crypto_keyfile\.bin$' "$W/initrd-files.txt" || die "$INITRAMFS has no crypto_keyfile.bin: the initramfs would ask again"
grep -qE '(^|/)hooks/encrypt$' "$W/initrd-files.txt" || die "$INITRAMFS has no encrypt hook: it couldn't open the root"
echo "initramfs $INITRAMFS: encrypt hook, crypto_keyfile.bin; mode $(stat -c %a "$T$INITRAMFS")"
left=$(for f in /usr/bin/calamares /etc/sudoers.d/g_wheel /etc/sddm.conf.d/autologin.conf /home/$LIVE_USER; do
    [[ ! -e $T$f && ! -L $T$f ]] || echo "$f"; done)
[[ -z $left ]] || echo "still there (as the installer would leave them): $(paste -sd ' ' - <<<"$left")"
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
for u in sshd avahi-daemon NetworkManager systemd-networkd display-manager; do echo "$u: $(in_root systemctl is-enabled "$u" 2>&1 || true)"; done
in_root id default || true
grep -E '^\[Autologin\]|^(User|Session)=' "$T/etc/sddm.conf" || true
grep -E '^default ' "$T/etc/sudoers" || true
in_root pacman -Q chwd linux-cachyos-lts-headers dkms linux-cachyos-lts-nvidia-open 2>&1 | sed 's/^/    pacman -Q: /' || true
ls -l "$T/crypto_keyfile.bin" "$T$INITRAMFS" "$T/boot/vmlinuz-$KERNEL_PKG"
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
echo BKO-PEAROS-INSTALL-OK
