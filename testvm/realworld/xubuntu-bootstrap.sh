#!/bin/bash
# Install Xubuntu 26.04.1 LTS on a real machine from another running Linux
# (the BackOtter rescue stick), the way Xubuntu's own installer does "Erase
# disk" with "Use LVM and encryption", for BackShot1 (docs/design/xubuntu.md).
# The installer is the ubuntu-desktop-bootstrap snap (revision 589): a
# Flutter UI over subiquity, which drives curtin 24.0.0-193-g67962f8bb.
# subiquity's and curtin's steps are replayed one by one from their code (in
# the snap, in the ISO's live layer), with the tools the installer runs on
# the live system (sfdisk, mkfs, cryptsetup, lvm, rsync, mkswap) taken from
# the live system itself: the ISO's three squashfs layers under a tmpfs
# overlay, chrooted into, as the live session is.  As root, on the rescue:
#
#   xubuntu-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       xubuntu-26.04.1-desktop-amd64.iso (check SHA256SUMS.gpg
#             first, where it was downloaded); its sha256 is checked here
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the volume's passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at the
#             installer's encryption page and at each boot until bs1-adopt)
#
# The disk, as subiquity's guided "LVM and encryption" lays it out (UEFI,
# GPT; the partition sizes are subiquity's scale factors, so on a disk over
# about 23 GiB):
#   p1  at 1 MiB, 1075 MiB, the ESP (type C12A7328-...), mkfs.vfat -I -F 32,
#       no label, /boot/efi
#   p2  2048 MiB ext4 (mkfs.ext4 -F -U <uuid4>), /boot, not encrypted
#   p3  the rest but the last MiB: cryptsetup luksFormat with no options (the
#       live cryptsetup 2.8.4's own defaults), opened as dm_crypt-0 (curtin's
#       action id: subiquity names no mapping), the PV of the VG ubuntu-vg,
#       whose LV ubuntu-lv is ext4 at /
# No partition names, no file system labels, no swap partition: the swap is
# curtin's /swap.img on /, sized from the RAM (8 GiB of RAM: 4 GiB).  The
# root LV takes the whole VG (sizing policy ALL); subiquity's own default
# is SCALED (100 GiB on a big disk), and which one Xubuntu's UI sends is not
# known from the ISO (UNVERIFIED: SIZING below; docs/design/xubuntu.md).
# fstab is curtin's (by-id/dm-uuid-LVM-... for /, by-uuid for /boot and the
# ESP, each under its "# ... was on ... during curtin installation" line, then
# the swap file's tab-separated line); crypttab "dm_crypt-0 UUID=<UUID> none
# luks".  The installed system's initramfs is dracut's, host-only (dracut's
# built-in default: nothing in the image sets hostonly), so it carries that
# crypttab and systemd-cryptsetup asks for the passphrase at boot.
#
# The rest as the installer does it with the network up: apt with the ISO's
# pool (cdrom.sources) and the archive, and curtin's cloud-init guard
# curtin-preserve-sources.cfg; setupcon --save-only (the keyboard
# controller's setup_target); the OEM metapackages ubuntu-drivers list-oem
# names (none, or the script refuses the machine); curtin diverts update-initramfs
# (dracut's wrapper) while it installs cryptsetup, lvm2, efibootmgr,
# grub-efi-amd64, grub-efi-amd64-signed and shim-signed and makes sure of
# linux-generic (a newer one from the archive replaces the image's), then
# restores it and runs dpkg-reconfigure on each kernel (dracut, update-grub);
# GRUB by dpkg-reconfigure grub-efi-amd64, update-grub and
# /usr/lib/grub/grub-multi-install; the user tester (the installer's group
# list as the image has it), the language packs check-language-support -l
# en_US names, unattended-upgrades' security run, the apt setup put back, the
# installer's cloud-init files (the locale en_US.UTF-8 and the time zone
# Europe/Paris are cloud-init's on the first boot, as with the installer).
# A random password for tester is in /root/tester-password (mode 600,
# printed nowhere); root's password stays locked.  Then, for BackShot1 only:
# openssh-server from the archive (avahi-daemon is in the image), root by
# key only, the fixed host key, sshd and avahi enabled (HOSTNAME.local).
# The passphrase is read only by cryptsetup, from KEYS_DIR on its stdin:
# never printed, logged, copied or put on a command line, and checked to be
# in no file of the new system.  Prints BKO-XUBUNTU-INSTALL-OK.
#
# Where this is not the installer (each also in docs/design/xubuntu.md):
# update-grub runs with os-prober off (a build-time grub.d drop-in, removed
# after), so the stick and the backup drive aren't listed in grub.cfg; the
# disk is cleared by wipefs and zeroing, not curtin's wipe; the image's
# ubuntu.sources is kept as it is (curtin's apt-config regenerates it from
# the mirror the live session picked: UNVERIFIED); the live session's own
# state (its machine-id: a fresh one here; its NetworkManager connections and
# Bluetooth pairings, which two postinst.d hooks copy; its logs in
# /var/log/installer; its running kernel, which apt and unattended-upgrades
# keep as the booted one: given to them by APT_CONFIG) is stood in for as
# noted where each happens; a machine
# for which ubuntu-drivers lists OEM metapackages is refused, not replayed.

# shellcheck disable=SC2016  # dpkg-query formats, apt.conf and sh -c bodies, by design
set -euo pipefail
USAGE="usage: xubuntu-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_SHA256=0cd5160f72ae6b7a26be7a29248b60cbd579b9e6aa8fbd274e95264da0ade43d
ISO_INFO='Xubuntu 26.04.1 LTS "Resolute Raccoon" - Release amd64 (20260826.1)'
# subiquity's guided layout and curtin's names.
MIB=1048576
GUID_ESP=C12A7328-F81F-11D2-BA4B-00A0C93EC93B
DM_NAME=dm_crypt-0
VG=ubuntu-vg
LV=ubuntu-lv
LUKS_OVERHEAD_MIB=16
LVM_OVERHEAD_MIB=1
LVM_CHUNK_MIB=4
# The root LV's sizing policy: all (the whole VG) or scaled (subiquity's
# server default).  UNVERIFIED which one the Flutter UI sends.
SIZING=all
SWAP_FILE=/swap.img
EFI_ID=ubuntu
# What a person picks in the installer's pages.
TZONE=Europe/Paris
LOCALE=en_US.UTF-8
KEYMAP=us
USERNAME=tester
UU_POLICY=security
W=/run/bko-xubuntu
umask 022

die() { echo "xubuntu-bootstrap: $*" >&2; exit 1; }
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

# scale_part efi|bootfs AVAILABLE: subiquity's scale_partitions over its
# three factors (uefi 538 MiB..1075 MiB prio 538, bootfs 1792..2048 MiB prio
# 1024, rootfs 900 MiB.. prio 10000), in Python's floating point
# (int((available / 11562) * priority)), clamped to the factor's bounds.
scale_part() {
    awk -v kind="$1" -v a="$2" -v mib="$MIB" 'BEGIN {
        if (kind == "efi") { p = 538; lo = 538 * mib; hi = 1075 * mib } else { p = 1024; lo = 1792 * mib; hi = 2048 * mib }
        v = int((a / 11562) * p)
        if (v < lo) v = lo; else if (v > hi) v = hi
        printf "%.0f\n", v
    }'
}
align_up() { echo $(( ($1 + $2 - 1) / $2 * $2 )); }
align_down() { echo $(( $1 / $2 * $2 )); }

