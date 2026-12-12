#!/bin/bash
# Install openKylin 3.0 SP1 on a real machine from another running Linux (the
# BackOtter rescue stick), the way its installer, kylin-os-installer 0.2.2,
# does a full-disk install ("Full install") with "Full disk encryption"
# ticked, for BackShot1 (docs/design/openkylin.md).  The installer itself
# does the work: its driver scripts/z.sh and every prepare, in_chroot and
# after script, run unchanged in the ISO's live root (the squashfs under a
# tmpfs overlay), as its GUI runs them (/bin/bash z.sh in
# /usr/share/kylin-os-installer/scripts).  z.sh runs in a mount namespace of
# its own whose root is the live root (live_pivot: pivot_root, not chroot),
# so that what the kernel shows it is what a live session sees: /proc/swaps
# names the swap LV /dev/dm-N, as genfstab needs.  What the GUI does before
# that is done here: its edits of the preseeded config, /var/log/installer/
# ky-installer.cfg (gui_cfg).  As root, on the rescue:
#
#   openkylin-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL)
#   ISO       openKylin-Desktop-V3.0-SP1-20261110-x86_64.iso (its SHA-256 is
#             pinned here; the vendor publishes only an MD5, which the pinned
#             file matches), on a disk that isn't SERIAL
#   KEYS_DIR  authorized_keys (root's login), ssh_host_ed25519_key{,.pub}
#             (the fixed host key) and disk-passphrase (the LUKS passphrase,
#             printf '%s', no final newline), BackShot1's keys/ on the
#             backup drive; the desktop user bko's password is kept there too,
#             in openkylin-password (made on the first run, 0600)
#   HOSTNAME  the installed system's host name
#
# The ISO's trap: it is made by genisoimage -allow-limited-size -iso-level 3,
# and /casper/filesystem.squashfs (7,475,769,344 bytes) is past ISO 9660's 4
# GiB: its ISO 9660 directory record says 3,180,802,048 (the size less 4
# GiB).  -allow-limited-size also adds UDF 1.02 (NSR02), whose file entry has
# the whole size, and libblkid calls the ISO udf: a plain loop mount shows the
# whole file where the kernel has udf.ko (the rescue, Chopin), the cut one
# where it reads ISO 9660.  So what a mount shows is only logged.  The bytes
# are contiguous from the extent the ISO 9660 record gives (iso_extent reads
# it from the ISO); their length is the squashfs superblock's bytes_used,
# rounded up to 4096 (squash_extent), which must be the pinned size.  The
# first run copies them, checked against the pinned SHA-256 (the one the
# ISO's own SHA256SUMS gives), beside the ISO as <ISO without
# .iso>.filesystem.squashfs (7 GiB more on the drive), and every run checks
# that copy again.  It is the live root here, and it is bound over the ISO's
# file at the live root's /cdrom, so the installer's 16copy-basic-filesystem
# copies a whole squashfs to the target whichever view the kernel gave.
#
# What the installer makes on a UEFI machine (scripts/prepare/10partition-efi,
# autopart-efi.sh, 13mount-target, 16copy-basic-filesystem), sizes in MiB
# from the disk's size (fdisk -s) and MemTotal (layout_mib): GPT; p1 "EFI"
# 512 MiB at 1 MiB, vfat labelled ESP, the esp flag; p2 "boot" 2048 MiB,
# ext4 SYSBOOT (/boot); p3 "SYSROOT" to the end, LUKS2 (cryptsetup's defaults
# but -c sm4-xts-plain64 -h sha256 -s 256, when the kernel has SM4, which
# the live kernel's sm4_generic gives; aes-xts-plain64 -s 512 otherwise: so
# this refuses unless an sm4-xts-plain64 volume works here, sm4_use)
# opened as <disk>3_crypt (nvme0n1p3_crypt), one PV of the VG kylin-vg with
# the LVs root (ext4 SYSROOT, at most 102400), data (ext4 DATA, the rest),
# backup (ext4 KYLIN-BACKUP, disk/9, 16384 to 102400) and swap (SWAP, the
# remainder: about 1.2 x MemTotal).  The installer's virtual-machine layout
# (no backup LV) comes only from the GUI's VM test (data/os-prober's
# systemd-detect-virt), which this doesn't run: the layout is always the
# bare-metal one.  crypttab "<disk>3_crypt PARTUUID=<p3> none luks".  The
# root LV holds the ostree sysroot: the ISO's commit, deployed twice
# (openkylin, pinned .0 and current .1), kylin's overlay dirs ostree/pkgs/
# ovl-<deployment>, /var; data holds /home and /root (bound by fstab).  GRUB
# by grub-install (grub-efi-amd64 from the ISO's pool, no shim),
# initramfs-tools with MODULES=dep.  The user bko, language en_US, time zone
# Europe/Paris, no automatic login, no factory backup.
#
# This run's own jobs join the installer's (they are copied with its scripts
# into the installed system's /usr/share/kylin-os-installer and /var/tmp/k-i,
# as the installer copies its own; none holds a secret):
#   prepare/11zz-bko-scrub      deletes encryptyPWD from the config (both
#                               copies, in the live root's tmpfs) right after
#                               10partition-efi used it, so the passphrase
#                               never reaches the target: the installer copies
#                               its whole config to the target's /tmp (=
#                               /var/tmp) and never deletes it there
#   prepare/20zz-bko-udev       binds the live root's /run/udev (the rescue's
#                               udev database) on the new root's, which
#                               20setup-chroot's mount --bind /run leaves
#                               out: a live session's /run/udev is a
#                               directory of its /run, so lsblk there reads
#                               the UUIDs genfstab -U and 27generate-fstab
#                               write (without it every fstab source is a
#                               device path and /data's UUID= is empty)
#   in_chroot/22zz-bko-scrub    deletes the user's password from that copy
#                               after 21setup-user (its bytes were written
#                               to the root LV, inside LUKS, by the copy)
#   in_chroot/98zz-bko-backshot1  BackShot1's additions, in the installer's
#                               chroot of the new system with its overlays
#                               mounted (as 18setup-bootloader installs
#                               grub-efi): openssh-server from openKylin's
#                               archive (the sources the installed system
#                               gets from .kylin-post-actions; lists and debs
#                               in /run, not kept), root's authorized_keys,
#                               the fixed host key, PermitRootLogin
#                               prohibit-password, ssh and avahi-daemon
#                               enabled.  Needs the network.
#
# The rescue's own swaps (its zram0) are off while z.sh runs and on again as
# soon as it returns (host_swaps_off, host_swaps_back): a live session has no
# swap of its own (no zram generator in the squashfs; casper's 13swap takes
# only swap partitions of /dev/[hsv]d*), so genfstab, which writes every swap
# in /proc/swaps, must see only the target's.  A unit's swap (zram0's
# dev-zram0.swap) is masked for the time (systemctl mask --runtime), as the
# rescue's systemd started it again during rehearsal eight's z.sh; the mask
# goes when it comes back on (and with a reboot, should the script be killed).
# It goes off by swapoff, then its setup service (BindsTo= it) is stopped,
# whose reset of zram0 thus comes after the swapoff; it comes back by
# systemctl start, as at boot, with zram0 reset first if that reset didn't
# take (rehearsal nine).
#
# The installer's own side effects on the machine that runs it (in its
# scripts): swapoff -a (00umount; the rescue's are off already), dmsetup remove
# of every device-mapper device (z.sh do_os_prober; refused below unless there
# is none), hwclock -w (00setup-timezone), grub-install's NVRAM entry, and
# os-prober in update-grub (it may list the stick's system in grub.cfg).  The
# passphrase goes to cryptsetup by the installer's echo, a bash builtin: it
# is on no command line.  The rescue's /proc/cmdline must have none of the
# words the installer's scripts take as its modes (cmdline_ok).
#
# On a kernel with /proc/sys/crypto/af_alg_restrict (7.3 and later; the
# rescue's), this sets it to 0 for two spans only, the live root's sm4_use
# and z.sh's run (its luksFormat and luksOpen of p3), and puts the value it
# read at the start back right after each, and from the EXIT trap on every
# failure (af_alg_relax, af_alg_restore): the live root's cryptsetup 2.8.4
# can encrypt an sm4-xts keyslot only by AF_ALG xts(sm4), which 7.3's
# allowlist refuses.  The user's decision, 2026-12-12.  Only a SIGKILL (no
# trap runs) could leave it at 0; a restore that fails is said loudly, with
# the command that puts it back, and fails the run.
#
# Prints BKO-OPENKYLIN-INSTALL-OK.  Exits 3 after it if the rescue's own
# swaps didn't come back as they were (the install is good; said with "!!!").

set -euo pipefail

ISO_NAME=openKylin-Desktop-V3.0-SP1-20261110-x86_64.iso
ISO_SHA256=637d7ea4755b8aaa9315ed6f0e1423e5635f3834971f1dc27c6d4e6b0e6015f0
ISO_BYTES=7640821760
# /casper/filesystem.squashfs: its true size (its superblock's bytes_used,
# rounded up to 4096) and its SHA-256 (the ISO's SHA256SUMS).  Where it
# starts (2048-byte block 22424) is read from the ISO (iso_extent).
SQUASH_PATH=/casper/filesystem.squashfs
SQUASH_BYTES=7475769344
SQUASH_SHA256=b4fef625579eb5e4334c977926f49b7e545629907fb9cef0675680e57f986b8a
OS=openkylin
SCRIPTS=/usr/share/kylin-os-installer/scripts
# The ISO's "Install openKylin" entry (/boot/grub/grub.cfg), as GRUB hands it
# to the kernel: the live root's /proc/cmdline.
LIVE_CMDLINE="BOOT_IMAGE=/casper/vmlinuz boot=casper only-ubiquity locale=zh_CN quiet splash ignore_uuid"
# casper's live user: .disk/info's first word, lower case, uid 1000
# (00umount runs sudo -u "$(id -un 1000)").
LIVE_USER=openkylin
USERNAME=bko
LANGUAGE=en_US
TZONE=Europe/Paris
VG=kylin-vg
# autopart-efi.sh's fixed sizes; LVM's extent; LUKS2's default header.
EFI_MIB=512
BOOT_MIB=2048
EXTENT_MIB=4
LUKS_HDR_MIB=16
# shellcheck disable=SC2100  # a cipher name, not arithmetic
CIPHER=sm4-xts-plain64
KEY_BITS=256
# Kernel 7.3's AF_ALG allowlist switch (af_alg_note, af_alg_relax).
AF_ALG_SYSCTL=/proc/sys/crypto/af_alg_restrict
# openKylin's archive as .kylin-post-actions writes openkylin.sources for the
# installed system (one-line form, for apt's SourceList option).
ARCHIVE="http://archive.build.openkylin.top/openkylin/"
KEYRING=/usr/share/keyrings/openkylin-archive-keyring.gpg
W=/run/bko-openkylin
# Where live_pivot puts the rescue's root for the moment it takes to detach
# it (in the live root's /run tmpfs, removed at once).
PIVOT_OLD=/run/bko-pivot
PROC_SWAPS=/proc/swaps
SYS_BLOCK=/sys/class/block
HOST_SWAPS=()
HOST_SWAPS_FAILED=
USAGE="usage: openkylin-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"