# layout_bytes DISK_BYTES: "ESP_START ESP_SIZE BOOT_START BOOT_SIZE
# ROOT_START ROOT_SIZE", in bytes.  The gap runs from 1 MiB to the last MiB
# boundary 1 MiB before the end; the ESP's size is scaled from the whole
# disk, /boot's from the gap the ESP leaves, each aligned up to 1 MiB; p3
# takes the rest of the gap.
layout_bytes() {
    local disk=$1 end esp boot s1 s2 s3
    end=$(align_down $((disk - MIB)) $MIB)
    s1=$MIB
    esp=$(align_up "$(scale_part efi "$disk")" $MIB)
    s2=$((s1 + esp))
    boot=$(align_up "$(scale_part bootfs $((end - s2)))" $MIB)
    s3=$((s2 + boot))
    (( end - s3 >= 4 * 1024 * MIB )) || die "a $disk-byte disk leaves p3 only $(( (end - s3) / MIB )) MiB"
    echo "$s1 $esp $s2 $boot $s3 $((end - s3))"
}

# layout_sfdisk SECTOR_BYTES DISK_BYTES: curtin's sfdisk script (block_meta_v2
# GPTPartTable.render): "label: gpt", first-lba only when a partition starts
# below sector 2048, a blank line, then "N:  start=S size=Z type=T" with no
# type on p2 and p3 (subiquity gives them no flag).
layout_sfdisk() {
    local ss=$1 l
    read -r -a l <<<"$(layout_bytes "$2")"
    echo "label: gpt"
    (( l[0] / ss >= 2048 )) || echo "first-lba: $((l[0] / ss))"
    echo
    echo "1:  start=$((l[0] / ss)) size=$((l[1] / ss)) type=$GUID_ESP"
    echo "2:  start=$((l[2] / ss)) size=$((l[3] / ss))"
    printf '%s' "3:  start=$((l[4] / ss)) size=$((l[5] / ss))"
}

# vg_bytes P3_BYTES: subiquity's VG size: the LUKS volume (16 MiB of header
# off) less LVM's 1 MiB, aligned down to 4 MiB extents.
vg_bytes() { align_down $(($1 - LUKS_OVERHEAD_MIB * MIB - LVM_OVERHEAD_MIB * MIB)) $((LVM_CHUNK_MIB * MIB)); }

# lv_bytes all|scaled VG_BYTES: guided_lvm's LV size.
lv_bytes() {
    local g=$((1024 * MIB)) v=$2 s
    case $1 in
    all) echo "$v" ;;
    scaled)
        if (( v < 10 * g )); then s=$v
        elif (( v < 20 * g )); then s=$((10 * g))
        elif (( v < 200 * g )); then s=$((v / 2))
        else s=$((100 * g)); fi
        align_down "$s" $((LVM_CHUNK_MIB * MIB)) ;;
    *) die "sizing policy \"$1\"" ;;
    esac
}

# mkfs_args ext4|fat32 LOGICAL_SECTOR_BYTES: curtin's mkfs flags (block/mkfs.py):
# force, and the sector size when it isn't 512.
mkfs_args() {
    case $1 in
    ext4) if (( $2 > 512 )); then echo "-F -b $2"; else echo "-F"; fi ;;
    fat32) if (( $2 > 512 )); then echo "-I -F 32 -S $2 -s 1"; else echo "-I -F 32"; fi ;;
    esac
}

# swap_bytes MEM_BYTES AVAIL_BYTES: curtin's suggested_swapsize with the
# target's free space (maxsize: a quarter of it, at most 8 GiB); 0 for none.
swap_bytes() {
    local mem=$1 g=$((1024 * MIB)) max size
    max=$(($2 / 4)); (( max <= 8 * g )) || max=$((8 * g))
    if (( mem <= g )); then size=$((mem * 2))
    elif (( mem <= 2 * g )); then size=$((2 * g))
    elif (( mem <= 4 * g )); then size=$mem
    elif (( mem <= 16 * g )); then size=$((4 * g))
    elif (( mem <= 64 * g )); then size=$((mem / 2))
    else echo "$max"; return; fi
    (( size <= max )) || size=$max
    if (( 2 * size < mem && size < 4 * g )); then echo 0; else echo "$size"; fi
}