die() { echo "openkylin-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# check_passphrase FILE: BackShot1's disk-passphrase as the installer can
# take it: 8 to 512 bytes, no newline (cryptsetup reads the installer's echo
# to the first one), printable ASCII (typed at the boot prompt), no \ or "
# (the GUI's QSettings escapes them in the config, and get_value_bytearray
# doesn't unescape), not starting with - (the installer's echo would take it
# for an option).
check_passphrase() {
    local n
    n=$(wc -c <"$1" | tr -d ' ')
    (( n >= 8 && n <= 512 )) || die "$1 is $n bytes: 8 to 512, please"
    [[ $(tail -c 1 "$1" | od -An -tx1 | tr -d ' ') != 0a ]] || die "$1 ends with a newline: it must be printf '%s' PASSPHRASE"
    [[ $(tr -dc '\r\n' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a newline or CR in it"
    [[ $(LC_ALL=C tr -d ' -~' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a character that isn't printable ASCII: it must be typeable at the boot prompt"
    [[ $(tr -dc '\\"' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a \\ or a \": the installer's config (QSettings) escapes them and its scripts read the escape"
    [[ $(head -c 1 "$1") != - ]] || die "$1 starts with -: the installer's echo \"\$PASSWORD\" would read it as an option"
}

# cmdline_ok: the kernel command line (stdin) has none of the words that
# switch kylin-os-installer's scripts into another mode (z.sh, utils:
# automatic install, url=/cfg= configs, ple/test/audit modes, factory backup,
# swap file, minimal system, OEM, extra hooks).
cmdline_ok() {
    ! grep -qE 'automatic|ple-mode|test-mode|url=|cfg=|hooks=|factory-backup|auti-mode|auti-only|kyswapfile|kylin-minimal|oem-config/enable=true|auditmode'
}

# kernel_sm4: the SM4 algorithms in /proc/crypto (stdin), one line each,
# "NAME DRIVER MODULE TYPE"; fails unless the single-block cipher "sm4" is
# there.  xts(sm4) takes its tweak from that cipher, whatever gives ecb(sm4):
# sm4_generic gives it (sm4-aesni-avx and -avx2 give only ecb, cbc and ctr
# skciphers), and a grep for "sm4" matches either.
kernel_sm4() {
    awk -F ' *: *' '
        $1 == "name" { n = $2; d = m = "" } $1 == "driver" { d = $2 } $1 == "module" { m = $2 }
        $1 == "type" && n ~ /(^|\()sm4(\)|$)/ { print n, d, m, $2; if (n == "sm4" && $2 == "cipher") ok = 1 }
        END { exit !ok }'
}

# af_alg_note VALUE: what /proc/sys/crypto/af_alg_restrict's VALUE (empty:
# no such file, a kernel before 7.3) means for the installer's luksFormat.
# From 7.3 the default 1 lets AF_ALG bind only an allowlist (xts(aes),
# hctr2(aes), adiantum, and for CAP_SYS_ADMIN some cbc/ctr/ecb for iwd and
# bluez; no sm4 at all) and refuses the rest with ENOENT; 2 refuses every
# AF_ALG socket.  cryptsetup 2.8.4 (the live root's) encrypts a LUKS2
# keyslot only by its crypto library (OpenSSL: no "sm4-128-xts") or AF_ALG,
# with no dm-crypt fallback; 2.8.7 (the rescue's) falls back to a temporary
# dm-crypt mapping as root.  Confirmed by rehearsal four (9af84e17): the
# rescue's 2.8.7 said "Using temporary dmcrypt to access data", the live
# root's 2.8.4 failed at "Updating keyslot area" and rolled back
# (docs/design/openkylin.md).
af_alg_note() {
    case $1 in
        "") echo "AF_ALG: no /proc/sys/crypto/af_alg_restrict (a kernel before 7.3): unrestricted, left alone" ;;
        0) echo "AF_ALG: af_alg_restrict 0: unrestricted, left alone" ;;
        1) echo "AF_ALG: af_alg_restrict 1: only its allowlist, no xts(sm4); the live root's cryptsetup 2.8.4 has no other way to encrypt an $CIPHER keyslot (no dm-crypt fallback before 2.8.7): set to 0 only for the live root's sm4_use and z.sh, and back to 1 after each (the user's decision, 2026-12-12)" ;;
        *) echo "AF_ALG: af_alg_restrict $1: AF_ALG off; the live root's cryptsetup 2.8.4 has no other way to encrypt an $CIPHER keyslot (no dm-crypt fallback before 2.8.7): set to 0 only for the live root's sm4_use and z.sh, and back to $1 after each (the user's decision, 2026-12-12)" ;;
    esac
}

# af_alg_relax WHAT: af_alg_restrict set to 0 for WHAT, and read back (the
# user's decision, 2026-12-12: the live root's cryptsetup 2.8.4 encrypts an
# $CIPHER keyslot only by AF_ALG xts(sm4), which 7.3's allowlist
# refuses).  Only around the live root's sm4_use and z.sh; the rescue's own
# cryptsetup never needs it.  Nothing to do when the file is absent (a
# kernel before 7.3) or the value read at the start is 0.  The flag is set
# before the write, so the EXIT trap's af_alg_restore undoes even a write
# whose read-back failed.
af_alg_relax() {
    [[ -n $af_alg_restrict && $af_alg_restrict != 0 ]] || return 0
    af_alg_relaxed=1
    echo 0 >"$AF_ALG_SYSCTL" || die "AF_ALG: couldn't set $AF_ALG_SYSCTL to 0 for $1"
    [[ $(cat "$AF_ALG_SYSCTL") == 0 ]] || die "AF_ALG: $AF_ALG_SYSCTL reads $(cat "$AF_ALG_SYSCTL"), not 0, after writing 0 for $1"
    echo "AF_ALG: af_alg_restrict $af_alg_restrict -> 0 for $1 (the user's decision, 2026-12-12)"
}

# af_alg_restore: af_alg_restrict back to the value read at the start, if
# af_alg_relax changed it, and read back.  Idempotent: run right after each
# relaxed step, and by the EXIT trap on every exit whether or not it ran
# already (a no-op once the value is back).  A value that didn't go back is
# said loudly on stderr and returns 1 (the flag stays, so the trap tries
# again).
af_alg_restore() {
    [[ -n ${af_alg_relaxed:-} ]] || return 0
    local now=
    echo "$af_alg_restrict" >"$AF_ALG_SYSCTL" || true
    now=$(cat "$AF_ALG_SYSCTL") || true
    if [[ $now != "$af_alg_restrict" ]]; then
        echo "openkylin-bootstrap: !!! AF_ALG: $AF_ALG_SYSCTL reads ${now:-nothing}, not $af_alg_restrict as before the install: the rescue's AF_ALG hardening is still relaxed; put it back by hand (echo $af_alg_restrict >$AF_ALG_SYSCTL) !!!" >&2
        return 1
    fi
    af_alg_relaxed=
    echo "AF_ALG: af_alg_restrict back to $af_alg_restrict (read back)"
}

# sm4_use DIR [RUN...]: the volume 10partition-efi makes, made for real, by
# RUN's cryptsetup (the rescue's, or the live root's by "live"): a LUKS2
# file in DIR (as RUN sees it) with -c $CIPHER -h sha256 -s $KEY_BITS
# (luksFormat encrypts its keyslot with that cipher: the step that fails
# when the kernel can't), its header read back, opened (dm-crypt with that
# cipher and key size), written through and read back, closed.  The key is
# random, not the passphrase.  luksFormat runs with --debug (which never
# prints a key): on success, its lines that say which crypto did the
# keyslot (OpenSSL, AF_ALG, or 2.8.7's temporary dm-crypt mapping) are
# printed as "keyslot crypto: ..."; on a failure, its last 25 lines.  A
# failed header or status check prints the lines it read: all of status's
# (status never shows a key), only luksDump's cipher and key-size lines.
# The formats are cryptsetup 2.8's: src/cryptsetup.c action_status prints
# "  cipher:  %s-%s" and "  keysize: %d [bits]" (2.6 and older "%d bits");
# lib/luks2's header dump "\tcipher: %s" and "\tKey:        %u bits".  For
# XTS, -s 256 is the whole key (two 128-bit halves).
sm4_use() {
    local d=$1
    shift
    "$@" /bin/sh -c '
        set -eu
        d=$1 c=$2 k=$3 m=bko-okylin-sm4-$$
        bits="$k (\[bits\]|bits)"
        said() { echo "$1; it says:"; sed "s/^/    | /" "$2"; exit 1; }
        cd "$d"
        umask 077
        head -c 32 /dev/urandom >key
        head -c 1048576 /dev/urandom >data
        truncate -s 32M vol
        f="luksFormat -q --type luks2 -c $c -h sha256 -s $k --pbkdf pbkdf2 --pbkdf-force-iterations 1000 --key-file key vol"
        # f unquoted: its words have no spaces in them.
        cryptsetup --debug $f >debug 2>&1 || { echo "-- cryptsetup --debug $f:"; grep -vE "^# *\$" debug | tail -n 25; exit 1; }
        grep -E "^# (Userspace crypto wrapper cannot use|Could not initialize userspace|Failed to initialize userspace|Using temporary dmcrypt|Dm-crypt backend failed)" debug |
            awk "!s[\$0]++ { sub(/^# */, \"keyslot crypto: \"); print }"
        cryptsetup luksDump vol >dump
        grep -E "^[[:space:]]+(cipher|Cipher|Key|Cipher key):" dump >dump.sizes || true
        grep -qE "^[[:space:]]+cipher:[[:space:]]+$c\$" dump || said "luksDump: no cipher $c" dump.sizes
        grep -qE "^[[:space:]]+Key:[[:space:]]+$bits\$" dump || said "luksDump: no $k-bit key" dump.sizes
        cryptsetup open --key-file key vol "$m"
        trap "cryptsetup close $m 2>/dev/null || true" EXIT
        cryptsetup status "$m" >status
        grep -qE "^[[:space:]]+cipher:[[:space:]]+$c\$" status || said "cryptsetup status: the mapping isn'"'"'t $c" status
        grep -qE "^[[:space:]]+keysize:[[:space:]]+$bits\$" status || said "cryptsetup status: the mapping'"'"'s key isn'"'"'t $k bits" status
        dd if=data of="/dev/mapper/$m" bs=1M count=1 conv=fsync status=none
        dd if="/dev/mapper/$m" bs=1M count=1 iflag=direct status=none | cmp -s - data || { echo "what was written through the mapping doesn'"'"'t read back"; exit 1; }
        ! cmp -s -n 1048576 -i 16777216:0 vol data || { echo "the volume holds the plaintext"; exit 1; }
        cryptsetup close "$m"
        trap - EXIT
    ' sm4_use "$d" "$CIPHER" "$KEY_BITS" 2>&1
}

# iso_dir_lookup NAME: the record called NAME (its ISO 9660 identifier in any
# case, without ";1" or a final ".") in the directory whose bytes are on
# stdin, as od -An -v -tu1 prints them: "EXTENT_BLOCK DATA_LENGTH FLAGS".
# A record doesn't cross a 2048-byte sector; a zero length pads a sector.
iso_dir_lookup() {
    LC_ALL=C awk -v want="$1" '
        function le32(o) { return b[o] + 256 * (b[o + 1] + 256 * (b[o + 2] + 256 * b[o + 3])) }
        { for (k = 1; k <= NF; k++) b[n++] = $k + 0 }
        END {
            want = toupper(want)
            i = 0
            while (i < n) {
                len = b[i]
                if (len == 0) { i = (int(i / 2048) + 1) * 2048; continue }
                if (len < 34 || i + len > n || 33 + b[i + 32] > len) exit 1
                nl = b[i + 32]
                if (!(nl == 1 && b[i + 33] <= 1)) {
                    name = ""
                    for (j = 0; j < nl; j++) name = name sprintf("%c", b[i + 33 + j])
                    sub(/;[0-9]*$/, "", name)
                    sub(/\.$/, "", name)
                    if (toupper(name) == want) {
                        printf "%.0f %.0f %d\n", le32(i + 2), le32(i + 10), b[i + 25]
                        exit 0
                    }
                }
                i += len
            }
            exit 1
        }'
}

# iso_extent ISO PATH: "EXTENT_BLOCK DATA_LENGTH" of the file PATH (/a/b/c)
# by the ISO's primary volume descriptor (block 16) and ISO 9660 directory
# records, read from the ISO's bytes: not what a kernel's isofs or udf shows.
# DATA_LENGTH is the record's 32 bits (genisoimage -allow-limited-size: the
# size modulo 2^32).
iso_extent() {
    local iso=$1 path=$2 v blk len flags c parts
    read -r -a v <<<"$(dd if="$iso" bs=2048 skip=16 count=1 status=none | od -An -v -tu1 -N 170 | tr '\n' ' ')"
    [[ ${#v[@]} -eq 170 && "${v[*]:0:6}" == "1 67 68 48 48 49" ]] || return 1
    blk=$((v[158] | v[159] << 8 | v[160] << 16 | v[161] << 24))
    len=$((v[166] | v[167] << 8 | v[168] << 16 | v[169] << 24))
    flags=2
    IFS=/ read -r -a parts <<<"${path#/}"
    for c in "${parts[@]}"; do
        ((flags & 2 && len > 0 && len <= 16777216)) || return 1
        read -r blk len flags < <(dd if="$iso" bs=2048 skip="$blk" count=$(((len + 2047) / 2048)) status=none |
            od -An -v -tu1 | iso_dir_lookup "$c") || return 1
    done
    ((!(flags & 2))) || return 1
    echo "$blk $len"
}

# squash_extent ISO: "START_BYTE BYTES RECORD_BYTES" of the squashfs at
# SQUASH_PATH: where it starts by its ISO 9660 record (iso_extent), its
# length by its superblock (magic hsqs; bytes_used, 64 bits at byte 40)
# rounded up to 4096 as mksquashfs pads it, and the size the record says.
squash_extent() {
    local iso=$1 r blk rec v used k
    r=$(iso_extent "$iso" "$SQUASH_PATH") || die "$iso has no ISO 9660 directory record for $SQUASH_PATH"
    read -r blk rec <<<"$r"
    read -r -a v <<<"$(dd if="$iso" bs=2048 skip="$blk" count=1 status=none | od -An -v -tu1 -N 48 | tr '\n' ' ')"
    [[ ${#v[@]} -eq 48 && "${v[*]:0:4}" == "104 115 113 115" ]] ||
        die "block $blk of $iso, where its ISO 9660 record puts $SQUASH_PATH, isn't a squashfs superblock"
    used=0
    for k in 7 6 5 4 3 2 1 0; do used=$((used << 8 | v[40 + k])); done
    ((used > 0 && blk * 2048 + used <= $(stat -c %s "$iso"))) ||
        die "$SQUASH_PATH's superblock says $used bytes from block $blk: past the end of $iso"
    echo "$((blk * 2048)) $(((used + 4095) / 4096 * 4096)) $rec"
}

# layout_mib REAL_MIB MEMTOTAL_KB: autopart-efi.sh's sizes for a full-disk
# install on bare metal (no virtual-machine, no swap file, no data disk, no
# custom data size), "efi boot backup swap root data" in MiB.  REAL_MIB is
# its real_size, fdisk -s (KiB) / 1024.
layout_mib() {
    local real=$1 ram=$2 efi=$EFI_MIB boot=$BOOT_MIB backup swap free root data
    backup=$((real / 9))
    if ((backup < 16384)); then backup=16384; elif ((backup > 102400)); then backup=102400; fi
    swap=$((ram * 12 / 1024 / 10))
    ((swap <= 64000)) || swap=64000
    free=$((real - efi - boot - backup - swap))
    root=$((free * 6 / 10))
    if ((root < 16384)); then
        root=16384
        ((free >= 0)) || return 1
    elif ((root > 102400)); then
        root=102400
        ((free >= 204800)) || root=$((free * 5 / 10))
    fi
    data=$((free - root))
    ((data >= 0)) || return 1
    echo "$efi $boot $backup $swap $root $data"
}

# lv_mib MIB: what lvcreate -L MIB gives, rounded up to whole extents.
lv_mib() { echo $(( ($1 + EXTENT_MIB - 1) / EXTENT_MIB * EXTENT_MIB )); }

# swap_lv_mib P3_MIB ROOT DATA BACKUP: the swap LV, lvcreate -l 100%free
# after the others: p3 (whole MiB) less LUKS2's header and the PV's 1 MiB,
# in whole extents, less the three LVs.
swap_lv_mib() {
    echo $(( ($1 - LUKS_HDR_MIB - 1) / EXTENT_MIB * EXTENT_MIB - $(lv_mib "$2") - $(lv_mib "$3") - $(lv_mib "$4") ))
}

# table_ok SECTOR_BYTES: parted -m's "unit s print" of the disk (stdin) is
# 10partition-efi's table: EFI 1 MiB + 512 MiB with the esp flag, boot 2048
# MiB after it, SYSROOT from there to where parted's "100%" ends it.  That
# end (parted 3.6, the live root's; its optimal alignment, 1 MiB here, puts
# ends on the sector before a MiB boundary) is the last such sector in GPT's
# usable area, which stops before the backup header and its 128 entries of
# 128 bytes: disk - 2 - 16384/sector.  So it is 1 MiB short of the end on a
# disk of whole MiB (rehearsal five's 96 GiB: 201324543 of 201326592), less
# on others (the A100's 1000215216: 1000214527).  The fs column is empty for
# SYSROOT (LUKS) and the flags of p1 read "boot, esp" (one GUID, two names).
table_ok() {
    local mib=$((1048576 / $1)) ents=$(((16384 + $1 - 1) / $1))
    awk -F: -v m="$mib" -v e="$EFI_MIB" -v b="$BOOT_MIB" -v g="$ents" '
        function s(x) { sub(/s$/, "", x); return x + 0 }
        NR == 2 { disk = s($2); next }
        NR > 2 { n++; st[$1] = s($2); en[$1] = s($3); nm[$1] = $6; fl[$1] = $7 }
        END {
            p2 = m * (1 + e); p3 = p2 + m * b
            end3 = int((disk - 2 - g + 1) / m) * m - 1
            ok = n == 3 && st[1] == m && en[1] == p2 - 1 && nm[1] == "EFI" && fl[1] ~ /esp/ &&
                 st[2] == p2 && en[2] == p3 - 1 && nm[2] == "boot" &&
                 st[3] == p3 && en[3] == end3 && end3 > p3 && nm[3] == "SYSROOT"
            exit !ok
        }'
}

# map_name DISK: 10partition-efi's mapping for p3: "${disk##*/}"3_crypt,
# disk with a p after it when it is an NVMe or ends in a digit.
map_name() {
    local d=$1
    case $d in *nvme*|*[0-9]) d=${d}p ;; esac
    echo "${d##*/}3_crypt"
}

# crypttab_line DISK PARTUUID: the line 10partition-efi writes for p3.
crypttab_line() { echo "$(map_name "$1") PARTUUID=$2 none luks"; }

# fstab_ok ROOT BOOT ESP BACKUP SWAP DATA: the installed fstab (stdin) is
# 27generate-fstab's as a live session writes it, with these UUIDs (the root
# LV's, p2's, p1's, the backup, swap and data LVs'): genfstab -p -U
# /sysroot's lines, every source UUID= (lsblk's, from udev's database; the
# "# <device> LABEL=<label>" comment above each is not read), for / (ext4,
# pass 1), /boot (ext4), /boot/efi (vfat), /backup (ext4, made "noauto 0 0"
# by its sed) and one swap ("none swap defaults": the swap LV, /dev/dm-N in
# /proc/swaps, named by its /dev/mapper name, then by UUID); then the /data
# line (the data LV's UUID, none, rw,relatime) and /home and /root bound
# from /data.  Nothing else: no device path (lsblk found no UUID), no empty
# UUID=, no second swap (the rescue's zram0, pri=100), no swap by a path.
fstab_ok() {
    (($# == 6)) && [[ -n $1 && -n $2 && -n $3 && -n $4 && -n $5 && -n $6 ]] || return 1
    awk -v root="UUID=$1" -v boot="UUID=$2" -v esp="UUID=$3" -v backup="UUID=$4" -v swap="UUID=$5" -v data="UUID=$6" '
        /^[ \t]*(#|$)/ { next }
        $1 == root && $2 == "/" && $3 == "ext4" && $6 == "1" { r++; next }
        $1 == boot && $2 == "/boot" && $3 == "ext4" { b++; next }
        $1 == esp && $2 == "/boot/efi" && $3 == "vfat" { e++; next }
        $1 == backup && $2 == "/backup" && $3 == "ext4" && $4 == "noauto" { k++; next }
        $1 == swap && $2 == "none" && $3 == "swap" && $4 == "defaults" { s++; next }
        $1 == data && $2 == "/data" && $3 == "none" && $4 == "rw,relatime" { d++; next }
        $1 == "/data/home" && $2 == "/home" && $3 == "none" && $4 == "defaults,bind" { h++; next }
        $1 == "/data/root" && $2 == "/root" && $3 == "none" && $4 == "defaults,bind" { o++; next }
        { bad++ }
        END { exit !(r == 1 && b == 1 && e == 1 && k == 1 && s == 1 && d == 1 && h == 1 && o == 1 && !bad) }'
}

# disk_devs: DISK and every block device on it, one "KNAME MAJ:MIN DEVNAME"
# line each, from /sys (SYS_BLOCK): the disk, its partitions, and down the
# holders links what is held on them (the LUKS mapping, kylin-vg's LVs); the
# mapping and the VG's LVs by their /dev/mapper names too, should a holders
# link be missing.  DEVNAME is the node's name under /dev (the uevent's).
# Nothing when DISK isn't known to /sys.
disk_devs() {
    local k d h dn todo=() seen=" " vg=${VG:-none}
    [[ -n ${DISK:-} ]] || return 0
    k=$(readlink -f -- "$DISK") && k=${k##*/} || return 0
    todo=("$k")
    for d in "$SYS_BLOCK/$k/$k"*; do [[ -e $d/partition ]] && todo+=("${d##*/}"); done
    for d in /dev/mapper/"${MAP:-none}" /dev/mapper/"${vg//-/--}"-*; do
        [[ -b $d ]] && h=$(readlink -f -- "$d") && todo+=("${h##*/}")
    done
    while ((${#todo[@]})); do
        k=${todo[0]}
        todo=("${todo[@]:1}")
        [[ $seen != *" $k "* && -r $SYS_BLOCK/$k/dev ]] || continue
        seen+="$k "
        dn=$(sed -n 's/^DEVNAME=//p' "$SYS_BLOCK/$k/uevent" 2>/dev/null)
        echo "$k $(<"$SYS_BLOCK/$k/dev") ${dn:-$k}"
        for h in "$SYS_BLOCK/$k/holders/"*; do [[ -e $h ]] && todo+=("${h##*/}"); done
    done
    return 0
}
# swaps_on DEVS: the active swap partitions in /proc/swaps (stdin) on one of
# DEVS (disk_devs's lines), each as /dev/DEVNAME, a real node of the rescue
# for swapoff (which finds the swap by its device, not by the path).  A
# swap is matched by its device's major:minor from /sys, not by the path
# /proc/swaps prints: that is the path swapon opened as the reader's root
# sees it, or from its mount namespace's root when the path is outside it:
# /dev/dm-4 from a live session (and from z.sh's namespace, live_pivot),
# /run/bko-openkylin/live/dev/dm-4 for a swapon chrooted into the live root
# (rehearsal six), /dm-4 once z.sh's namespace is gone (the swap keeps its
# /dev mount alive, detached; rehearsal eight).  So the device is the
# kernel name of the node the path resolves to here, or else the path's last
# component (a devtmpfs node's name), whichever /sys knows.
swaps_on() {
    local s t n k mm dk dmm ddn
    while read -r s t _; do
        [[ $t == partition && $s == /* ]] || continue
        mm=
        n=$(readlink -f -- "$s" 2>/dev/null) || n=$s
        for k in "${n##*/}" "${s##*/}"; do
            if [[ -n $k && -r $SYS_BLOCK/$k/dev ]]; then mm=$(<"$SYS_BLOCK/$k/dev"); break; fi
        done
        if [[ -z $mm ]]; then
            # A node named otherwise than its kernel name: by its DEVNAME.
            while read -r dk dmm ddn; do
                if [[ -n $ddn && ${ddn##*/} == "${s##*/}" ]]; then mm=$dmm; break; fi
            done <<<"$1"
        fi
        [[ -n $mm ]] || continue
        while read -r dk dmm ddn; do
            if [[ -n $dk && $dmm == "$mm" ]]; then echo "/dev/$ddn"; fi
        done <<<"$1"
    done
    return 0
}

# swap_unit DEV: the active systemd swap unit that has DEV on (the rescue's
# zram0 is systemd-zram-generator's dev-zram0.swap), or nothing.
swap_unit() {
    local u
    command -v systemctl >/dev/null && command -v systemd-escape >/dev/null || return 1
    u=$(systemd-escape -p --suffix=swap "$1" 2>/dev/null) || return 1
    [[ $(systemctl show --property=ActiveState --value "$u" 2>/dev/null) == active ]] || return 1
    printf '%s\n' "$u"
}
# unit_active UNIT: systemd has UNIT active.
unit_active() { [[ $(systemctl show --property=ActiveState --value "$1" 2>/dev/null) == active ]]; }
# zram_set_up NAME: zram NAME (zram0) is configured (a disksize; the kernel
# refuses a new comp_algorithm or disksize then, EBUSY, so zram-generator's
# --setup-device fails on it).
zram_set_up() { [[ -r $SYS_BLOCK/$1/disksize && $(<"$SYS_BLOCK/$1/disksize") != 0 ]]; }
# zram_reset NAME: zram NAME unconfigured, as its unit's ExecStop
# (zram-generator --reset-device) leaves it, by zramctl --reset once udev
# has let go of it (the kernel refuses a reset, EBUSY, while anything has
# the device open: a swap on it, or udev's blkid after the swapoff closed
# it).  A few tries.
zram_reset() {
    local _
    for _ in 1 2 3 4 5; do
        udevadm settle --timeout=10 >/dev/null 2>&1 || true
        zramctl --reset "/dev/$1" 2>/dev/null || true
        zram_set_up "$1" || return 0
        sleep 1
    done
    return 1
}
# host_swaps_off SWAPS: the rescue's own swaps (every one in SWAPS, its
# /proc/swaps, taken before z.sh: the disk has none then) off while z.sh
# runs, each recorded in HOST_SWAPS as "DEV PRIORITY UNIT BOUND" (UNIT the
# swap's systemd unit, BOUND the units BindsTo= it, comma-separated; - for
# none).  A live session has no swap of its own, and genfstab writes every
# swap in /proc/swaps into the new fstab (rehearsal six: "/dev/zram0 none
# swap defaults,pri=100").
#
# The rescue's zram0 is zram-generator's: dev-zram0.swap (Requires= and
# After= systemd-zram-setup@zram0.service, Priority=100, Options=discard)
# and the setup service's drop-in BindsTo=dev-zram0.swap; the service's
# ExecStart sets the device up (comp_algorithm, disksize, mkswap), its
# ExecStop resets it.  The unit is masked first, for the runtime only
# (/run/systemd/system): a stopped dev-zram0.swap is started again by any
# job that reaches it (swap.target's Wants=, dev-zram0.device's, the
# service's BindsTo=), and one did during rehearsal eight's z.sh.  A masked
# unit takes no start job, but it has lost its own dependencies (systemctl
# mask reloads systemd, and a masked unit is loaded with no unit file), so
# its After= the setup service is gone: rehearsal nine's systemctl stop of
# the masked unit stopped the service alongside the swap, the service's
# reset ran while zram0 was still a swap (refused), and zram0 stayed set up,
# which the service's setup then refused when host_swaps_back started the
# unit ("A dependency job for dev-zram0.swap failed").  So the swap goes off
# by swapoff, the kernel's, done before systemd hears of it, and only then
# is each unit bound to it stopped (systemd's stop job for its BindsTo=,
# waited for, or a new one): the reset comes after the swapoff.  Whether
# the reset took is not relied on here; host_swaps_back sees to it.
host_swaps_off() {
    local s t prio u b x bs
    while read -r s t _ _ prio; do
        [[ $s == /* ]] || continue
        b=-
        if u=$(swap_unit "$s"); then
            read -ra bs <<<"$(systemctl show --property=BoundBy --value "$u" 2>/dev/null)"
            b=$(IFS=,; echo "${bs[*]-}")
            [[ -n $b ]] || b=-
            systemctl mask --runtime --quiet "$u" || die "couldn't mask the rescue's swap unit $u ($s) for z.sh"
            if ! swapoff "$s"; then
                systemctl unmask --runtime --quiet "$u" || true
                die "couldn't turn the rescue's swap $s ($u) off"
            fi
            for x in ${b//,/ }; do
                [[ $x == - ]] || systemctl stop "$x" || echo "!!! couldn't stop $x, bound to the rescue's swap $s ($u): its swap is off all the same" >&2
            done
        else
            u=-
            swapoff "$s" || die "couldn't turn the rescue's swap $s off"
        fi
        HOST_SWAPS+=("$s $prio $u $b")
        echo "the rescue's swap $s is off while z.sh runs (priority $prio$([[ $u == - ]] || echo ", $u masked for the runtime")$([[ $b == - ]] || echo ", ${b//,/ and } stopped")): a live session has none"
    done < <(tail -n +2 "$1")
}
# host_swaps_back: the rescue's own swaps on again as they were.  A unit's
# is unmasked (systemctl unmask reloads systemd; reloaded here if the unit
# still reads masked), then started by systemctl start, as at boot: its
# Requires= starts the setup service, which sets zram0 up anew (zstd, the
# size, mkswap), then the unit's swapon with its Priority= and Options=.
# That needs zram0 unconfigured when the service is stopped: if the reset of
# the service's ExecStop didn't take (the device was busy), it is reset here
# first (zram_reset), the service's failed state cleared.  A bare swap goes
# on by swapon with the priority it had.  One that is on already came back
# during z.sh, which is said (its line would be in the new fstab).  Each is
# checked after: on, with its priority, its unit and the units bound to it
# active; one that isn't is said with "!!!" and sets HOST_SWAPS_FAILED (the
# run exits non-zero at its end, after BKO-OPENKYLIN-INSTALL-OK: a good
# install stays one).  Run after z.sh and by the EXIT trap.
host_swaps_back() {
    local r s prio u b x now bad
    for r in ${HOST_SWAPS[@]+"${HOST_SWAPS[@]}"}; do
        read -r s prio u b <<<"$r"
        [[ -n $b ]] || b=-
        if [[ $u != - ]]; then
            systemctl unmask --runtime --quiet "$u" || echo "!!! couldn't unmask $u ($s): masked until the rescue reboots (systemctl unmask --runtime $u)" >&2
            if [[ $(systemctl show --property=LoadState --value "$u" 2>/dev/null) == masked ]]; then
                systemctl daemon-reload || echo "!!! couldn't reload systemd ($u still masked)" >&2
            fi
        fi
        if awk -v d="$s" '$1 == d { f = 1 } END { exit !f }' "$PROC_SWAPS"; then
            echo "!!! the rescue's swap $s was on again before it was turned back on (something started it while z.sh ran)" >&2
        elif [[ $u != - ]]; then
            bad=
            for x in ${b//,/ }; do [[ $x == - ]] || ! unit_active "$x" || bad=1; done
            if [[ $b != - && -z $bad ]]; then
                for x in ${b//,/ }; do [[ $x == - ]] || systemctl reset-failed "$x" >/dev/null 2>&1 || true; done
                if [[ $s == /dev/zram* ]] && zram_set_up "${s#/dev/}"; then
                    if zram_reset "${s#/dev/}"; then
                        echo "the rescue's $s was still set up (the reset as its setup service stopped didn't take): reset, for the service to set it up anew"
                    else
                        echo "!!! couldn't reset the rescue's $s (zramctl --reset): its setup service will refuse it" >&2
                    fi
                fi
            fi
            systemctl start "$u" || echo "!!! couldn't start $u ($s) again" >&2
        elif (( prio >= 0 )); then swapon -p "$prio" "$s" || echo "!!! couldn't turn $s on again" >&2
        else swapon "$s" || echo "!!! couldn't turn $s on again" >&2
        fi
        now=$(awk -v d="$s" '$1 == d { print $5 }' "$PROC_SWAPS")
        bad=
        if [[ -z $now ]]; then bad="isn't on again"
        elif (( prio >= 0 && now != prio )); then bad="is on again with priority $now, not $prio"
        fi
        for x in $u ${b//,/ }; do
            [[ $x == - ]] || unit_active "$x" || bad="${bad:+$bad, }$x isn't active"
        done
        if [[ -n $bad ]]; then
            echo "!!! the rescue's swap $s $bad" >&2
            HOST_SWAPS_FAILED=1
        else
            echo "the rescue's swap $s is on again (priority $now$([[ $u == - ]] || echo ", $u active")$([[ $b == - ]] || echo ", ${b//,/ and } active"))"
        fi
    done
    HOST_SWAPS=()
}

# job_placed AFTER JOB BEFORE: JOB comes right after AFTER and right before
# BEFORE in a stage's directory (stdin: its files in run_scripts_dir's glob
# order, one per line).
job_placed() {
    awk -v a="$1" -v j="$2" -v b="$3" '{ i[$0] = NR } END { exit !(i[a] && i[j] == i[a] + 1 && i[b] == i[j] + 1) }'
}


# gui_cfg PWFILE KEYFILE DEVPATH HOSTNAME USERNAME LANGUAGE TIMEZONE: the
# preseeded ky-installer.cfg (stdin) as the GUI leaves it for a full-disk
# install with encryption (libKPartition's MainPartFrame::writeSettingIni
# and FullPartitionFrame::setEncryptyToDisk, libPluginService's user and
# locale pages): each key the GUI writes set where the seed has it, or added
# after its section's header ([Encrypty] encrypty, encryptyPWD, TPMEncrypt;
# [config] the rest), the two secrets as QByteArrays.  The secrets come from
# their files (awk's input), never from a command line.  The keys the GUI
# doesn't write keep the seed's values (lvm=false, enable-swapfile=false,
# data-device empty, oem-config=false ...); no virtual-machine key, which the
# GUI writes only when os-prober.log says virtual-machine=true.  Comments stay
# (QSettings would drop them; the scripts read the file by grep).
gui_cfg() {
    awk -v dev="$3" -v host="$4" -v user="$5" -v lang="$6" -v tz="$7" '
        function set(s, k, v) { sec[k] = s; val[k] = v; ord[++m] = k }
        FILENAME == ARGV[1] { pw = $0; next }
        FILENAME == ARGV[2] { key = $0; next }
        { line[++n] = $0; if (match($0, /^[A-Za-z0-9_-]+=/)) inseed[substr($0, 1, RLENGTH - 1)] = 1 }
        END {
            set("Encrypty", "encrypty", "true")
            set("Encrypty", "encryptyPWD", "@ByteArray(" key ")")
            set("Encrypty", "TPMEncrypt", "false")
            set("config", "automatic-installation", "1")
            set("config", "devpath", dev)
            set("config", "factory-backup", "0")
            set("config", "data-customize-size", "false")
            set("config", "hostname", host)
            set("config", "username", user)
            set("config", "password", "@ByteArray(" pw ")")
            set("config", "autologin", "0")
            set("config", "language", lang)
            set("config", "timezone", tz)
            for (i = 1; i <= n; i++) {
                l = line[i]
                if (l ~ /^\[.*\]$/) {
                    print l
                    s = substr(l, 2, length(l) - 2)
                    for (j = 1; j <= m; j++) if (sec[ord[j]] == s && !(ord[j] in inseed)) print ord[j] "=" val[ord[j]]
                    continue
                }
                if (match(l, /^[A-Za-z0-9_-]+=/)) {
                    k = substr(l, 1, RLENGTH - 1)
                    if (k in val) { print k "=" val[k]; continue }
                }
                print l
            }
        }' "$1" "$2" -
}

# cfg_keys_ok: the config (stdin) has each key the installer's run depends on
# exactly once, with the GUI's value (the secrets only as present).
cfg_keys_ok() {
    awk -v dev="$1" -v host="$2" -v user="$3" -v lang="$4" -v tz="$5" '
        BEGIN {
            want["encrypty"] = "true"; want["TPMEncrypt"] = "false"; want["lvm"] = "false"
            want["automatic-installation"] = "1"; want["devpath"] = dev; want["factory-backup"] = "0"
            want["enable-swapfile"] = "false"; want["data-device"] = ""; want["data-unformat"] = "false"
            want["oem-config"] = "false"; want["hostname"] = host; want["username"] = user
            want["autologin"] = "0"; want["language"] = lang; want["timezone"] = tz
            secret["encryptyPWD"] = secret["password"] = 1
        }
        match($0, /^[A-Za-z0-9_-]+=/) {
            k = substr($0, 1, RLENGTH - 1); v = substr($0, RLENGTH + 1); seen[k]++
            if (k in want && v != want[k]) bad = bad " " k
            if (k in secret && v !~ /^@ByteArray\(.+\)$/) bad = bad " " k
            if (k == "virtual-machine" || k == "disk-custom" && v != "false") bad = bad " " k
        }
        END {
            for (k in want) if (seen[k] != 1) bad = bad " " k
            for (k in secret) if (seen[k] != 1) bad = bad " " k
            if (bad != "") { print "wrong or missing:" bad > "/dev/stderr"; exit 1 }
        }'
}

# The jobs this run adds to the installer's (above).  run_scripts_dir
# sources each executable file of a stage's directory in glob order, under
# the installer's set -e: no subshell, so that a failure stops the install.
job_scrub_passphrase() {
    cat <<'EOF'
#!/bin/bash
# BackOtter's openkylin-bootstrap.sh, not the installer's: the disk
# passphrase leaves the config once 10partition-efi has formatted and opened
# p3 with it (nothing after reads encryptyPWD), before 16copy-basic-filesystem
# and do_run_target copy the config onto the target.
sed -i '/^encryptyPWD=/d' /tmp/ky-installer.cfg /var/log/installer/ky-installer.cfg
unset PASSWORD
EOF
}
job_udev() {
    cat <<'EOF'
#!/bin/bash
# BackOtter's openkylin-bootstrap.sh, not the installer's: udev's database
# in the new root's /run, as a live session has it there.  20setup-chroot
# binds the live root's /run on the new root's without the mounts below it
# (mount --bind, not --rbind).  A live session's /run/udev is a directory of
# that /run; here it is the rescue's /run/udev bound in (the rescue's udevd
# is the one running), so it is bound once more.  lsblk reads UUIDs and
# labels from it: genfstab -U's sources and 27generate-fstab's /data UUID.
bko_root=$(get_value new-root)
mountpoint -q "$bko_root/run"
mount --bind /run/udev "$bko_root/run/udev"
unset bko_root
EOF
}
job_scrub_password() {
    cat <<'EOF'
#!/bin/bash
# BackOtter's openkylin-bootstrap.sh, not the installer's: the user's
# password leaves the config copy in the new system's /tmp (= /var/tmp) once
# 21setup-user set it; the installer never deletes that copy.
sed -i '/^password=/d' /tmp/ky-installer.cfg
unset PASSWORD
EOF
}
job_backshot1() {
    cat <<'EOF'
#!/bin/bash
# BackOtter's openkylin-bootstrap.sh, not the installer's: BackShot1's
# additions, in the installer's chroot of the new system (its /etc, /usr and
# /var/lib overlays mounted, as for 18setup-bootloader's apt): openssh-server
# from openKylin's archive (lists and debs in the live root's /run, not
# kept), root's key, the fixed host key, root by key only, ssh and avahi on.
bko_d=/run/bko-openkylin
bko_apt=(-o Dir::Etc::SourceList=$bko_d/apt/sources.list -o Dir::Etc::SourceParts=/nonexistent
         -o Dir::State::Lists=$bko_d/apt/lists -o Dir::Cache::Archives=$bko_d/apt/archives
         -o Dir::Cache::pkgcache= -o Dir::Cache::srcpkgcache=)
test ! -e /usr/sbin/policy-rc.d
printf '#!/bin/sh\nexit 101\n' >/usr/sbin/policy-rc.d
chmod 755 /usr/sbin/policy-rc.d
mkdir -p $bko_d/apt/lists/partial $bko_d/apt/archives/partial
apt-get "${bko_apt[@]}" update
DEBIAN_FRONTEND=noninteractive apt-get "${bko_apt[@]}" install -y openssh-server
rm -f /usr/sbin/policy-rc.d
install -d -m 700 /root/.ssh
install -m 600 $bko_d/keys/authorized_keys /root/.ssh/authorized_keys
install -d -m 755 /etc/ssh/sshd_config.d
printf 'PermitRootLogin prohibit-password\n' >/etc/ssh/sshd_config.d/10-backshot1.conf
ssh-keygen -A
install -m 600 $bko_d/keys/ssh_host_ed25519_key /etc/ssh/ssh_host_ed25519_key
install -m 644 $bko_d/keys/ssh_host_ed25519_key.pub /etc/ssh/ssh_host_ed25519_key.pub
systemctl enable ssh.service avahi-daemon.service
touch $bko_d/backshot1-done
unset bko_d bko_apt
EOF
}

# --- Arguments --------------------------------------------------------------------------
[[ $# -eq 4 ]] || die "$USAGE"
SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
[[ $(basename "$ISO") == "$ISO_NAME" ]] || die "ISO is $(basename "$ISO"), not $ISO_NAME"
[[ $EUID -eq 0 ]] || die "run it as root"
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
[[ -s $ISO ]] || die "no $ISO"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
KEY=$KEYS/disk-passphrase
check_passphrase "$KEY"
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot unshare busybox losetup dd stat cmp od modprobe efibootmgr cryptsetup truncate swapon swapoff; do
    command -v $t >/dev/null || die "this system has no $t"
done
# live_pivot's pivot_root(2) is busybox's applet: the rescue (util-linux
# 2.42, Ubuntu 26.10) has no pivot_root command (rehearsal seven).
grep -qx pivot_root <<<"$(busybox --list 2>/dev/null)" || die "this system's busybox has no pivot_root applet (live_pivot's pivot_root)"
cmdline_ok </proc/cmdline || die "the kernel command line has a word that switches the installer's scripts into another mode: $(cat /proc/cmdline)"
# 10partition-efi's modprobe sm4_generic, in the live root, finds no modules
# for this kernel (its /lib/modules is the live kernel's), and its grep for
# sm4 in /proc/crypto then picks the cipher: SM4 must be loaded already, as
# the live kernel's sm4_generic makes it, or the volume would be AES, not
# what the installer makes on this machine.  sm4_generic gives the cipher
# xts(sm4) needs; af_alg and algif_skcipher, cryptsetup's kernel crypto
# (the live root's OpenSSL backend has no SM4-XTS of its own).
for m in loop squashfs overlay dm_mod dm_crypt xts af_alg algif_skcipher sm4_generic; do modprobe "$m" 2>/dev/null || true; done
sm4=$(kernel_sm4 </proc/crypto) ||
    die "this kernel has no SM4 cipher (/proc/crypto${sm4:+: $(paste -sd ';' - <<<"$sm4")}; modprobe sm4_generic: $(modprobe sm4_generic 2>&1 || true)): the installer would format p3 with AES, not the $CIPHER its live kernel gives"
echo "the kernel's SM4: $(paste -sd ';' - <<<"$sm4")"
# Whether the live root's cryptsetup may use AF_ALG: the value read here is
# the one af_alg_restore puts back (af_alg_relax changes it only for the
# live root's sm4_use and z.sh).  No file: a kernel before 7.3, nothing to
# change.
af_alg_relaxed=
af_alg_restrict=
if [[ -e $AF_ALG_SYSCTL ]]; then
    af_alg_restrict=$(cat "$AF_ALG_SYSCTL") && [[ $af_alg_restrict =~ ^[0-9]+$ ]] ||
        die "AF_ALG: can't read a number from $AF_ALG_SYSCTL (${af_alg_restrict:-nothing})"
fi
af_alg_note "$af_alg_restrict"
# z.sh's do_os_prober removes every device-mapper device it finds.
if compgen -G '/sys/block/dm-*' >/dev/null; then
    die "device-mapper devices are open ($(cd /sys/block && echo dm-*)): the installer's z.sh removes them all; close them first"
fi
sm4_dir=$(mktemp -d)
rc=0
out=$(sm4_use "$sm4_dir") || rc=$?
rm -rf "$sm4_dir"
[[ $rc == 0 ]] || { sed 's/^/  /' <<<"$out" >&2; die "$CIPHER with a $KEY_BITS-bit key doesn't work on this kernel by the rescue's cryptsetup (above): the installer's luksFormat would fail, and nothing here may make p3 AES instead"; }
echo "$CIPHER, $KEY_BITS-bit key: a LUKS2 volume made, opened, written and read back by the rescue's cryptsetup"
[[ -z $out ]] || sed 's/^/  /' <<<"$out"

step "checking $(basename "$ISO")"
[[ $(stat -c %s "$ISO") == "$ISO_BYTES" ]] || die "$ISO is $(stat -c %s "$ISO") bytes, not $ISO_BYTES"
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
part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }
MAP=$(map_name "$DISK")
[[ $(part 3) == "${DISK}p3" || $(part 3) == "${DISK}3" ]] || die "can't name $DISK's partitions"

# The desktop user's password: made once, kept in KEYS_DIR (as GUI input it
# needs two kinds of character: letters and digits).
PWFILE=$KEYS/openkylin-password
if [[ ! -s $PWFILE ]]; then
    letters=$(head -c 512 /dev/urandom | LC_ALL=C tr -dc a-z)
    digits=$(head -c 512 /dev/urandom | LC_ALL=C tr -dc 0-9)
    ((${#letters} >= 12 && ${#digits} >= 4)) || die "too few random characters for the user's password; run again"
    (umask 077; printf '%s%s' "${letters:0:12}" "${digits:0:4}" >"$PWFILE.part")
    mv "$PWFILE.part" "$PWFILE"
    unset letters digits
    echo "made $PWFILE (the user $USERNAME's password)"
fi
check_passphrase "$PWFILE"

# --- The live system: the squashfs under a tmpfs, chrooted into ------------------------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.  The installer's /target and /kylin-sysroot are mounted in
# z.sh's own namespace (live_pivot), which goes when its last process does.
# in_chroot_procs: the processes in the live root, by chroot (live, their
# root under $W) or in z.sh's mount namespace (live_pivot; their root reads
# "/" from here): that namespace's id, in $W/z-ns, and its root the live
# root's overlay (a dead namespace's id may be given to another).
in_chroot_procs() {
    local p r ns=
    [[ -s $W/z-ns ]] && ns=$(cat "$W/z-ns" 2>/dev/null)
    for p in /proc/[0-9]*; do
        r=$(readlink "$p/root" 2>/dev/null) || continue
        if [[ $r == "$W"/* ]] || { [[ -n $ns ]] && [[ $(readlink "$p/ns/mnt" 2>/dev/null) == "$ns" ]] &&
               awk -v o="lowerdir=$W/lower" '$5 == "/" && index($0, o) { f = 1 } END { exit !f }' "$p/mountinfo" 2>/dev/null; }; then
            echo "${p#/proc/}"
        fi
    done
    return 0
}
# stop_procs: what the installer left running in the live root (after z.sh,
# as a live session's reboot would end it), stopped: TERM, then KILL.  So
# z.sh's namespace goes, and with it its mounts of the target.
stop_procs() {
    local pids p
    pids=$(in_chroot_procs)
    [[ -n $pids ]] || return 0
    echo "stopping $(wc -w <<<"$pids") processes left in the live root: $(for p in $pids; do cat "/proc/$p/comm" 2>/dev/null; done | paste -sd ' ' -)"
    # shellcheck disable=SC2086
    kill $pids 2>/dev/null || true
    sleep 2
    pids=$(in_chroot_procs)
    # shellcheck disable=SC2086
    [[ -z $pids ]] || kill -9 $pids 2>/dev/null || true
    return 0
}
# free_loops: detach the loop devices on the ISO and on the squashfs's copy,
# the run's own (it refuses to start while there is one), once the mounts
# on them are gone; one still busy (a lazy unmount) is left to autoclear.
free_loops() {
    local f d
    for f in "$ISO" "${SQUASH:-}"; do
        [[ -n $f && -e $f ]] || continue
        for d in $(losetup -lnO NAME -j "$f" 2>/dev/null); do losetup -d "$d" 2>/dev/null || true; done
    done
    return 0
}
teardown() {
    if findmnt -rn "$W" >/dev/null; then
        stop_procs
        umount -R "$W" 2>/dev/null || umount -R -l "$W" || true
    fi
    free_loops
}
# close_disk: what the installer leaves open on DISK (its swap LV, kylin-vg,
# the LUKS mapping), closed with the live root's tools while it is there:
# every swap on the disk's devices off (swaps_on: by device from /sys,
# whatever path /proc/swaps gives, swapoff given the rescue's node), then
# the VG, then the mapping.  The rescue's own swaps are on no device of the
# disk: left alone.  Says what stays on; never fails (the EXIT trap's too).
close_disk() {
    local s devs run=()
    [[ -n ${L:-} && -x $L/usr/sbin/cryptsetup ]] && findmnt -rn "$L/dev" >/dev/null && run=(live)
    devs=$(disk_devs)
    for s in $(swaps_on "$devs" <"$PROC_SWAPS"); do
        if swapoff "$s"; then echo "$s: swap off"; else echo "couldn't turn the disk's swap $s off" >&2; fi
    done
    s=$(swaps_on "$devs" <"$PROC_SWAPS")
    [[ -z $s ]] || echo "swaps on $DISK still on: $(paste -sd ' ' - <<<"$s")" >&2
    if [[ -e /dev/$VG ]] || [[ -e /dev/mapper/${VG//-/--}-root ]]; then "${run[@]}" vgchange -an "$VG" >/dev/null || true; fi
    if [[ -e /dev/mapper/$MAP ]]; then "${run[@]}" cryptsetup close "$MAP" || true; fi
}
# cleanup, the EXIT trap: af_alg_restrict back first (a no-op if it is
# back already), then what holds the disk (the live root's processes, the
# checks' mounts, its swap), the disk closed, the mounts and loop devices,
# the disk closed again by the rescue's tools if the first try left the
# mapping (a mount the processes held), the rescue's swaps back.  A failed
# restore (af_alg_restrict's, or the rescue's swaps') makes even a clean exit
# fail.
cleanup() {
    local rc=$? af_alg_ok=1
    set +e
    af_alg_restore || af_alg_ok=
    stop_procs
    umount_checks
    close_disk
    teardown
    [[ ! -e /dev/mapper/${MAP:-none} ]] || close_disk
    host_swaps_back
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "openkylin-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
    [[ -n $af_alg_ok || $rc != 0 ]] || exit 1
    [[ -z ${HOST_SWAPS_FAILED:-} || $rc != 0 ]] || exit 3
}
# umount_checks: the checks' read-only views, all on the tmpfs at $C (umount
# -R takes a mount point: rehearsal six's $C was a plain directory, its
# mounts stayed, and kylin-vg with them).
umount_checks() { [[ -z ${C:-} ]] || { umount -R "$C" 2>/dev/null || umount -R -l "$C" 2>/dev/null; } ; true; }
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
[[ ! -e /dev/mapper/$MAP ]] || die "/dev/mapper/$MAP is open already: an earlier run's? cryptsetup close $MAP"
# The squashfs's copy, beside the ISO.  No loop device may be on either yet:
# the ones on them at the end are this run's, and cleanup detaches them.
SQUASH=${ISO%.iso}.filesystem.squashfs
for f in "$ISO" "$SQUASH"; do
    [[ -e $f ]] || continue
    loops=$(losetup -lnO NAME -j "$f" | paste -sd ' ' -)
    [[ -z $loops ]] || die "$f is on loop device $loops already: an earlier run's? (umount it, losetup -d $loops)"
done
C=
L=
# From here every exit, a die or set -e's, undoes the mounts and loop devices.
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-openkylin "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live,check}
dev=$(losetup --find --show --read-only "$ISO")
mount -o ro "$dev" "$W/iso"
grep -qE "^$SQUASH_SHA256 +(\\./|/)?casper/filesystem\\.squashfs\$" "$W/iso/SHA256SUMS" ||
    die "the ISO's SHA256SUMS doesn't give casper/filesystem.squashfs the SHA-256 $SQUASH_SHA256"
# The kernel's view (udf: the whole size; isofs: the size modulo 2^32) is
# only logged: the squashfs is carved from the ISO's bytes.
echo "the kernel shows the ISO as $(findmnt -nro FSTYPE "$W/iso"), with $SQUASH_PATH at $(stat -c %s "$W/iso$SQUASH_PATH") bytes"

step "the squashfs, whole (by its ISO 9660 extent and its superblock, not a mount's view)"
ext=$(squash_extent "$ISO") || exit 1
read -r sq_start sq_bytes sq_rec <<<"$ext"
echo "$SQUASH_PATH: from block $((sq_start / 2048)), $sq_bytes bytes by its superblock (its ISO 9660 record says $sq_rec)"
[[ $sq_bytes == "$SQUASH_BYTES" ]] || die "$SQUASH_PATH's superblock gives $sq_bytes bytes, not $SQUASH_BYTES"
if [[ -f $SQUASH && $(stat -c %s "$SQUASH") == "$SQUASH_BYTES" ]] &&
   [[ $(sha256sum "$SQUASH" | awk '{ print $1 }') == "$SQUASH_SHA256" ]]; then
    echo "$SQUASH: checked"
else
    rm -f "$SQUASH" "$SQUASH.part"
    dd if="$ISO" of="$SQUASH.part" bs=4M iflag=skip_bytes,count_bytes skip="$sq_start" count="$SQUASH_BYTES" conv=fsync status=none ||
        die "couldn't copy the squashfs to $SQUASH.part (7 GiB beside the ISO)"
    sum=$(sha256sum "$SQUASH.part" | awk '{ print $1 }')
    [[ $(stat -c %s "$SQUASH.part") == "$SQUASH_BYTES" && $sum == "$SQUASH_SHA256" ]] ||
        die "the $SQUASH_BYTES bytes from block $((sq_start / 2048)) of the ISO have the SHA-256 $sum, not $SQUASH_SHA256 (SHA256SUMS's)"
    mv "$SQUASH.part" "$SQUASH"
    sync
    echo "$SQUASH: copied from the ISO and checked"
fi
[[ $(holder "$(findmnt -nro SOURCE --target "$SQUASH")") != "$DISK" ]] || die "$SQUASH is on $DISK"
dev=$(losetup --find --show --read-only "$SQUASH")
mount -t squashfs -o ro "$dev" "$W/lower"
SQ=$W/lower L=$W/live
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
if ! grep -qx 'ID=openkylin' "$L/usr/lib/os-release" || ! grep -qx 'VERSION_ID="3.0"' "$L/usr/lib/os-release"; then
    die "the ISO's live root isn't openKylin 3.0"
fi
for f in z.sh k.sh utils autopart-efi.sh prepare/10partition-efi prepare/13mount-target prepare/16copy-basic-filesystem \
         in_chroot/21setup-user in_chroot/27generate-fstab in_chroot/30update-initramfs; do
    [[ -s $L$SCRIPTS/$f ]] || die "the live root has no $SCRIPTS/$f"
done
[[ -s $L/usr/share/kylin-os-installer/ky-installer.cfg ]] || die "the live root has no preseeded ky-installer.cfg"
[[ -d $SQ/sysroot/ostree/repo && -s $SQ/etc/ostree-release ]] || die "the live root has no ostree sysroot (/sysroot, /etc/ostree-release)"
echo "image: $(. "$L/usr/lib/os-release" && echo "$PRETTY_NAME"), $(cat "$W/iso/.disk/info")"
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
printf '%s\n' "$LIVE_CMDLINE" >"$W/cmdline"
mount --bind "$W/cmdline" "$L/proc/cmdline"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
# casper's /cdrom (the medium, with the whole squashfs over the cut one) and
# /rofs (the squashfs).
mkdir -p "$L/cdrom" "$L/rofs"
mount --bind "$W/iso" "$L/cdrom"
mount --bind "$SQUASH" "$L/cdrom/casper/filesystem.squashfs"
mount --bind "$SQ" "$L/rofs"
[[ $(stat -c %s "$L/cdrom/casper/filesystem.squashfs") == "$SQUASH_BYTES" ]] || die "the whole squashfs isn't at the live root's /cdrom"
# The new system's /etc/resolv.conf is a link to /run/systemd/resolve/
# resolv.conf, and its /run the live root's (20setup-chroot): the rescue's
# resolver, for the BackShot1 job's apt.
mkdir -p "$L/run/systemd/resolve"
cat /etc/resolv.conf >"$L/run/systemd/resolve/resolv.conf"
live() { chroot "$L" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C.UTF-8 "$@"; }
# live_pivot CMD...: CMD in the live root as a live session runs it: in a
# mount namespace of its own (unshare, every mount private) whose root is
# the live root, by pivot_root(2), the rescue's tree detached, not by chroot
# (nor unshare --root, a chroot too).  The rescue has no pivot_root command:
# its busybox's applet makes the call, run from the rescue's root before the
# switch; pivot_root(2) moves the calling shell's root and cwd with it.
# The kernel prints a path outside the reader's root (an fd's, a swap's in
# /proc/swaps) from its namespace's root: in a chroot of the live root, a
# swap the installer turns on (13mount-target's swapon of the swap LV) reads
# /run/bko-openkylin/live/dev/dm-N, and genfstab, in the new root's chroot,
# matches only /dev/dm-N (rehearsal six wrote that path into fstab).  Here
# it reads /dev/dm-N, in the namespace and from the rescue alike, and /dm-N
# once the namespace is gone (swaps_on).  The namespace's id goes to
# $W/z-ns (in_chroot_procs).  The same environment as live.
live_pivot() {
    local inner
    inner=$(cat <<'EOF'
set -e
readlink /proc/self/ns/mnt >"$1"
cd "$2"
busybox pivot_root . "${3#/}"
shift 2
exec /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C.UTF-8 \
    /bin/bash -c 'umount -l "$1" && rmdir "$1" && shift && exec "$@"; exit 125' bash "$@"
EOF
)
    rm -f "$W/z-ns"
    mkdir -m 700 "$L$PIVOT_OLD"
    unshare --mount --propagation private -- bash -c "$inner" bash "$W/z-ns" "$L" "$PIVOT_OLD" "$@"
}
for t in parted partprobe cryptsetup pvcreate vgcreate lvcreate mkfs.vfat mkfs.ext4 mkswap rsync ostree chattr lsblk fdisk archdetect sudo; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done
[[ $(live archdetect) == amd64/efi ]] || die "the live root's archdetect says $(live archdetect), not amd64/efi"
# The same volume by the installer's own cryptsetup (2.8.4, OpenSSL), in
# the live root, before the disk is touched.  Its keyslot needs AF_ALG
# xts(sm4) (af_alg_note): no bind or module of the chroot's changes that
# (AF_ALG is a socket; the kernel's module autoload runs outside the chroot;
# dm-crypt works in it, as rehearsal two's format-time check showed).  So
# af_alg_restrict is 0 for this check only (af_alg_relax), and back to its
# value right after it.
mkdir -m 700 "$L/tmp/bko-openkylin-sm4"
rc=0
af_alg_relax "the live root's sm4_use"
out=$(sm4_use /tmp/bko-openkylin-sm4 live) || rc=$?
af_alg_restore || die "AF_ALG: af_alg_restrict didn't go back to $af_alg_restrict after the live root's sm4_use (above)"
rm -rf "$L/tmp/bko-openkylin-sm4"
if [[ $rc != 0 ]]; then
    sed 's/^/  /' <<<"$out" >&2
    case $af_alg_restrict in [1-9]*) echo "  AF_ALG: af_alg_restrict was $af_alg_restrict on this rescue; this script set it to 0 for this check (and sets it to 0 for z.sh, then back to $af_alg_restrict: the user's decision, 2026-12-12), so with AF_ALG xts(sm4) allowed the live root's cryptsetup still failed" >&2 ;; esac
    die "$CIPHER with a $KEY_BITS-bit key doesn't work by the live root's cryptsetup (above): the installer's luksFormat would fail, and nothing here may make p3 AES instead"
fi
echo "$CIPHER, $KEY_BITS-bit key: the same by the live root's cryptsetup"
[[ -z $out ]] || sed 's/^/  /' <<<"$out"
echo "systemd-detect-virt: $(live systemd-detect-virt 2>/dev/null || true) (not read: the layout is the bare-metal one)"
# casper's user, whom 00umount runs gsettings as.
if ! live id -un 1000 >/dev/null 2>&1; then
    live useradd -u 1000 -U -m -s /bin/bash "$LIVE_USER"
fi

step "the installer's config, as the GUI leaves it"
mkdir -p "$L/var/log/installer"
(umask 077; gui_cfg "$PWFILE" "$KEY" "$DISK" "$HOST" "$USERNAME" "$LANGUAGE" "$TZONE" \
    <"$L/usr/share/kylin-os-installer/ky-installer.cfg" >"$L/var/log/installer/ky-installer.cfg")
cfg_keys_ok "$DISK" "$HOST" "$USERNAME" "$LANGUAGE" "$TZONE" <"$L/var/log/installer/ky-installer.cfg" ||
    die "the config isn't what the GUI would leave"
grep -vE '^(encryptyPWD|password)=' "$L/var/log/installer/ky-installer.cfg" | grep -E '^[A-Za-z0-9_-]+=' | sed 's/^/  /'
# Secrets, for the leak checks (one per line, no empty line).
(umask 077; { cat "$KEY"; echo; cat "$PWFILE"; echo; } >"$W/secrets")
# shellcheck disable=SC2329  # used by the traps' callers below
scrub() { grep -avF -f "$W/secrets" || true; }

step "this run's jobs among the installer's; BackShot1's keys and apt sources in the live /run"
job_scrub_passphrase >"$L$SCRIPTS/prepare/11zz-bko-scrub"
job_udev >"$L$SCRIPTS/prepare/20zz-bko-udev"
job_scrub_password >"$L$SCRIPTS/in_chroot/22zz-bko-scrub"
job_backshot1 >"$L$SCRIPTS/in_chroot/98zz-bko-backshot1"
chmod 755 "$L$SCRIPTS/prepare/11zz-bko-scrub" "$L$SCRIPTS/prepare/20zz-bko-udev" "$L$SCRIPTS/in_chroot/22zz-bko-scrub" "$L$SCRIPTS/in_chroot/98zz-bko-backshot1"
# Their places in run_scripts_dir's glob order: each right between the two
# scripts it must come between.
for x in "prepare 10partition-efi-custom 11zz-bko-scrub 12mkfs-log" "prepare 20setup-chroot 20zz-bko-udev 30mkfs-hw-sde" \
         "in_chroot 21setup-user 22zz-bko-scrub 27generate-fstab" "in_chroot 97rsync-license 98zz-bko-backshot1 99remove-packages"; do
    read -r d a j b <<<"$x"
    live bash -c "cd $SCRIPTS/$d && printf '%s\\n' *" | job_placed "$a" "$j" "$b" ||
        die "$d/$j isn't right after $a and before $b in the scripts' order: $(live bash -c "cd $SCRIPTS/$d && echo *")"
done
install -d -m 700 "$L/run/bko-openkylin/keys"
install -m 600 "$KEYS/authorized_keys" "$KEYS/ssh_host_ed25519_key" "$KEYS/ssh_host_ed25519_key.pub" "$L/run/bko-openkylin/keys/"
mkdir -p "$L/run/bko-openkylin/apt"
for s in huanghe huanghe-security huanghe-updates; do
    echo "deb [signed-by=$KEYRING] $ARCHIVE $s main cross pty"
done >"$L/run/bko-openkylin/apt/sources.list"

# --- The erase ------------------------------------------------------------------------
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
for n in $(lsblk -lnpo NAME "$DISK"); do swapoff "$n" 2>/dev/null || true; done
lsblk -lnpo NAME "$DISK" | sort -r | xargs wipefs -aq
# Zero the first 4 MiB and the last 1 MiB (old GPT backup header, signatures).
sectors=$(blockdev --getsz "$DISK")
dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none
blockdev --rereadpt "$DISK" 2>/dev/null || true
udevadm settle

# What autopart-efi.sh will compute here (it runs in the live root, whose
# /proc is this kernel's): checked against what it made, below.
REAL_MIB=$(( $(blockdev --getsize64 "$DISK") / 1024 / 1024 ))
MEM_KB=$(awk '$1 == "MemTotal:" { print $2 }' /proc/meminfo)
lay=$(layout_mib "$REAL_MIB" "$MEM_KB") || die "$DISK ($REAL_MIB MiB) is too small for the installer's layout (autopart-efi.sh exits)"
read -r efi boot backup swap root data <<<"$lay"
echo "layout (MiB, disk $REAL_MIB, MemTotal $MEM_KB kB): ESP $efi, /boot $boot; LVs root $root, data $data, backup $backup, swap $swap"

# --- The installer ----------------------------------------------------------------------
step "the installer: bash z.sh in $SCRIPTS (prepare, in_chroot, after, its tail)"
# The rescue's own swaps off for z.sh (a live session has none: genfstab
# writes every swap /proc/swaps lists), on again as soon as it returns.
host_swaps_off "$PROC_SWAPS"
# af_alg_restrict is 0 for z.sh's run only (10partition-efi's luksFormat and
# luksOpen of p3, by the live root's 2.8.4), back to its value as soon as
# z.sh returns, whatever it returned.  z.sh in its own mount namespace with
# the live root as its root (live_pivot).
t0=$SECONDS
rc=0
af_alg_relax "z.sh (its luksFormat and luksOpen of $(part 3))"
live_pivot bash -c "cd $SCRIPTS && exec bash z.sh" >"$W/z.log" 2>&1 || rc=$?
af_alg_restore || die "AF_ALG: af_alg_restrict didn't go back to $af_alg_restrict after z.sh (above; z.sh exit $rc)"
echo "z.sh: exit $rc after $((SECONDS - t0)) s"
# What the installer left running goes (its namespace and that namespace's
# mounts of the target with it); then the swaps as z.sh left them, and the
# rescue's own on again.
stop_procs
# (The ternary in parentheses: a bare > in print's arguments is a redirection.)
echo "swaps after z.sh: $(tail -n +2 "$PROC_SWAPS" | awk '{ printf "%s%s (%s, priority %s)", (NR > 1 ? "; " : ""), $1, $2, $5 } END { if (!NR) printf "none" }')"
host_swaps_back
if [[ $rc != 0 || ! -e $L/tmp/z-finished-install ]]; then
    echo "-- z.sh's output (last lines):" >&2
    tail -n 15 "$W/z.log" | scrub >&2
    echo "-- kylin-os-installer-detail.log (last lines):" >&2
    tail -n 25 "$L/var/log/installer/kylin-os-installer-detail.log" 2>/dev/null | scrub >&2
    die "the installer's z.sh didn't finish (exit $rc)"
fi
! grep -q '^encryptyPWD=' "$L/tmp/ky-installer.cfg" "$L/var/log/installer/ky-installer.cfg" || die "prepare/11zz-bko-scrub didn't run"
[[ -e $L/run/bko-openkylin/backshot1-done ]] || die "in_chroot/98zz-bko-backshot1 didn't run"
grep -E '^(deploy_hashvalue_root|deploy_hashvalue_backup|os_version_name|part-[a-z]+)=' "$L/tmp/ky-installer.cfg" | sed 's/^/  /'

# --- What it made -----------------------------------------------------------------------
step "the installed system, as the installer left it"
# close_swap: the swap LV, which 13mount-target turned on (:229-232, swapon
# /dev/mapper/kylin--vg-swap) and nothing of the installer's turns off (its
# only swapoff is 00umount's, before; a live session reboots), off: every
# swap on the disk's devices (disk_devs, swaps_on), and none may be left.
# Rehearsal eight's found none: the lsblk that named the disk's devices had
# both --list and --raw, which util-linux 2.41 and later refuse ("mutually
# exclusive arguments"), its error went to /dev/null, and the swap LV stayed
# on to the end.
close_swap() {
    local s devs
    devs=$(disk_devs)
    [[ -n $devs ]] || die "/sys ($SYS_BLOCK) doesn't know $DISK"
    for s in $(swaps_on "$devs" <"$PROC_SWAPS"); do
        swapoff "$s" || die "couldn't turn $s off"
        echo "$s: swap off"
    done
    s=$(swaps_on "$devs" <"$PROC_SWAPS")
    [[ -z $s ]] || die "swaps on $DISK still on: $s"
}
close_swap
lss=$(blockdev --getss "$DISK")
live parted -m -s "$DISK" unit s print >"$W/table" || die "parted can't read $DISK"
table_ok "$lss" <"$W/table" || die "$DISK's table isn't 10partition-efi's: $(tr '\n' ' ' <"$W/table")"
[[ $(blkid -o value -s TYPE "$(part 3)") == crypto_LUKS ]] || die "$(part 3) isn't LUKS"
live cryptsetup luksDump "$(part 3)" >"$W/luksdump"
grep -qE '^Version:\s+2$' "$W/luksdump" || die "$(part 3) isn't LUKS2"
grep -qE "^\s+cipher:\s+$CIPHER$" "$W/luksdump" || die "$(part 3)'s cipher isn't $CIPHER: $(grep -E '^\s+cipher:' "$W/luksdump" | head -n 1)"
grep -qE "^\s+Key:\s+$KEY_BITS (\[bits\]|bits)$" "$W/luksdump" || die "$(part 3)'s volume key isn't $KEY_BITS bits: $(grep -E '^\s+Key:' "$W/luksdump" | paste -sd ';' -)"
# By the rescue's cryptsetup (2.8.7): opening a keyslot decrypts it, which
# the live root's 2.8.4 does only by AF_ALG xts(sm4), refused again now that
# af_alg_restrict is back; 2.8.7 falls back to dm-crypt (its sm4_use above),
# as restore will.
cryptsetup open --test-passphrase --key-file=- "$(part 3)" <"$KEY" || die "$KEY doesn't open $(part 3) (by the rescue's cryptsetup)"
[[ -e /dev/mapper/$MAP ]] || die "the installer didn't leave $(part 3) open as $MAP"
live lvs --noheadings --nosuffix --units m -o lv_name,lv_size "$VG" | awk '{ printf "%s %d\n", $1, $2 }' >"$W/lvs"
p3_mib=$(( $(blockdev --getsize64 "$(part 3)") / 1048576 ))
want_lvs=$(printf 'root %s\ndata %s\nbackup %s\nswap %s\n' "$(lv_mib "$root")" "$(lv_mib "$data")" "$(lv_mib "$backup")" "$(swap_lv_mib "$p3_mib" "$root" "$data" "$backup")")
[[ $(sort "$W/lvs") == "$(sort <<<"$want_lvs")" ]] || die "$VG's LVs aren't autopart-efi.sh's: $(tr '\n' ' ' <"$W/lvs") (want $(tr '\n' ' ' <<<"$want_lvs"))"
lv() { echo "/dev/mapper/${VG//-/--}-$1"; }
for x in "$(part 1):vfat:ESP" "$(part 2):ext4:SYSBOOT" "$(lv root):ext4:SYSROOT" "$(lv data):ext4:DATA" \
         "$(lv backup):ext4:KYLIN-BACKUP" "$(lv swap):swap:SWAP"; do
    IFS=: read -r dev fs label <<<"$x"
    [[ $(blkid -o value -s TYPE "$dev") == "$fs" && $(blkid -o value -s LABEL "$dev") == "$label" ]] ||
        die "$dev isn't $fs labelled $label: $(blkid "$dev")"
done

# A read-only view: the root LV, its deployment with kylin's /etc and /usr
# overlays (the installer's upper dirs as lower layers), the other volumes.
# All below a tmpfs of their own, so that umount -R takes them all.
C=$W/check
mount -t tmpfs -o size=1M,mode=0700 bko-check "$C"
RT=$C/root
mkdir -p "$RT" "$C"/{data,boot,esp,backup,etc,usr}
mount -o ro "$(lv root)" "$RT"
mount -o ro "$(lv data)" "$C/data"
mount -o ro "$(part 2)" "$C/boot"
mount -o ro "$(part 1)" "$C/esp"
mount -o ro "$(lv backup)" "$C/backup"
read -r osname H <<<"$(head -n 1 "$RT/ostree/pkgs/ostree-version.info")"
[[ $osname == "$OS" && $H =~ ^[0-9a-f]{64}\.1$ ]] || die "ostree-version.info says \"$osname $H\""
D=$RT/ostree/deploy/$OS/deploy/$H
OVL=$RT/ostree/pkgs/ovl-$H
[[ -d $D/usr && -d $OVL/etc-ovl/etc-lower && -d $RT/ostree/deploy/$OS/deploy/${H%.1}.0 ]] || die "no deployments $H and ${H%.1}.0 with kylin's overlay dirs"
mount -t overlay overlay -o "ro,lowerdir=$OVL/etc-ovl/etc-lower:$D/etc" "$C/etc"
mount -t overlay overlay -o "ro,lowerdir=$OVL/usr-ovl/usr-lower:$D/usr" "$C/usr"
grep -qx "ID=$OS" "$C/usr/lib/os-release" || die "the deployment isn't openKylin"
[[ $(cat "$C/etc/hostname") == "$HOST" ]] || die "the hostname is $(cat "$C/etc/hostname"), not $HOST"
PARTUUID=$(blkid -o value -s PARTUUID "$(part 3)")
[[ $(grep -v '^\s*#' "$C/etc/crypttab" | grep -v '^\s*$') == "$(crypttab_line "$DISK" "$PARTUUID")" ]] ||
    die "crypttab isn't 10partition-efi's line: $(cat "$C/etc/crypttab")"
# The UUIDs by the rescue's blkid, read from the volumes themselves.
uuids=()
for dev in "$(lv root)" "$(part 2)" "$(part 1)" "$(lv backup)" "$(lv swap)" "$(lv data)"; do
    uuids+=("$(blkid -o value -s UUID "$dev" || true)")
done
fstab_ok "${uuids[@]}" <"$C/etc/fstab" ||
    die "fstab isn't 27generate-fstab's as a live session writes it (UUID= for / ${uuids[0]}, /boot ${uuids[1]}, /boot/efi ${uuids[2]}, /backup ${uuids[3]}, the swap ${uuids[4]}, /data ${uuids[5]}; no other line but /home's and /root's binds): $(grep -v '^#' "$C/etc/fstab" | grep -v '^\s*$' | tr -s ' \t' ' ' | tr '\n' ';')"
grep -q "^$USERNAME:" "$C/etc/passwd" || die "no user $USERNAME"
# BackShot1's additions.
[[ -x $C/usr/sbin/sshd ]] || die "openssh-server isn't installed"
grep -qiE '^\s*Include\s+/etc/ssh/sshd_config\.d/\*\.conf' "$C/etc/ssh/sshd_config" || die "sshd_config doesn't include sshd_config.d"
grep -qx 'PermitRootLogin prohibit-password' "$C/etc/ssh/sshd_config.d/10-backshot1.conf" || die "no 10-backshot1.conf"
for f in ssh_host_ed25519_key ssh_host_ed25519_key.pub; do
    cmp -s "$KEYS/$f" "$C/etc/ssh/$f" || die "/etc/ssh/$f isn't BackShot1's fixed host key"
done
cmp -s "$KEYS/authorized_keys" "$C/data/root/.ssh/authorized_keys" || die "root's authorized_keys (on DATA, /data/root) isn't BackShot1's"
for u in ssh avahi-daemon; do
    [[ -L $C/etc/systemd/system/multi-user.target.wants/$u.service ]] || die "$u.service isn't enabled"
done
[[ ! -e $C/usr/sbin/policy-rc.d ]] || die "the BackShot1 job's policy-rc.d is left"
# No secret in a file: the root LV but the ostree objects and the
# deployments' /usr (hard links to them, the ISO's), the other volumes.
leaks=$(grep -rlaF -f "$W/secrets" --exclude-dir=objects --exclude-dir=usr "$RT" "$C/data" "$C/boot" "$C/esp" "$C/backup" 2>/dev/null || true)
[[ -z $leaks ]] || die "a secret (the disk passphrase or the user's password) is in: $leaks"
echo "no secret in the new system's files"

step "facts"
sed -n 's/^PRETTY_NAME=//p' "$C/usr/lib/os-release"
echo "deployments: $(ls "$RT/ostree/deploy/$OS/deploy" | tr '\n' ' '); kernel: $(ls "$D/usr/lib/modules" | tr '\n' ' ')"
cat "$W/table"
lsblk -o NAME,SIZE,TYPE,FSTYPE,FSVER,LABEL,PARTLABEL "$DISK"
grep -E '^(Version|UUID):|^\s+(cipher|Key|Cipher|PBKDF|Hash|Memory|Time cost|Iterations):' "$W/luksdump" | sort -u
cat "$W/lvs"
grep -v '^#' "$C/etc/fstab"
cat "$C/etc/crypttab"
grep -E '^GRUB_(CMDLINE|DISTRIBUTOR|DISABLE_OS_PROBER)' "$C/etc/default/grub" || true
ls -la "$C/boot" "$C/boot/loader/" 2>/dev/null | head -n 30
cat "$C"/boot/loader/entries/*.conf 2>/dev/null | grep -E '^(title|linux|initrd|options) ' || true
grep -E '^\s*(menuentry|submenu) ' "$C/boot/loader/grub.cfg" 2>/dev/null | head -n 8 || true
(cd "$C/esp" && find . -type f | sort)
grep -E '^MODULES=' "$C/etc/initramfs-tools/initramfs.conf" || true
efibootmgr -v | grep -Ev '^ +(dp|data):' | grep -iE '^Boot(Current|Next|Order)|openkylin'
order=$(efibootmgr | sed -n 's/^BootOrder: //p')
entry=$(efibootmgr -v | awk 'tolower($0) ~ /efi.openkylin.(grub|shim)x64\.efi/ { sub(/^Boot/, "", $1); sub(/\*.*/, "", $1); print $1; exit }')
[[ -n $entry ]] || die "grub-install made no NVRAM entry for \\EFI\\openkylin\\"
[[ ${order%%,*} == "$entry" ]] || die "Boot$entry (openKylin) isn't first in BootOrder: $order"
echo "NVRAM: Boot$entry, first in BootOrder"
mkdir -p /var/log/bko-openkylin-install
scrub <"$W/z.log" >/var/log/bko-openkylin-install/z.log
scrub <"$L/var/log/installer/kylin-os-installer-detail.log" >/var/log/bko-openkylin-install/kylin-os-installer-detail.log 2>/dev/null || true

step "closing: the checks' mounts, $VG, $MAP, the live root"
umount_checks
C=
close_disk
[[ ! -e /dev/mapper/$MAP ]] || die "$MAP is still open"
rm -f "$W/secrets"
teardown
# af_alg_restrict as it was at the start (put back after z.sh; this
# af_alg_restore is a no-op then), checked once more before the trap goes.
af_alg_restore || die "AF_ALG: af_alg_restrict didn't go back to $af_alg_restrict (above)"
[[ -z $af_alg_restrict || $(cat "$AF_ALG_SYSCTL") == "$af_alg_restrict" ]] ||
    die "AF_ALG: $AF_ALG_SYSCTL reads $(cat "$AF_ALG_SYSCTL"), not $af_alg_restrict as at the start"
trap - EXIT
rmdir "$W" 2>/dev/null || true
sync
echo BKO-OPENKYLIN-INSTALL-OK
# The install is good whatever became of the rescue's own swaps; one not
# back as it was (host_swaps_back said which, with "!!!") makes the exit 3.
if [[ -n $HOST_SWAPS_FAILED ]]; then
    echo "!!! openkylin-bootstrap: the install is done, but the rescue's swaps aren't as they were before it (above)" >&2
    exit 3
fi