# volume_spec TYPE DEVLINKS...: curtin's get_volume_spec: a dm-uuid- link for
# lvm and crypt, else a /dev/disk/by-uuid/ one, the first of each in udev's
# order; nothing when there's none.
volume_spec() {
    local t=$1 l; shift
    for l in "$@"; do
        case $t in
        lvm | crypt) [[ ${l##*/} == dm-uuid-* ]] && { echo "$l"; return 0; } ;;
        *) [[ $l == /dev/disk/by-uuid/* ]] && { echo "$l"; return 0; } ;;
        esac
    done
    return 1
}

# fstab_text ROOT_SPEC ROOT_DEV BOOT_SPEC BOOT_DEV ESP_SPEC ESP_DEV SWAP_MIB:
# curtin's /etc/fstab: distro.fstab_header, then each mount as
# fstab_line_for_data writes it (its comment, "SPEC PATH TYPE defaults 0 1"),
# in subiquity's order (/ before /boot before /boot/efi), then add_swap's
# tab-separated line when there's a swap file.
fstab_text() {
    cat <<'EOF'
# /etc/fstab: static file system information.
#
# Use 'blkid' to print the universally unique identifier for a
# device; this may be used with UUID= as a more robust way to name devices
# that works even if disks are added and removed. See fstab(5).
#
# <file system> <mount point>   <type>  <options>       <dump>  <pass>
EOF
    printf '# / was on %s during curtin installation\n%s / ext4 defaults 0 1\n' "$2" "$1"
    printf '# /boot was on %s during curtin installation\n%s /boot ext4 defaults 0 1\n' "$4" "$3"
    printf '# /boot/efi was on %s during curtin installation\n%s /boot/efi vfat defaults 0 1\n' "$6" "$5"
    if (( $7 > 0 )); then printf '%s\tnone\tswap\tsw\t0\t0\n' "$SWAP_FILE"; fi
}

# crypttab_text NAME LUKS_UUID: curtin's dm_crypt line (key none, options luks).
crypttab_text() { printf '%s UUID=%s none luks\n' "$1" "$2"; }

# carryover_params CMDLINE: curtin's get_carryover_params: what follows the
# first " --- " (or " -- "), BOOTIF=, initrd= and BOOT_IMAGE= dropped, after
# any console= of the part before it that isn't carried already.
carryover_params() {
    local c=" $1 " lead extra out=() t s
    if [[ $c == *" --- "* ]]; then lead=${c%% --- *} extra=${c#* --- }
    elif [[ $c == *" -- "* ]]; then lead=${c%% -- *} extra=${c#* -- }
    else lead=$c extra=""; fi
    local carry=()
    for t in $extra; do
        [[ $t =~ ^(BOOTIF=|initrd=|BOOT_IMAGE=) ]] && continue
        carry+=("$t")
    done
    for t in $lead; do
        [[ " ${carry[*]:-} " == *" $t "* ]] && continue
        [[ $t == console=* ]] && out+=("$t")
    done
    s="${out[*]:-} ${carry[*]:-}"
    s=${s# }; s=${s% }
    printf '%s\n' "$s"
}

# grub_default_replace FILE ARGS: replace_grub_cmdline_linux_default: from
# the first "GRUB_CMDLINE_LINUX_DEFAULT=" (anywhere in a line) to the line's
# end becomes GRUB_CMDLINE_LINUX_DEFAULT="ARGS"; appended when there's none.
grub_default_replace() {
    awk -v new="GRUB_CMDLINE_LINUX_DEFAULT=\"$2\"" '
        !done && (i = index($0, "GRUB_CMDLINE_LINUX_DEFAULT=")) { print substr($0, 1, i - 1) new; done = 1; next }
        { print }
        END { if (!done) print new }' "$1"
}

# hosts_text HOSTNAME: subiquity's HOSTS_CONTENT.
hosts_text() {
    printf '127.0.0.1 localhost\n127.0.1.1 %s\n\n# The following lines are desirable for IPv6 capable hosts\n' "$1"
    printf '::1     ip6-localhost ip6-loopback\nfe00::0 ip6-localnet\nff00::0 ip6-mcastprefix\nff02::1 ip6-allnodes\nff02::2 ip6-allrouters\n'
}

# keyboard_text LAYOUT VARIANT OPTIONS: the keyboard model's /etc/default/keyboard.
keyboard_text() {
    printf '# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\nXKBMODEL="pc105"\n'
    printf 'XKBLAYOUT="%s"\nXKBVARIANT="%s"\nXKBOPTIONS="%s"\n\nBACKSPACE="guess"\n' "$1" "$2" "$3"
}

# netplan_text ETHERNET WIFI (yes/no each): the network model's
# 00-installer-config.yaml: no device has a configuration of its own on the
# NetworkManager desktop, so only the empty maps of the kinds there are,
# under stringify_config's comment (yaml.dump, keys sorted).
netplan_text() {
    printf "# This is the network config written by 'subiquity'\nnetwork:\n"
    [[ $1 != yes ]] || printf '  ethernets: {}\n'
    printf '  version: 2\n'
    [[ $2 != yes ]] || printf '  wifis: {}\n'
}

# installer_groups: subiquity's users-and-groups list plus sudo, those of
# them the target has (one group name per line on stdin), sorted, comma-joined.
installer_groups() {
    local have g out=()
    have=$(cat)
    for g in adm cdrom dip lpadmin plugdev sambashare debian-tor libvirtd users lxd sudo; do
        grep -qxF "$g" <<<"$have" && out+=("$g")
    done
    printf '%s\n' "${out[@]}" | LC_ALL=C sort | paste -sd , -
}

# linux_images: from dpkg-query's "Package/Status-Abbrev/Provides" lines on
# stdin, the installed packages that provide linux-image (curtin's
# dpkg_query_list_kernels).
linux_images() {
    awk -F/ '$2 == "ii " { n = split($3, p, ", "); for (i = 1; i <= n; i++) if (p[i] == "linux-image") { print $1; break } }'
}

# bzimage_release FILE: the release of an x86 bzImage (its setup header's
# kernel_version string), as uname -r reports it once booted.
bzimage_release() {
    local off
    [[ $(od -An -c -j 514 -N 4 "$1" | tr -d ' ') == HdrS ]] || return 1
    off=$(od -An -tu2 -j 526 -N 2 "$1" | tr -d ' ')
    [[ $off =~ ^[0-9]+$ ]] && ((off > 0)) || return 1
    dd if="$1" bs=1 skip=$((off + 512)) count=128 2>/dev/null | tr '\0' '\n' | awk 'NR == 1 && NF { print $1; f = 1 } END { exit !f }'
}

# booted_kernel_conf RELEASE PATTERN...: an apt.conf that protects RELEASE's
# packages from auto-removal as apt protects the booted kernel's (libapt's
# GetProtectedKernelsFilter: "^PATTERN-RELEASE$", RELEASE regex-escaped, for
# each of APT::VersionedKernelPackages).
booted_kernel_conf() {
    local rel p
    rel=$(printf '%s' "$1" | sed 's/[][\\.^$*+?(){}|]/\\&/g')
    shift
    echo 'APT::NeverAutoRemove {'
    for p in "$@"; do printf '  "^%s-%s$";\n' "$p" "$rel"; done
    echo '};'
}

# uu_conf_text security|all: the temporary apt.conf.d file subiquity runs
# unattended-upgrades with.
uu_conf_text() {
    cat <<'EOF'
# Config for the unattended-upgrades run to avoid failing on battery power or
# a metered connection.
Unattended-Upgrade::OnlyOnACPower "false";
Unattended-Upgrade::Skip-Updates-On-Metered-Connections "true";

# Set MinimalSteps to false to speedup install times. "true", the default, will
# atmoize updates to enable interrupts between downloads, but this causes the
# install to slow down considerably. This is a major bottleneck of the install.
# Some testing shows a 3-4x speedup on the unattended-upgrades section of the
# install when this is set to false. However, this will make interrupting
# this section of the install process difficult.
Unattended-Upgrade::MinimalSteps "false";
EOF
    if [[ $1 == all ]]; then
        printf '# A modified version of the unattended-upgrades default Allowed-Origins\n# to include updates in the permitted origins.\n'
    else
        printf '# A copy of the current default unattended-upgrades config to grab\n# security.\n'
    fi
    printf 'Unattended-Upgrade::Allowed-Origins {\n'
    printf '        "${distro_id}:${distro_codename}";\n'
    [[ $1 != all ]] || printf '        "${distro_id}:${distro_codename}-updates";\n'
    printf '        "${distro_id}:${distro_codename}-security";\n'
    printf '        "${distro_id}ESMApps:${distro_codename}-apps-security";\n'
    printf '        "${distro_id}ESM:${distro_codename}-infra-security";\n};\n'
}

# cloudinit_py: subiquity's _cloud_init_files for this install, as a Python
# program run in the target (its PyYAML dumps them as subiquity's does):
# argv USER LOCALE TIMEZONE HOSTNAME OUTDIR CFG_PATHS_JSON.  Writes OUTDIR's
# files, each with the mode subiquity gives it.
cloudinit_py() {
    cat <<'PY'
import datetime, json, os, sys, uuid, yaml
user, locale, tz, host, out, extra = sys.argv[1:7]
config = {"growpart": {"mode": "off"}, "resize_rootfs": False, "preserve_hostname": True,
          "users": [{"name": user, "lock_passwd": False}], "locale": locale, "timezone": tz,
          "write_files": [{"path": "/etc/cloud/cloud-init.disabled", "defer": True,
                           "content": "Disabled by Ubuntu live installer after first boot.\n"
                                      "To re-enable cloud-init on this image run:\n"
                                      "  sudo cloud-init clean --machine-id\n"}]}
userdata = "#cloud-config\n" + yaml.dump(config)
ds = yaml.dump({"datasource_list": ["None"],
                "datasource": {"None": {"userdata_raw": userdata, "metadata": {"instance-id": str(uuid.uuid4())}}}},
               default_flow_style=None)
files = [("etc/cloud/cloud.cfg.d/20-disable-cc-dpkg-grub.cfg", yaml.dump({"grub_dpkg": {"enabled": False}}), 0o644),
         ("etc/cloud/cloud.cfg.d/99-installer.cfg", ds, 0o600),
         ("etc/cloud/ds-identify.cfg", "policy: enabled\n", 0o644)]
cfg_files = ["/" + p for p, _, _ in files] + json.loads(extra) + ["/etc/cloud/cloud-init.disabled"]
files += [("etc/hostname", host + "\n", 0o644),
          ("etc/hosts", None, 0o644)]
now = datetime.datetime.now(datetime.timezone.utc).replace(tzinfo=None)
clean = ("#!/usr/bin/env python3\n# Remove live-installer config artifacts when running: sudo cloud-init clean\n"
         f"# Autogenerated by Subiquity: {now} UTC\n\n\nimport os\n\nfor cfg_file in {json.dumps(sorted(cfg_files))}:\n"
         "    try:\n        os.remove(cfg_file)\n    except FileNotFoundError:\n        pass\n")
files.append(("etc/cloud/clean.d/99-installer", clean, 0o755))
for path, content, mode in files:
    if content is None:
        continue
    p = os.path.join(out, path)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "w") as f:
        f.write(content)
    os.chmod(p, mode)
PY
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
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot losetup cryptsetup vgchange pvs vgs find realpath cmp od dd getent stat; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true
# The installer's online path (apt from the archive, unattended-upgrades):
# the stick's wired network.
getent hosts archive.ubuntu.com >/dev/null || die "archive.ubuntu.com doesn't resolve: this replays the installer with the network up"
bits=$(cat /sys/firmware/efi/fw_platform_size 2>/dev/null || echo 64)
[[ $bits == 64 ]] || die "the firmware is ${bits}-bit: the installer would install grub-efi-ia32"

step "checking $(basename "$ISO")"
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256 (xubuntu-26.04.1-desktop-amd64.iso)"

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
ESP=$(part 1) BOOTP=$(part 2) ROOTP=$(part 3)
# Names the install takes: a VG called ubuntu-vg elsewhere would make
# subiquity call this one ubuntu-vg-1, and dm_crypt-0 must be free.
# lsblk names the disk, its partitions and their holders, most of them no
# PV: pvs exits 5 and xargs 123 for those, which must not decide (pipefail).
on_disk_vgs() { lsblk -lnpo NAME "$DISK" | { xargs -r pvs --noheadings -o vg_name 2>/dev/null || true; } | awk 'NF { print $1 }' | sort -u; }
all_vgs=$(vgs --noheadings -o vg_name 2>/dev/null | awk 'NF { print $1 }' || true)
disk_vgs=$(on_disk_vgs)
if grep -qxF "$VG" <<<"$all_vgs" && ! grep -qxF "$VG" <<<"$disk_vgs"; then
    die "another disk has a VG $VG: the installer would name this one $VG-1"
fi
[[ ! -e /dev/mapper/$DM_NAME ]] || [[ $(holder "/dev/mapper/$DM_NAME") == "$DISK" ]] || die "/dev/mapper/$DM_NAME is open on another disk"
DISK_BYTES=$(blockdev --getsize64 "$DISK")
(( DISK_BYTES >= 25 * 1024 * MIB )) || die "$DISK is $((DISK_BYTES / MIB)) MiB: this replay wants 25 GiB or more"
LSS=$(blockdev --getss "$DISK")
(( MIB % LSS == 0 )) || die "$DISK's $LSS-byte sectors don't divide 1 MiB (curtin refuses too)"
layout=$(layout_bytes "$DISK_BYTES")
read -r -a LAYOUT <<<"$layout"
VG_BYTES=$(vg_bytes "${LAYOUT[5]}")
LV_BYTES=$(lv_bytes "$SIZING" "$VG_BYTES")

# --- The live system: the ISO's three squashfs layers under a tmpfs, chrooted into ------
# casper stacks minimal, minimal.standard and minimal.standard.live (no
# filesystem.squashfs); the live session is all three.  The installation
# source (install-sources.yaml's default, xubuntu-desktop) is
# minimal.standard.squashfs, which curtin stacks on minimal.squashfs (extract
# _get_image_stack): the first two.  $W is a private tmpfs: nothing mounted
# below it reaches other mount namespaces.  The target is mounted inside the
# live root, at the installer's /target, so the live tools see it.
MAP="" VG_UP="" LVDEV=""
# vg_down: the VG deactivated, with the live system's lvm while the live
# root is up (the rescue's lvm may keep a devices file that doesn't list it),
# else the rescue's, else by its mapping.
vg_down() {
    if findmnt -rn "$L" >/dev/null 2>&1 && live vgchange -an "$VG" >/dev/null 2>&1; then return 0; fi
    vgchange -an "$VG" >/dev/null 2>&1 && return 0
    [[ -n $LVDEV && -e $LVDEV ]] && command -v dmsetup >/dev/null && dmsetup remove "$LVDEV"
}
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
    if [[ -n $VG_UP ]]; then vg_down; fi
    if [[ -n $MAP && -e /dev/mapper/$MAP ]]; then cryptsetup close "$MAP"; fi
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "xubuntu-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-xubuntu "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,minimal,standard,livelayer,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
C=$W/iso/casper
[[ -f $C/minimal.squashfs && -f $C/minimal.standard.squashfs && -f $C/minimal.standard.live.squashfs && -f $W/iso/.disk/info ]] ||
    die "$ISO has no casper/minimal{,.standard,.standard.live}.squashfs or .disk/info"
[[ $(cat "$W/iso/.disk/info") == "$ISO_INFO" ]] || die "the ISO's .disk/info isn't \"$ISO_INFO\""
# install-sources.yaml: the default source is xubuntu-desktop, minimal.standard.squashfs.
awk '/^- default: true/ { d = 1; next } /^- / { d = 0 } d && /^  id: xubuntu-desktop$/ { i = 1 } d && /^  path: minimal\.standard\.squashfs$/ { p = 1 }
     END { exit !(i && p) }' "$C/install-sources.yaml" || die "install-sources.yaml's default isn't xubuntu-desktop on minimal.standard.squashfs"
mount -t squashfs -o loop,ro "$C/minimal.squashfs" "$W/minimal"
mount -t squashfs -o loop,ro "$C/minimal.standard.squashfs" "$W/standard"
mount -t squashfs -o loop,ro "$C/minimal.standard.live.squashfs" "$W/livelayer"
L=$W/live
mount -t overlay overlay -o "lowerdir=$W/livelayer:$W/standard:$W/minimal,upperdir=$W/upper,workdir=$W/work" "$L"
grep -qx 'VERSION="26.04.1 LTS (Resolute Raccoon)"' "$L/usr/lib/os-release" || die "the ISO's live root isn't Ubuntu 26.04.1"
grep -qx 'flavor: xubuntu' "$L/usr/share/desktop-provision/whitelabel.yaml" 2>/dev/null || die "the live root's desktop-provision whitelabel isn't Xubuntu's"
[[ -f $L/var/lib/snapd/seed/snaps/ubuntu-desktop-bootstrap_589.snap ]] || die "the live root's installer isn't ubuntu-desktop-bootstrap revision 589"
# shellcheck disable=SC1091  # the ISO's
echo "image: $(. "$L/usr/lib/os-release" && echo "$PRETTY_NAME"), $(cat "$W/iso/.disk/info")"
# The kernel the live session runs (casper/vmlinuz): the installer's apt and
# unattended-upgrades see it as the booted kernel.
LIVE_KREL=$(bzimage_release "$C/vmlinuz") || die "the ISO's casper/vmlinuz isn't a bzImage"
echo "live kernel: $LIVE_KREL (this system runs $(uname -r))"
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
mkdir -p "$L/run/lock/lvm" "$L/run/lvm" "$L/run/cryptsetup"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
mkdir -p "$L/cdrom"; mount --bind "$W/iso" "$L/cdrom"
live() { chroot "$L" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
for t in sfdisk mkfs.vfat mkfs.ext4 cryptsetup vgcreate lvcreate rsync chattr truncate fallocate mkswap systemd-id128; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done
# The source: minimal.standard over minimal, read-only (no whiteout or
# overlay xattr shows through an overlay mount).
mkdir -p "$L/source"
mount -t overlay overlay -o "lowerdir=$W/standard:$W/minimal" "$L/source"

# --- partitioning (curtin block-meta v2) --------------------------------------------------
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
for vg in $(on_disk_vgs); do vgchange -an "$vg" >/dev/null || die "couldn't deactivate the VG $vg on $DISK"; done
for m in $(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 == "crypt" { print $1 }'); do cryptsetup close "$m"; done
for n in $(lsblk -lnpo NAME "$DISK"); do swapoff "$n" 2>/dev/null || true; done
lsblk -lnpo NAME "$DISK" | sort -r | xargs wipefs -aq
# Zero the first 4 MiB and the last 1 MiB (old GPT backup header, signatures).
sectors=$(blockdev --getsz "$DISK")
dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none
blockdev --rereadpt "$DISK" 2>/dev/null || true
udevadm settle

step "partitioning: ESP $((LAYOUT[1] / MIB)) MiB at 1 MiB, /boot $((LAYOUT[3] / MIB)) MiB, LUKS the rest ($((LAYOUT[5] / MIB)) MiB)"
layout_sfdisk "$LSS" "$DISK_BYTES" | live sfdisk --no-reread --no-tell-kernel "$DISK" >/dev/null
blockdev --rereadpt "$DISK" 2>/dev/null || partx -u "$DISK" 2>/dev/null || true
udevadm settle
for _ in $(seq 20); do [[ -b $ESP && -b $BOOTP && -b $ROOTP ]] && break; sleep 1; udevadm settle; done
[[ -b $ESP && -b $BOOTP && -b $ROOTP ]] || die "no $ESP, $BOOTP and $ROOTP after partitioning"
[[ $(blockdev --getsize64 "$ROOTP") == "${LAYOUT[5]}" ]] || die "$ROOTP isn't ${LAYOUT[5]} bytes"
# The new partitions' wipe: superblock.
for p in "$ESP" "$BOOTP" "$ROOTP"; do dd if=/dev/zero of="$p" bs=1M count=1 conv=fsync status=none; done

step "file systems, LUKS and LVM, with the live system's tools (curtin's commands)"
# shellcheck disable=SC2046
live mkfs.vfat $(mkfs_args fat32 "$LSS") "$ESP" >/dev/null
# shellcheck disable=SC2046
live mkfs.ext4 $(mkfs_args ext4 "$LSS") -U "$(live cat /proc/sys/kernel/random/uuid)" "$BOOTP" >/dev/null 2>&1
# dm_crypt_handler: luksFormat with the key file and nothing else, then open
# --type luks; the key comes on stdin here instead of a temp file.
live cryptsetup --batch-mode luksFormat --key-file=- "$ROOTP" <"$KEY"
LUKS_UUID=$(live cryptsetup luksUUID "$ROOTP")
[[ $LUKS_UUID =~ ^[0-9a-f-]{36}$ ]] || die "$ROOTP's LUKS UUID is \"$LUKS_UUID\""
live cryptsetup open --type luks "$ROOTP" "$DM_NAME" --key-file=- <"$KEY"
MAP=$DM_NAME
live cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID):|^\s+(cipher|PBKDF|Hash|Key):' | sort -u || true
udevadm settle
live vgcreate --force --zero=y --yes "$VG" "/dev/mapper/$DM_NAME" >/dev/null
VG_UP=1
live lvcreate "$VG" --name "$LV" --zero=y --wipesignatures=y --yes --size "${LV_BYTES}B" >/dev/null
udevadm settle
LVDEV=/dev/mapper/${VG//-/--}-${LV//-/--}
[[ -b $LVDEV ]] || die "no $LVDEV after lvcreate"
[[ $(blockdev --getsize64 "$LVDEV") == "$LV_BYTES" ]] || die "$LVDEV isn't $LV_BYTES bytes"
# (curtin names it /dev/ubuntu-vg/ubuntu-lv: the same device.)
# shellcheck disable=SC2046
live mkfs.ext4 $(mkfs_args ext4 "$LSS") -U "$(live cat /proc/sys/kernel/random/uuid)" "$LVDEV" >/dev/null 2>&1
udevadm settle
# fstab's specs, as curtin's get_volume_spec picks them from udev's links;
# where the rescue's udev rules make no such link, the name it would have.
links() { udevadm info --query=property --name="$1" | sed -n 's/^DEVLINKS=//p'; }
# shellcheck disable=SC2046
ROOT_SPEC=$(volume_spec lvm $(links "$LVDEV")) ||
    ROOT_SPEC=/dev/disk/by-id/dm-uuid-$(cat "/sys/class/block/$(basename "$(realpath "$LVDEV")")/dm/uuid")
[[ $ROOT_SPEC == /dev/disk/by-id/dm-uuid-LVM-* ]] || die "$LVDEV's spec is $ROOT_SPEC"
# shellcheck disable=SC2046
BOOT_SPEC=$(volume_spec part $(links "$BOOTP")) || BOOT_SPEC=/dev/disk/by-uuid/$(blkid -s UUID -o value "$BOOTP")
# shellcheck disable=SC2046
ESP_SPEC=$(volume_spec part $(links "$ESP")) || ESP_SPEC=/dev/disk/by-uuid/$(blkid -s UUID -o value "$ESP")
[[ $BOOT_SPEC != */ && $ESP_SPEC != */ ]] || die "no UUID for $BOOTP or $ESP"

T=$L/target TL=/target
step "mounting the target at $TL"
mkdir -p "$T"; mount "$LVDEV" "$T"
mkdir -p "$T/boot"; mount "$BOOTP" "$T/boot"
mkdir -p "$T/boot/efi"; mount "$ESP" "$T/boot/efi"

# --- extract ----------------------------------------------------------------------------
step "extract: rsync of minimal.standard over minimal to /"
t0=$(date +%s)
live sh -c 'cd "$1" && rsync -aXHAS --one-file-system "$2"/ .' sh "$TL" /source
echo "copy took $(( $(date +%s) - t0 )) s, $(du -sh -x "$T" | cut -f1) in /"
umount "$L/source"
# Files written below from outside the target: none may be a link out of it
# (an absolute link would land on the stick's own file).
for f in etc/fstab etc/crypttab etc/hostname etc/hosts etc/machine-id etc/default/grub etc/default/keyboard \
    etc/netplan/00-installer-config.yaml etc/cloud/cloud.cfg.d/00-subiquity-disable-cloudinit-networking.cfg \
    etc/apt/sources.list etc/apt/sources.list.d/original.list usr/sbin/policy-rc.d root/tester-password \
    etc/default/grub.d/zz-bko-build-no-os-prober.cfg etc/cloud/cloud.cfg.d/90-backshot1.cfg swap.img; do
    [[ ! -L $T/$f || $(readlink "$T/$f") != /* ]] || die "the image's /$f is a link to $(readlink "$T/$f")"
done
# The installer's chroot (curtin's ChrootableTarget): /dev, /proc, /run and
# /sys with efivars; /run here a tmpfs of its own with the rescue's udev
# database and its resolver.  /dev is bound as curtin binds it (`mount
# --bind`, not recursive), so there is no /dev/pts in the target and apt
# says "E: Can not write log (Is /dev/pts mounted?)", as it does under curtin.
mount --bind /dev "$T/dev"
mount -t proc proc "$T/proc"
mount -t tmpfs tmpfs "$T/run"
mkdir -p "$T/run/systemd/resolve"; cp -L /etc/resolv.conf "$T/run/systemd/resolve/stub-resolv.conf"
cp -L /etc/resolv.conf "$T/run/systemd/resolve/resolv.conf"
if [[ -d /run/udev ]]; then mkdir -p "$T/run/udev"; mount --bind /run/udev "$T/run/udev"; fi
mount -t sysfs sysfs "$T/sys"
mount -t efivarfs efivarfs "$T/sys/firmware/efi/efivars"
# apt (and unattended-upgrades, through python-apt) keeps the booted
# kernel's packages from auto-removal, and "booted" is uname -r: here the
# rescue's kernel, in the installer the live one.  So every apt in the target
# reads, through APT_CONFIG, the protection apt itself would add for the live
# kernel (the file is in the target's /run, a tmpfs: nothing on the disk).
# Without it the installer's unattended-upgrades run removes the image's
# kernel packages that curtin's purge leaves (below), which the installer's
# does not.
APT_LIVE_KERNEL=/run/bko-live-kernel.conf
: >"$T$APT_LIVE_KERNEL"
in_root() { chroot "$T" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root LANG=C.UTF-8 DEBIAN_FRONTEND=noninteractive APT_CONFIG="$APT_LIVE_KERNEL" "$@"; }
kpats=()
while read -r p; do [[ -z $p ]] || kpats+=("$p"); done < <(in_root apt-config dump --format '%v%n' APT::VersionedKernelPackages)
((${#kpats[@]})) || die "the target's apt has no APT::VersionedKernelPackages"
booted_kernel_conf "$LIVE_KREL" "${kpats[@]}" >"$T$APT_LIVE_KERNEL"
echo "apt in the target keeps $LIVE_KREL's packages as the booted kernel's (APT_CONFIG=$APT_LIVE_KERNEL)"
APT_OPTS=(--quiet --assume-yes --option=Dpkg::options::=--force-unsafe-io --option=Dpkg::Options::=--force-confold)
# curtin's apt_install: the download first, then the install from the cache.
apt_install() {
    in_root apt-get "${APT_OPTS[@]}" install --download-only "$@" >/dev/null
    in_root apt-get "${APT_OPTS[@]}" install "$@" >/dev/null
}
kernels() { in_root dpkg-query --show --showformat='${Package}/${db:Status-Abbrev}/${Provides}\n' | linux_images; }
installed() { [[ $(in_root dpkg-query -W -f '${db:Status-Status}' "$1" 2>/dev/null) == installed ]]; }
in_root sh -c 'command -v dracut' >/dev/null || die "the installed system has no dracut (Xubuntu 26.04's initramfs generator)"
! installed initramfs-tools || die "the source has initramfs-tools"
in_root python3 -c 'import yaml' 2>/dev/null || die "the target has no python3-yaml (cloud-init's)"
# curtin's write_files (the machine's identity, the keyboard model, the
# network model): the live session's /etc/machine-id (a fresh one here),
# 0444.
printf '%s\n' "$(live systemd-id128 new)" >"$T/etc/machine-id"
chmod 444 "$T/etc/machine-id"
keyboard_text "$KEYMAP" "" "" >"$T/etc/default/keyboard"
chmod 644 "$T/etc/default/keyboard"
eth=no wifi=no
for n in /sys/class/net/*; do
    [[ -e $n/device ]] || continue
    if [[ -d $n/wireless || -e $n/phy80211 ]]; then wifi=yes; else eth=yes; fi
done
install -d -m 755 "$T/etc/netplan" "$T/etc/cloud/cloud.cfg.d"
(umask 077; netplan_text "$eth" "$wifi" >"$T/etc/netplan/00-installer-config.yaml")
chmod 600 "$T/etc/netplan/00-installer-config.yaml"
(umask 077; printf 'network: {config: disabled}\n' >"$T/etc/cloud/cloud.cfg.d/00-subiquity-disable-cloudinit-networking.cfg")
chmod 600 "$T/etc/cloud/cloud.cfg.d/00-subiquity-disable-cloudinit-networking.cfg"

# --- apt for the install (subiquity's AptConfigurer, the network up) -----------------------
# The pool on the ISO is the image's cdrom.sources; sources.list moves aside
# as sources.list.d/original.list; the lists are fetched anew.  No os-prober
# while building (update-grub, here and in the postinsts, would list the
# stick and the backup drive): a grub.d drop-in, gone again below.  No
# daemon starts (curtin's policy-rc.d).
step "apt: the ISO's pool and the archive"
[[ -s $T/etc/apt/sources.list.d/cdrom.sources && -s $T/etc/apt/sources.list.d/ubuntu.sources ]] ||
    die "the image has no sources.list.d/cdrom.sources or ubuntu.sources"
mkdir -p "$T/cdrom"; mount --bind "$W/iso" "$T/cdrom"
had_sources_list=no
if [[ -e $T/etc/apt/sources.list ]]; then
    had_sources_list=yes
    cp -a "$T/etc/apt/sources.list" "$W/sources.list.image"
    mv "$T/etc/apt/sources.list" "$T/etc/apt/sources.list.d/original.list"
fi
no_prober=$T/etc/default/grub.d/zz-bko-build-no-os-prober.cfg
mkdir -p "$T/etc/default/grub.d"
echo 'GRUB_DISABLE_OS_PROBER=true' >"$no_prober"
had_policy=no; [[ ! -e $T/usr/sbin/policy-rc.d ]] || had_policy=yes
[[ $had_policy == yes ]] || printf '#!/bin/sh\n# see invoke-rc.d for exit codes. 101 is "do not run"\nwhile true; do\n   case "$1" in\n      -*) shift;;\n      makedev|x11-common) exit 0;;\n      *) exit 101;;\n   esac\ndone\n' >"$T/usr/sbin/policy-rc.d"
chmod 755 "$T/usr/sbin/policy-rc.d"
# curtin's apt-config (handle_apt; subiquity's mirror model has
# preserve_sources_list false) also writes apply_preserve_sources_list's
# guard, cloud-init being in the target: without it cloud-init's first boot
# (apt_configure) would rewrite ubuntu.sources.
printf 'apt:\n  preserve_sources_list: true\n' >"$T/etc/cloud/cloud.cfg.d/curtin-preserve-sources.cfg"
chmod 644 "$T/etc/cloud/cloud.cfg.d/curtin-preserve-sources.cfg"
rm -rf "$T/var/lib/apt/lists"
mkdir -p "$T/var/lib/apt/lists/partial"
in_root apt-get update >/dev/null

# --- subiquity's setup_target and OEM step, before curthooks ---------------------------------
# The keyboard controller's setup_target: curtin in-target -- setupcon
# --save-only (the console keymap cache from /etc/default/keyboard).
step "setupcon --save-only; the OEM metapackages ubuntu-drivers list-oem names"
in_root setupcon --save-only || die "setupcon --save-only failed in the target (the installer would stop too)"
# pre_curthooks_oem_configuration (OEM listing is on for the desktop
# variant): ubuntu-drivers list-oem in the target, one package a line.  The
# installer would install each (and its own apt source) and, for one that
# wants the OEM kernel, linux-oem-26.04 in place of linux-generic.  This
# replay doesn't: such a machine is refused.
oem=""
if in_root sh -c 'command -v ubuntu-drivers' >/dev/null; then
    oem=$(in_root ubuntu-drivers list-oem) || die "ubuntu-drivers list-oem failed in the target (the installer would stop too)"
    oem=$(awk '{ sub(/^[[:space:]]+/, ""); sub(/[[:space:]]+$/, "") } NF' <<<"$oem")
fi
[[ -z $oem ]] || die "this machine takes OEM metapackages ($(paste -sd ' ' - <<<"$oem")): the installer would install them (and maybe linux-oem-26.04); this replay doesn't"
echo "OEM metapackages: none"

# --- curthooks ----------------------------------------------------------------------------
step "curthooks: update-initramfs diverted, the packages the storage and UEFI need, the kernel"
UPD=/usr/sbin/update-initramfs
if [[ -e $T$UPD ]]; then
    in_root dpkg-divert --add --rename --divert "$UPD.curtin-disabled" "$UPD" >/dev/null
    printf '#!/bin/true\n# diverted by curtin' >"$T$UPD"
    chmod 755 "$T$UPD"
fi
need=()
for p in cryptsetup lvm2 e2fsprogs efibootmgr grub-efi-amd64 grub-efi-amd64-signed shim-signed; do
    installed "$p" || need+=("$p")
done
echo "installing ${need[*]:-nothing}"
[[ ${#need[@]} -eq 0 ]] || apt_install "${need[@]}"
for p in cryptsetup lvm2 grub-efi-amd64 grub-efi-amd64-signed shim-signed; do
    installed "$p" || die "$p isn't installed"
done
# install_kernel in ensure_one_kernel (subiquity's kernel model: package
# linux-generic, remove "existing"): linux-generic (the image has 7.0.0-30;
# the archive may have newer), and if that brought a new kernel, every kernel
# there was before purged (none when there was none) by distro.purge_packages:
# run_apt_command("autopurge", assume_downloaded=True), i.e. no apt-get
# update, eatmydata when the target has it, the same options, nothing else.
# apt then purges linux-image-7.0.0-30-generic but installs
# linux-image-unsigned-7.0.0-30-generic in its place, the other half of
# linux-main-modules-zfs-7.0.0-30-generic's "Depends: linux-image-... |
# linux-image-unsigned-..." (dpkg's "removing anyway" warning comes first):
# the old kernel stays, unsigned, with its modules, zfs, headers and tools,
# under the installer as here (docs/design/xubuntu.md).
before=$(kernels)
apt_install linux-generic
after=$(kernels)
if [[ -n $before && -n $(comm -13 <(sort <<<"$before") <(sort <<<"$after")) ]]; then
    echo "linux-generic brought $(comm -13 <(sort <<<"$before") <(sort <<<"$after") | paste -sd ' ' -); purging $(paste -sd ' ' - <<<"$before")"
    emd=()
    if in_root sh -c 'command -v eatmydata' >/dev/null; then emd=(eatmydata); fi
    # shellcheck disable=SC2086
    in_root "${emd[@]}" apt-get "${APT_OPTS[@]}" autopurge $before
    for k in $before; do
        r=${k#linux-image-}
        r=${r#unsigned-}
        echo "left of $r:"
        in_root dpkg-query -W -f '${db:Status-Abbrev} ${Package} ${Version}\n' "linux-*-$r" "linux-*-${r%-*}" 2>/dev/null | sed 's/^/    /' || true
    done
fi

step "the swap file, fstab, crypttab"
mem=$(( $(awk '$1 == "MemTotal:" { print $2 }' /proc/meminfo) * 1024 ))
avail=$(( $(stat -f -c '%a' "$T") * $(stat -f -c '%S' "$T") ))
SWAP_MIB=$(( $(swap_bytes "$mem" "$avail") / MIB ))
if (( SWAP_MIB > 0 )); then
    live sh -c 'rm -f "$1" && umask 0066 && truncate -s 0 "$1" && { chattr +C "$1" 2>/dev/null || true; } && fallocate -l "${2}M" "$1" && mkswap "$1" >/dev/null || { r=$?; rm -f "$1"; exit $r; }' \
        setup_swap "$TL$SWAP_FILE" "$SWAP_MIB"
fi
echo "swap file: $SWAP_MIB MiB ($((mem / MIB)) MiB of RAM, $((avail / MIB)) MiB free on /)"
fstab_text "$ROOT_SPEC" "/dev/$VG/$LV" "$BOOT_SPEC" "$BOOTP" "$ESP_SPEC" "$ESP" "$SWAP_MIB" >"$T/etc/fstab"
chmod 644 "$T/etc/fstab"
crypttab_text "$DM_NAME" "$LUKS_UUID" >"$T/etc/crypttab"
chmod 644 "$T/etc/crypttab"
sed 's/^/    /' "$T/etc/fstab" | grep -v '^    #'
sed 's/^/    /' "$T/etc/crypttab"

step "final kernel configuration: update-initramfs back, dpkg-reconfigure of each kernel (dracut)"
if [[ $(in_root dpkg-divert --list "$UPD") == *curtin-disabled* ]]; then
    rm -f "$T$UPD"
    in_root dpkg-divert --rename --remove "$UPD" >/dev/null
fi
for k in $(kernels); do
    in_root env FK_FORCE=yes FK_FORCE_CONTAINER=yes dpkg-reconfigure --frontend=noninteractive "$k"
done
for d in "$T"/usr/lib/modules/*/; do
    kver=$(basename "$d")
    [[ -s $T/boot/vmlinuz-$kver ]] || continue
    i=/boot/initrd.img-$kver
    [[ -s $T$i ]] || die "no $i"
    tab=$(in_root lsinitrd -f etc/crypttab "$i")
    grep -qE "^${DM_NAME}[[:space:]]+(UUID=|/dev/disk/by-uuid/)${LUKS_UUID}[[:space:]]+none[[:space:]]+luks" <<<"$tab" ||
        die "$i's etc/crypttab has no $DM_NAME line (not host-only?): it couldn't unlock the root"
    mods=$(in_root lsinitrd -m "$i")
    grep -qx systemd <<<"$mods" || die "$i has no systemd (dracut's systemd module)"
    grep -qx lvm <<<"$mods" || die "$i has no lvm module"
    echo "    $i: host-only, systemd, crypttab's $DM_NAME, lvm"
done

step "the boot loader (curtin install_grub: grub-multi-install)"
grub_args=$(carryover_params "BOOT_IMAGE=$(awk '$1 == "linux" { $1 = ""; sub(/^ +/, ""); print; exit }' "$W/iso/boot/grub/grub.cfg")")
grub_default_replace "$T/etc/default/grub" "$grub_args" >"$W/grub.default"
cat "$W/grub.default" >"$T/etc/default/grub"
chmod 644 "$T/etc/default/grub"
grep -E '^GRUB_CMDLINE_LINUX(_DEFAULT)?=' "$T/etc/default/grub" | sed 's/^/    /'
in_root efibootmgr -v >/dev/null 2>&1 || true
in_root dpkg-reconfigure grub-efi-amd64
in_root update-grub 2>/dev/null
[[ -x $T/usr/lib/grub/grub-multi-install ]] || die "the target has no /usr/lib/grub/grub-multi-install"
in_root /usr/lib/grub/grub-multi-install
in_root efibootmgr -v >/dev/null
efi=$T/boot/efi/EFI
[[ -s $efi/$EFI_ID/shimx64.efi && -s $efi/$EFI_ID/grubx64.efi ]] || die "grub-multi-install put no EFI/$EFI_ID/shimx64.efi and grubx64.efi on the ESP"
partuuid=$(blkid -s PARTUUID -o value "$ESP")
nvram=$(in_root efibootmgr -v)
grep -iF "\\EFI\\$EFI_ID\\shimx64.efi" <<<"$nvram" | grep -qi "$partuuid" ||
    die "no NVRAM entry for EFI/$EFI_ID/shimx64.efi on $ESP ($partuuid)"
grep -q '^[[:space:]]*linux[[:space:]]' "$T/boot/grub/grub.cfg" || die "/boot/grub/grub.cfg boots no kernel"
# copy_cdrom: the media's info into the logs.
install -d "$T/var/log/installer" "$T/var/lib"
cp "$W/iso/.disk/info" "$T/var/log/installer/media-info"
[[ ! -e $W/iso/.disk/ubuntu_dist_channel ]] || cp "$W/iso/.disk/ubuntu_dist_channel" "$T/var/lib/ubuntu_dist_channel"

# --- postinstall ----------------------------------------------------------------------------
step "postinstall: the user $USERNAME, the language packs, cloud-init, unattended-upgrades, apt put back"
groups=$(in_root getent group | cut -d: -f1 | installer_groups)
in_root useradd "$USERNAME" --comment "$USERNAME" --shell /bin/bash --groups "$groups" --create-home
umask 077
pw=$(head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20)
printf '%s\n' "$pw" >"$T/root/tester-password"
umask 022
chmod 600 "$T/root/tester-password"
# subiquity hashes it (SHA-512, 5000 rounds) and feeds chpasswd --encrypted.
hash=$(printf '%s' "$pw" | in_root openssl passwd -6 -stdin)
unset pw
[[ $hash == '$6$'* ]] || die "openssl made no SHA-512 hash"
printf '%s:%s\n' "$USERNAME" "$hash" | in_root chpasswd --encrypted
unset hash
# The locale model's packages (target_packages): check-language-support's
# list for the locale up to its ".", country kept ("en_US", not "en", which
# would add every English country's packages).
langpkgs=$(in_root check-language-support -l "${LOCALE%%.*}" || true)
for p in $langpkgs; do apt_install "$p"; done
echo "language packs: ${langpkgs:-none}"
# configure_cloud_init: the first boot's cloud-init (locale, time zone, the
# user unlocked), /etc/hostname and /etc/hosts.
cloudinit_py >"$W/cloudinit.py"
cp "$W/cloudinit.py" "$T/tmp/bko-cloudinit.py"
in_root python3 /tmp/bko-cloudinit.py "$USERNAME" "$LOCALE" "$TZONE" "$HOST" / \
    '["/etc/cloud/cloud.cfg.d/00-subiquity-disable-cloudinit-networking.cfg", "/etc/netplan/00-installer-config.yaml"]'
rm -f "$T/tmp/bko-cloudinit.py"
hosts_text "$HOST" >"$T/etc/hosts"
chmod 644 "$T/etc/hosts" "$T/etc/hostname"
[[ $(cat "$T/etc/hostname") == "$HOST" ]] || die "/etc/hostname isn't $HOST"
# The network is up: unattended-upgrades with the installer's temporary
# configuration (security updates); a failure is logged and passed, as the
# installer does.
uu_conf_text "$UU_POLICY" >"$T/etc/apt/apt.conf.d/zzzz-temp-installer-unattended-upgrade"
in_root unattended-upgrades -v >"$W/uu.log" 2>&1 || echo "unattended-upgrades failed (the installer goes on): $(tail -n 1 "$W/uu.log")"
grep -E '^(Packages that will be upgraded|All upgrades installed|No packages found)' "$W/uu.log" | sed 's/^/    /' || true
rm -f "$T/etc/apt/apt.conf.d/zzzz-temp-installer-unattended-upgrade"
# restore_apt_config: original.list gone, sources.list back, apt-get update
# (the network is up), cdrom.sources removed, /cdrom's rmdir fails while it
# is mounted (a warning: the empty /cdrom stays).
rm -f "$T/etc/apt/sources.list.d/original.list"
if [[ $had_sources_list == yes ]]; then cp -a "$W/sources.list.image" "$T/etc/apt/sources.list"; fi
in_root apt-get update >/dev/null || echo "apt-get update failed"
rm -f "$T/etc/apt/sources.list.d/cdrom.sources"

# --- late commands: postinst.d ------------------------------------------------------------
# 10_configure_auto_login: no autologin chosen, nothing.  10_copy_bluetooth_config
# and 10_copy_network_config copy the live session's Bluetooth pairings and
# NetworkManager connections: the stick's aren't the live session's, so none.
# 10_flash_kernel: update-grub.  10_override_desktop_settings: GNOME dconf
# of a live user "ubuntu" (hard-coded; it exits unless `id ubuntu`), which
# Xubuntu's live session hasn't: casper's FLAVOUR is unset in casper.conf, so
# it names the live user after .disk/info's first word, "xubuntu", and no
# layer's /etc/passwd has an "ubuntu": nothing.
# 50_zfs_cache: no pool.  99_telemetry_done: no telemetry file.
step "late commands: update-grub; the logs"
in_root update-grub 2>/dev/null
! grep -q '^[[:space:]]*menuentry .*(on /dev/' "$T/boot/grub/grub.cfg" ||
    die "/boot/grub/grub.cfg lists another disk's system (os-prober ran)"
# copy_logs_to_target: the live session's /var/log/installer (curtin's
# logs, subiquity's, the journal) doesn't exist here; a note stands in.
inst=$T/var/log/installer
echo "xubuntu-bootstrap.sh (BackOtter) installed this system from the rescue stick" >"$inst/bko-xubuntu-bootstrap"
chown -R 0:0 "$inst"
in_root chgrp adm /var/log/installer
chmod 770 "$inst"

# --- BackShot1's SSH ---------------------------------------------------------------------
step "SSH for BackShot1: openssh-server, root by key only, the fixed host key"
extra=()
for p in openssh-server avahi-daemon; do installed "$p" || extra+=("$p"); done
if [[ ${#extra[@]} -gt 0 ]]; then
    echo "installing ${extra[*]}"
    in_root apt-get -y -q install "${extra[@]}" >/dev/null
fi
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -d -m 755 "$T/etc/ssh/sshd_config.d"
printf '# BackShot1: root by key only (xubuntu-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
    >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_root ssh-keygen -A >/dev/null
# cloud-init's first boot (the installer's 99-installer.cfg) runs its ssh
# module, which deletes every /etc/ssh/ssh_host_*key* unless told not to
# (cc_ssh: ssh_deletekeys, default true): the fixed host key must stay.
printf '%s\n' "# BackShot1 (xubuntu-bootstrap.sh): cloud-init's first boot keeps the fixed host key" 'ssh_deletekeys: false' \
    >"$T/etc/cloud/cloud.cfg.d/90-backshot1.cfg"
chmod 644 "$T/etc/cloud/cloud.cfg.d/90-backshot1.cfg"
in_root systemctl enable ssh >/dev/null 2>&1 || true
in_root systemctl enable avahi-daemon >/dev/null 2>&1 || true

step "tidying the build's own files"
[[ $had_policy == yes ]] || rm -f "$T/usr/sbin/policy-rc.d"
rm -f "$no_prober"
umount "$T/cdrom"
[[ -L $T/etc/resolv.conf && $(readlink "$T/etc/resolv.conf") == ../run/systemd/resolve/stub-resolv.conf ]] ||
    die "/etc/resolv.conf isn't the image's link to ../run/systemd/resolve/stub-resolv.conf"
if ! cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" ||
    ! cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"; then
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
fi
[[ -z $(in_root dpkg-divert --list "$UPD") ]] || die "update-initramfs is still diverted"
# The passphrase in no file of the new system's /etc, /root, /boot or
# /var/log (read by grep from the key file: never a command line).
leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" "$T/var/log" 2>/dev/null || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"
gone=$(in_root dpkg-query -W -f '${db:Status-Status} ${Package}\n' casper initramfs-tools cryptsetup-initramfs ubiquity 2>/dev/null | awk '$1 == "installed"' || true)
[[ -z $gone ]] || die "live-session packages are installed: $gone"

step "facts"
lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL,PARTTYPE "$DISK"
live cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID):|^\s+(cipher|PBKDF|Hash|Key):' | sort -u
live vgs --units b "$VG" 2>/dev/null || true
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS -R "$T" | grep -vE " (proc|sysfs|tmpfs|efivarfs|devtmpfs) " | sed "s|^$T|/|; s|^//|/|"
grep -E '^GRUB_(DISTRIBUTOR|CMDLINE_LINUX_DEFAULT|CMDLINE_LINUX)=' "$T/etc/default/grub"
grep -m 2 -E '^\s*(linux|initrd)\s' "$T/boot/grub/grub.cfg"
find "$T/boot/efi" -type f | sed "s|^$T||" | sort
in_root efibootmgr -v | grep -Ev '^ +(dp|data):' || true
echo "kernels: $(kernels | paste -sd ' ' -)"
echo "default target: $(in_root systemctl get-default 2>&1 || true)"
for u in ssh avahi-daemon NetworkManager lightdm cloud-init-main cloud-init; do echo "$u: $(in_root systemctl is-enabled "$u" 2>&1 || true)"; done
in_root id "$USERNAME"
ls -l "$T$SWAP_FILE" "$T/root/tester-password" "$T/etc/machine-id" 2>&1 || true
ssh-keygen -lf "$T/etc/ssh/ssh_host_ed25519_key.pub" 2>/dev/null || cat "$T/etc/ssh/ssh_host_ed25519_key.pub"
df -h "$T" "$T/boot" "$T/boot/efi"

step "unmounting"
sync
umount -R "$T"
vg_down || die "couldn't deactivate the VG $VG"
VG_UP=""
trap - EXIT
teardown
cryptsetup close "$MAP"
MAP=""
rmdir "$W"
sync
echo BKO-XUBUNTU-INSTALL-OK
