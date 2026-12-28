#!/bin/sh
# Install MidnightBSD 4.1.0 on a testbed's internal disk from the FreeBSD
# rescue stick (docs/design/midnightbsd.md, G7), for BackShot1's FreeBSD lane.
# As root (mdo on the stick), from the lane drive's backshot1/midnightbsd/:
#
#   mdo sh /mnt/bs1-backup/backshot1/midnightbsd/midnightbsd-bootstrap.sh \
#       SERIAL LAYOUT /mnt/bs1-backup/backshot1/midnightbsd/media \
#       /mnt/bs1-backup/backshot1/keys HOSTNAME
#
# LAYOUT is zfs (the installer's "Auto (ZFS)") or ufs (its "Auto (UFS)", the
# whole disk, GPT); both boot by UEFI.  SERIAL must be bs1.conf's
# INTERNAL_SERIAL, and it WIPES that disk.  Detached, as
# freebsd-bootstrap.sh: this returns once the checks passed and the install
# started; output in /var/run/backotter/midnightbsd-install.out, exit status
# in midnightbsd-install.exit.
#
# MEDIA_DIR holds MidnightBSD's distribution sets (base.txz, kernel.txz,
# kernel-dbg.txz, lib32.txz...), their MANIFEST and `source`, from
# testvm/midnightbsd/make-dist.sh: no medium of MidnightBSD's installs 4.1.0
# (its 4.1.0 ISOs and its mirror carry 4.0.5's sets), so they are built from
# the 4.1.0 release's commit by the project's own release Makefile.
#
# Why not its installer: MidnightBSD's bsdinstall runs on its own kernel (its
# partition tool asks GEOM for the types mnbsd-ufs, mnbsd-swap and mnbsd-zfs
# by name, which FreeBSD's kernel, the stick's, doesn't know), and the only
# media that boot it are 4.0.5's.  So this does what that installer does,
# step by step, read off its source at the 4.1.0 commit
# (usr.sbin/bsdinstall): the partitions by their type GUIDs, MidnightBSD's
# own zpool, zfs, newfs and newfs_msdos (from base.txz, in a chroot on the
# stick: they run on FreeBSD's kernel), then the sets.  In order:
#
#  1. The sets' SHA-256 against their MANIFEST; the ones it has "on", the
#     installer's own preselection: base, kernel, kernel-dbg and lib32.
#  2. The partitions and file systems:
#     zfs (scripts/zfsboot's defaults): p1 a 260 MiB ESP, /dev/gpt/efiboot0;
#         p2 2 GiB of swap; p3 zroot, lz4, atime off, its datasets.
#     ufs (partedit's wizard, "Entire Disk"): p1 the ESP; p2 / (UFS2, soft
#         updates and their journal); p3 swap, a twentieth of the disk, 4 GiB
#         at most; the sizes rounded as the wizard rounds them.
#  3. The sets, unpacked; loader.efi on the ESP, at efi/midnightbsd/ and
#     efi/boot/ (scripts/bootconfig); fstab, rc.conf, loader.conf,
#     sysctl.conf, mail aliases and entropy (scripts/config, entropy) with
#     the answers a person gets by pressing Enter: sshd, moused, ntpd, mdnsd
#     and crash dumps on, no hardening.
#  4. BackShot1's own, chrooted in the new system: the fixed host key as the
#     only one, root's authorized_keys, root by key alone and its password
#     locked.
#  5. The NVRAM entry, as freebsd-bootstrap.sh makes FreeBSD's: "MidnightBSD"
#     (the installer's label) on the ESP's \efi\midnightbsd\loader.efi, first
#     in BootOrder and BootNext, after deleting the entries labelled FreeBSD,
#     GhostBSD or MidnightBSD that pointed at this disk's partitions before
#     the wipe.  Prints BKO-MIDNIGHTBSD-INSTALL-OK.
#
# Where it differs from what a person at the installer gets:
#  - DHCP on every Ethernet port (ifconfig_DEFAULT), not on the one picked:
#    the machine is reached by its own port or a USB adapter.
#  - /etc/fbreceipt is there and the age verification service is off: what is
#    left once the first boot's questions (rc.d/firstboot: package mirror,
#    age verification, hw-probe, Ravenports, desktop) are answered with no.
#    Unanswered, they hold the boot before sshd starts.
#  - root's shell is /bin/sh, not tcsh: BackShot1's driver sends POSIX sh.
#  - sshd doesn't look the client's name up first (UseDNS no, as
#    ghostbsd-bootstrap.sh).
#  - No user account, and no /var/log/bsdinstall_log.

set -eu
PATH=/sbin:/bin:/usr/sbin:/usr/bin:/usr/local/sbin:/usr/local/bin
export PATH
USAGE="usage: midnightbsd-bootstrap.sh SERIAL LAYOUT MEDIA_DIR KEYS_DIR HOSTNAME"
RUNDIR=/var/run/backotter
OUT=$RUNDIR/midnightbsd-install.out
EXIT=$RUNDIR/midnightbsd-install.exit
PIDF=$RUNDIR/midnightbsd-install.pid
W=/tmp/bko-bs1-midnight
# MidnightBSD's own tools (part of base.txz, on a tmpfs), and in its /mnt the
# new system, where its installer has it too (BSDINSTALL_CHROOT).
T=$W/tools
N=$T/mnt
MARKER=/.disk/backotter.json
LABEL=MidnightBSD
# The entries an earlier install on this disk left: this one's, and the
# lane's others'.
OLD_LABELS=FreeBSD,GhostBSD,MidnightBSD
VERSION=4.1.0
# GPT partition types (sys/sys/disk/gpt.h), which FreeBSD's gpart has no
# names for.
SWAP_TYPE='!85d5e45b-237c-11e1-b4b3-e89a8f7fc3a7'
UFS_TYPE='!0394ef8b-237e-11e1-b4b3-e89a8f7fc3a7'
ZFS_TYPE='!85d5e45d-237c-11e1-b4b3-e89a8f7fc3a7'

die() { echo "midnightbsd-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# --- shared with freebsd-bootstrap.sh, word for word (test_bs1_bootstrap_bsd.py)
ident() {
    diskinfo -v "/dev/$1" 2>/dev/null | sed -n 's/^[[:space:]]*\([^[:space:]#][^[:space:]]*\)[[:space:]]*# Disk ident\..*/\1/p' | head -n 1
}
# The disk and every partition, slice and BSD partition of it.
providers() {
    # shellcheck disable=SC2010
    ls /dev | grep -E "^$1((p|s)[0-9]+[a-h]?)?\$" || true
}
umass() {
    camcontrol devlist -v 2>/dev/null | awk -v d="$1" '
        /^scbus/ { u = ($3 ~ /^umass-sim/); next }
        u && match($0, /\([^()]*\)$/) { n = split(substr($0, RSTART + 1, RLENGTH - 2), p, ","); for (i = 1; i <= n; i++) if (p[i] == d) f = 1 }
        END { exit !f }'
}
# disk_of DEV: the whole disk under DEV (a label, a partition, a .eli).
disk_of() {
    p=${1#/dev/}
    p=${p%.eli}
    case $p in
    */*) p=$(glabel status -s 2>/dev/null | awk -v l="$p" '$1 == l { print $3; exit }'); p=${p%.eli} ;;
    esac
    for d in $(sysctl -n kern.disks); do
        if [ "$p" = "$d" ] || echo "$p" | grep -Eq "^$d((p|s)[0-9]+[a-h]?)\$"; then echo "$d"; return 0; fi
    done
}
# entries_on GUIDS [LABELS]: the boot entries labelled one of LABELS (a
# comma-separated list; $LABEL without one) whose HD() node names one of
# GUIDS (lower case, one per line, in a file).
entries_on() {
    efibootmgr -v 2>/dev/null | awk -v ls="${2:-$LABEL}" -v f="$1" '
        BEGIN { while ((getline g <f) > 0) if (g != "") want[g] = 1; nl = split(ls, lab, ",") }
        match($0, /^[+ ]?Boot[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][* ] /) {
            n = toupper(substr($0, RSTART + RLENGTH - 6, 4))
            d = substr($0, RSTART + RLENGTH)
            ok = 0
            for (i = 1; i <= nl; i++) { l = lab[i]; if (index(d, l " ") == 1 && substr(d, length(l) + 2) ~ /^[A-Za-z]+\(/) ok = 1 }
            if (!ok) next
            h = tolower(d)
            if (match(h, /hd\([0-9]+,gpt,[0-9a-f-]+/)) {
                g = substr(h, RSTART, RLENGTH); sub(/.*,/, "", g)
                if (g in want) print n
            }
        }'
}
# entry_label N: Boot N's label (its description's first word).
entry_label() {
    efibootmgr -v 2>/dev/null | sed -n "s/^[+ ]\{0,1\}Boot$1[* ] \([^ ]*\) .*/\1/p" | head -n 1
}
# clear_part P: what the last install left on its partition P, before the
# new layout's partitions are laid over it: ZFS labels and GELI metadata
# (zfsboot trips on them), then P's first 2 MiB, where FAT's boot sector,
# UFS's superblock and ZFS's first labels are.  A stale one under a new
# partition that holds no file system still reads as one (fstyp -u): `ufs`
# lays its swap at sector 40, over `zfs`'s ESP, and the preflight's coverage
# check then stopped on an unmounted msdosfs there (F7).
clear_part() {
    case $(fstyp -u "/dev/$1" 2>/dev/null || true) in
    zfs) zpool labelclear -f "/dev/$1" && echo "  $1: ZFS labels cleared" ;;
    geli) geli clear "/dev/$1" && echo "  $1: GELI metadata cleared" ;;
    esac
    if dd if=/dev/zero of="/dev/$1" bs=1m count=2 2>/dev/null; then echo "  $1: its first 2 MiB zeroed"; else echo "  $1: its first 2 MiB not all zeroed (smaller?)"; fi
}
part_guids() { gpart list "$1" 2>/dev/null | awk '$1 == "rawuuid:" { print tolower($2) }'; }
# --- end of the shared part

# mounts_under DIR: the mount points at or under DIR, deepest first.
mounts_under() {
    mount -p 2>/dev/null | awk -v m="$1" '$2 == m || index($2, m "/") == 1 { print $2 }' | sort -r
}
# installed_name DISK: what MidnightBSD's kernel calls the stick's DISK: an
# NVMe disk is nvd(4)'s there (hw.nvme.use_nvd is 1), nda(4)'s here.
installed_name() {
    case $1 in nda[0-9]*) echo "nvd${1#nda}" ;; *) echo "$1" ;; esac
}
# sets_on MANIFEST: the sets the installer has selected when it asks (the
# sixth column), base and kernel first, as it unpacks them.
sets_on() {
    awk -F'\t' '$6 == "on" { print ($1 == "base.txz" ? 1 : $1 == "kernel.txz" ? 2 : 3), $1 }' "$1" | sort -s -n -k 1,1 | cut -d' ' -f2
}
# sets_ok DIR: every set that is on is there, with its MANIFEST's SHA-256.
sets_ok() {
    for s in $(sets_on "$1/MANIFEST"); do
        want=$(awk -F'\t' -v s="$s" '$1 == s { print $2 }' "$1/MANIFEST")
        got=$(sha256 -q "$1/$s") || return 1
        [ "$got" = "$want" ] || { echo "$1/$s's SHA-256 is $got, MANIFEST says $want"; return 1; }
        echo "  $s: $got, as MANIFEST says"
    done
}
# rounded BYTES: BYTES as the partition editor's wizard writes a size and
# reads it back (humanize_number in 7 characters, then expand_number): to the
# nearest unit that leaves four digits at most, 476 GB or 1638 MB.
rounded() {
    b=$1 r=0 u=1
    while [ "$b" -ge 10000 ] || { [ "$b" -eq 9999 ] && [ "$r" -ge 512 ]; }; do
        r=$((b % 1024)) b=$((b / 1024)) u=$((u * 1024))
    done
    echo $(((b + (r + 512) / 1024) * u))
}
# up N ALIGN: N rounded up to a multiple of ALIGN.
up() { echo $((($1 + $2 - 1) / $2 * $2)); }
# ufs_table FIRST COUNT STRIPE: where the wizard puts the ESP, / and swap on
# an empty GPT whose COUNT free 512-byte sectors begin at FIRST, on a disk of
# STRIPE bytes (0: none): "START SIZE" of each, in sectors
# (wizard_makeparts, add_boot_partition and gpart_create).
ufs_table() {
    st=${3:-0}
    al=$st
    [ "$al" -gt 0 ] || al=512
    while [ $((al % 4096)) -ne 0 ]; do al=$((al * 2)); done
    al=$((al / 512))
    end=$(($1 + $2)) start=$(up "$1" $al) esp=532480
    avail=$(((end - start) * 512))
    swap=$((avail / 20))
    [ "$swap" -le 4294967296 ] || swap=4294967296
    size=$(($(rounded $((avail - swap - 1048576))) / 512))
    [ "$size" -le $((end - start)) ] || size=$((end - start))
    echo "$start $esp"
    root=$((start + esp))
    [ "$st" -lt 512 ] || root=$(up $root $((st / 512)))
    size=$((size - (esp * 512 + st) / 512))
    echo "$root $size"
    start=$(up $((root + size)) $al)
    swap=$(($(rounded $swap) / 512))
    [ "$swap" -le $((end - start)) ] || swap=$((end - start))
    echo "$start $swap"
}

# down: the new system and the tools' chroot, unmounted; safe to run twice,
# and after a failure.
down() {
    for m in $(mounts_under "$N"); do
        # (zroot's own go with the pool's export.)
        ! mount -p | awk -v m="$m" '$2 == m && $3 == "zfs" { f = 1 } END { exit !f }' || continue
        umount "$m" || umount -f "$m" || echo "  $m: umount failed"
    done
    if zpool list -H -o name zroot >/dev/null 2>&1; then
        zpool export zroot || zpool export -f zroot || echo "  zroot: export failed"
    fi
    for m in $(mounts_under "$T"); do umount "$m" || umount -f "$m" || echo "  $m: umount failed"; done
    [ -n "$(mounts_under "$T")" ] || rmdir "$T" 2>/dev/null || true
}

# ---------------------------------------------------------------------------
# The install itself, detached: --run DISK LAYOUT HOSTNAME MEDIA_DIR
if [ "${1:-}" = --run ]; then
    DISK=$2 LAYOUT=$3 HOST=$4 MEDIA=$5
    INST=$(installed_name "$DISK")
    rc=1
    # (Never rm -rf of $T: a mount left there could be the new system.)
    trap 'set +e; rm -rf "$W/keys"; down; echo "$rc" >"$W/rc"' EXIT
    umask 022

    step "the sets ($MEDIA)"
    sed 's/^/  /' "$MEDIA/source"
    sets_ok "$MEDIA" || exit 1
    SETS=$(sets_on "$MEDIA/MANIFEST")

    step "MidnightBSD's own zpool, zfs and newfs, from base.txz ($T)"
    mkdir -p "$T"
    mount -t tmpfs tmpfs "$T"
    tar -xpf "$MEDIA/base.txz" --numeric-owner -C "$T" ./bin ./sbin ./lib ./libexec ./etc ./usr/lib ./usr/bin/env ./usr/bin/basename ./usr/share/zfs
    mkdir -p "$T/dev" "$T/tmp" "$N"
    mount -t devfs devfs "$T/dev"
    t() { chroot "$T" /usr/bin/env -i PATH=/sbin:/bin:/usr/sbin:/usr/bin HOME=/ "$@"; }
    v=$(t /bin/midnightbsd-version -u)
    [ "$v" = "$VERSION" ] || { echo "base.txz is MidnightBSD $v, not $VERSION"; exit 1; }
    [ "$LAYOUT" != zfs ] || { kldload -n zfs; t zfs version | sed 's/^/  /'; }

    step "clearing what the last install left on $DISK"
    for p in $(providers "$DISK"); do
        [ "$p" = "$DISK" ] || clear_part "$p"
    done
    gpart destroy -F "$DISK" 2>/dev/null || true
    ! zpool labelclear -f "/dev/$DISK" 2>/dev/null || echo "  $DISK: ZFS labels cleared"
    dd if=/dev/zero of="/dev/$DISK" bs=1m count=1 2>/dev/null

    step "the partitions and file systems ($LAYOUT on $DISK, $INST once installed)"
    gpart create -s gpt "$DISK"
    fstab=$W/fstab
    if [ "$LAYOUT" = zfs ]; then
        # zfsboot: zfs_create_diskpart and zfs_create_boot.
        gpart add -a 4k -l efiboot0 -t efi -s 260M "$DISK"
        gpart add -a 1m -l swap0 -t "$SWAP_TYPE" -s 2g "$DISK"
        gpart add -a 1m -l zfs0 -t "$ZFS_TYPE" "$DISK"
        t newfs_msdos "/dev/${DISK}p1" | head -n 2
        line() { printf '%s\t\t%s\t%s\t%s\t\t%s\t%s\n' "$@" >>"$fstab"; }
        : >"$fstab"
        line "# Device" Mountpoint FStype Options Dump "Pass#"
        line /dev/gpt/efiboot0 /boot/efi msdosfs rw 2 2
        line "/dev/${INST}p2" none swap sw 0 0
        zpool labelclear -f "/dev/${DISK}p3" 2>/dev/null || true
        ashift0=$(sysctl -n vfs.zfs.vdev.min_auto_ashift)
        sysctl vfs.zfs.vdev.min_auto_ashift=12 >/dev/null
        t zpool create -o altroot=/mnt -O compress=lz4 -O atime=off -m none -f zroot "${DISK}p3" || { echo "zpool create failed"; exit 1; }
        sysctl vfs.zfs.vdev.min_auto_ashift="$ashift0" >/dev/null
        ds() { d=$1; shift; t zfs create "$@" "zroot$d" || { echo "zfs create zroot$d failed"; exit 1; }; }
        ds /ROOT -o mountpoint=none
        ds /ROOT/default -o mountpoint=/
        ds /tmp -o mountpoint=/tmp -o exec=on -o setuid=off
        ds /usr -o mountpoint=/usr -o canmount=off
        ds /usr/home
        ds /usr/mports -o setuid=off
        ds /usr/src
        ds /var -o mountpoint=/var -o canmount=off
        ds /var/audit -o exec=off -o setuid=off
        ds /var/crash -o exec=off -o setuid=off
        ds /var/log -o exec=off -o setuid=off
        ds /var/mail -o atime=on
        ds /var/tmp -o setuid=off
        t zfs set mountpoint=/zroot zroot
        mkdir -p "$N/tmp" "$N/var/tmp"
        chmod 1777 "$N/tmp" "$N/var/tmp"
        t zpool set bootfs=zroot/ROOT/default zroot
        # From outside the chroot: the kernel writes the file by its path.
        mkdir -p "$N/boot/zfs"
        zpool set cachefile="$N/boot/zfs/zpool.cache" zroot
        t zfs set canmount=noauto zroot/ROOT/default
        esp=${DISK}p1
    else
        # partedit's wizard, by the table it would make.
        # shellcheck disable=SC2046
        set -- $(gpart show "$DISK" | awk '$1 == "=>" { print $2, $3 }')
        # shellcheck disable=SC2046
        set -- $(ufs_table "$1" "$2" "$(diskinfo "$DISK" | awk '{ print $5 }')")
        if [ $# -ne 6 ] || [ "$4" -lt 16777216 ]; then echo "$DISK is too small: / would be $((${4:-0} / 2048)) MiB"; exit 1; fi
        gpart add -b "$1" -s "$2" -t efi "$DISK"
        gpart add -b "$3" -s "$4" -t "$UFS_TYPE" "$DISK"
        gpart add -b "$5" -s "$6" -t "$SWAP_TYPE" "$DISK"
        t newfs_msdos -F 32 -c 1 "/dev/${DISK}p1" | head -n 2
        t newfs -U -j "/dev/${DISK}p2" | grep -v '^ ' || { echo "newfs failed"; exit 1; }
        [ "$(fstyp "/dev/${DISK}p2")" = ufs ] || { echo "newfs made no UFS on ${DISK}p2"; exit 1; }
        mount -t ufs "/dev/${DISK}p2" "$N"
        {
            printf '# Device\tMountpoint\tFStype\tOptions\tDump\tPass#\n'
            printf '%s\t%s\t\t%s\t%s\t%d\t%d\n' "/dev/${INST}p2" / ufs rw 1 1 \
                "/dev/${INST}p1" /boot/efi msdosfs rw 2 2 "/dev/${INST}p3" none swap sw 0 0
        } >"$fstab"
        esp=${DISK}p1
    fi
    mkdir -p "$N/boot/efi"
    mount -t msdosfs "/dev/$esp" "$N/boot/efi"
    gpart show -l "$DISK"

    # (Not /boot/efi: FAT takes no owner, which tar would call an error.)
    for s in $SETS; do
        step "unpacking $s"
        tar -xpf "$MEDIA/$s" --numeric-owner --exclude boot/efi -C "$N"
    done
    mkdir -p "$N/dev"
    mount -t devfs devfs "$N/dev"

    step "the loader and the configuration"
    mkdir -p "$N/boot/efi/efi/midnightbsd" "$N/boot/efi/efi/boot"
    cp "$N/boot/loader.efi" "$N/boot/efi/efi/midnightbsd/loader.efi"
    cp "$N/boot/loader.efi" "$N/boot/efi/efi/boot/bootx64.efi"
    cat "$fstab" >"$N/etc/fstab"
    {
        echo "hostname=\"$HOST\""
        echo 'ifconfig_DEFAULT="DHCP"'
        for s in sshd moused ntpd mdnsd; do echo "${s}_enable=\"YES\""; done
        echo '# Set dumpdev to "AUTO" to enable crash dumps, "NO" to disable'
        echo 'dumpdev="AUTO"'
        [ "$LAYOUT" != zfs ] || echo 'zfs_enable="YES"'
    } >"$N/etc/rc.conf"
    : >"$N/boot/loader.conf"
    if [ "$LAYOUT" = zfs ]; then
        echo 'vfs.zfs.vdev.min_auto_ashift=12' >>"$N/etc/sysctl.conf"
        cat >"$N/boot/loader.conf" <<'EOF'
kern.geom.label.disk_ident.enable="0"
kern.geom.label.gptid.enable="0"
cryptodev_load="YES"
zfs_load="YES"
EOF
    fi
    chroot "$N" /usr/bin/newaliases >/dev/null 2>&1 || echo "  (newaliases failed: ignored, as the installer does)"
    for i in /entropy /boot/entropy; do
        (umask 077; dd if=/dev/random of="$N$i" bs=4096 count=1 2>/dev/null)
    done

    step "BackShot1's way in"
    mkdir -m 700 "$N/tmp/bko-bs1-keys"
    cp "$W"/keys/* "$N/tmp/bko-bs1-keys/"
    cat >"$N/tmp/bko-post.sh" <<'EOF'
#!/bin/sh
# BackShot1's post-install (midnightbsd-bootstrap.sh), chrooted in the new
# system.
set -e
k=/tmp/bko-bs1-keys
trap 'rm -rf "$k" /tmp/bko-post.sh' EXIT
# The answers to the first boot's questions, and its receipt.
sysrc aged_enable=NO
touch /etc/fbreceipt
# sshd with the fixed host key alone (rc.d/sshd makes every enabled type that
# is missing), root by key and never by password.
sysrc sshd_rsa_enable=NO sshd_ecdsa_enable=NO
pw usermod root -h - -s /bin/sh
install -d -m 700 /root/.ssh
install -m 600 "$k/authorized_keys" /root/.ssh/authorized_keys
install -m 600 "$k/ssh_host_ed25519_key" /etc/ssh/ssh_host_ed25519_key
install -m 644 "$k/ssh_host_ed25519_key.pub" /etc/ssh/ssh_host_ed25519_key.pub
# The first setting in the file wins; above any Match block.
{
    printf '%s\n' '# BackShot1 (midnightbsd-bootstrap.sh)' 'PermitRootLogin prohibit-password' 'UseDNS no' ''
    cat /etc/ssh/sshd_config
} >/etc/ssh/sshd_config.bko
cat /etc/ssh/sshd_config.bko >/etc/ssh/sshd_config
rm -f /etc/ssh/sshd_config.bko
/usr/sbin/sshd -t
echo "post-install: /etc/fstab:"
sed 's/^/  /' /etc/fstab
EOF
    chroot "$N" /usr/bin/env -i PATH=/sbin:/bin:/usr/sbin:/usr/bin HOME=/root TMPDIR=/tmp /bin/sh /tmp/bko-post.sh ||
        { echo "the post-install script failed"; exit 1; }
    rm -rf "$W/keys"
    [ ! -e "$N/tmp/bko-bs1-keys" ] || { echo "the keys are still in the new system's /tmp"; exit 1; }
    # The new system's kernel and userland, by the new system.
    v=$(chroot "$N" /bin/midnightbsd-version -ku | sort -u | tr '\n' ' ')
    [ "$v" = "$VERSION " ] || { echo "the installed kernel and userland are \"$v\", not $VERSION"; exit 1; }

    step "the new system unmounted"
    down
    [ -z "$(mounts_under "$T")" ] || { echo "still mounted under $T: $(mounts_under "$T" | tr '\n' ' ')"; exit 1; }
    if mount -p | awk '{ print $1 }' | while read -r s; do [ "$(disk_of "$s")" != "$DISK" ] || exit 1; done; then :; else
        echo "something of $DISK is still mounted after the install:"; mount -p; exit 1
    fi
    if [ "$LAYOUT" = ufs ]; then fsck_ffs -n "/dev/${DISK}p2" | tail -n 2; fi

    step "the NVRAM entry"
    mkdir -p "$W/esp"
    mount -t msdosfs -o ro "/dev/$esp" "$W/esp"
    loader=$W/esp/efi/midnightbsd/loader.efi
    if [ ! -s "$loader" ]; then umount "$W/esp"; echo "no efi/midnightbsd/loader.efi on $esp"; exit 1; fi
    for n in $(entries_on "$W/stale-guids" "$OLD_LABELS"); do
        echo "  deleting Boot$n, the last install's $(entry_label "$n") entry on $DISK"
        efibootmgr -B -b "$n" >/dev/null
    done
    efibootmgr -v 2>/dev/null | sed -n 's/^[+ ]\{0,1\}Boot\([0-9A-Fa-f]\{4\}\).*/\1/p' | sort >"$W/before"
    if ! efibootmgr --create --activate --label "$LABEL" --loader "$loader" >/dev/null; then
        umount "$W/esp"; echo "efibootmgr --create failed"; exit 1
    fi
    umount "$W/esp"
    rmdir "$W/esp"
    part_guids "$DISK" >"$W/new-guids"
    new=$(entries_on "$W/new-guids" | sort | comm -13 "$W/before" - | head -n 1)
    [ -n "$new" ] || { echo "efibootmgr made no $LABEL entry on $esp"; efibootmgr -v; exit 1; }
    efibootmgr -n -b "$new" >/dev/null
    efibootmgr -v | grep -E "^(BootNext|BootOrder|[+ ]?Boot$new)" || true
    echo "NVRAM: Boot$new $LABEL, BootNext"
    echo BKO-MIDNIGHTBSD-INSTALL-OK
    rc=0
    exit 0
fi

# ---------------------------------------------------------------------------
# The checks, in the foreground, then the start.
SERIAL=${1:?$USAGE}
LAYOUT=${2:?$USAGE}
MEDIA=${3:?$USAGE}
KEYS=${4:?$USAGE}
HOST=${5:?$USAGE}
[ $# -eq 5 ] || die "$USAGE"

[ "$(uname -s)" = FreeBSD ] || die "this is $(uname -s), not FreeBSD"
[ "$(id -u)" -eq 0 ] || die "run it as root (mdo)"
[ -e "$MARKER" ] || die "no $MARKER: this isn't the FreeBSD rescue stick"
[ "$(sysctl -n machdep.bootmethod)" = UEFI ] || die "the stick wasn't booted by UEFI: the install is UEFI's"
case $LAYOUT in zfs | ufs) ;; *) die "LAYOUT is zfs or ufs, not \"$LAYOUT\"" ;; esac
echo "$HOST" | grep -Eq '^[a-z0-9][a-z0-9-]*$' || die "HOSTNAME \"$HOST\" isn't a plain host name"
case $MEDIA in /*) ;; *) die "MEDIA_DIR must be an absolute path" ;; esac
case $MEDIA/ in "$W"/*) die "MEDIA_DIR is under $W, this run's directory" ;; esac
[ -s "$MEDIA/MANIFEST" ] || die "no distribution sets in $MEDIA (MANIFEST, source): make-dist.sh's output (README, MidnightBSD)"
[ -s "$MEDIA/source" ] || die "no $MEDIA/source, make-dist.sh's word on what the sets are"
grep -qx "version $VERSION" "$MEDIA/source" || die "$MEDIA/source doesn't say \"version $VERSION\""
sets=$(sets_on "$MEDIA/MANIFEST")
for s in base.txz kernel.txz; do echo "$sets" | grep -qx "$s" || die "$MEDIA/MANIFEST has no $s"; done
for s in $sets; do [ -s "$MEDIA/$s" ] || die "no $MEDIA/$s, which MANIFEST lists"; done
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do [ -s "$KEYS/$f" ] || die "no $KEYS/$f"; done
for t in chroot zpool tar sha256 daemon efibootmgr gpart fstyp diskinfo camcontrol kldload; do
    command -v $t >/dev/null || die "this system has no $t"
done

HERE=$(cd "$(dirname "$0")" && pwd)
BS1=$(dirname "$HERE")
if [ ! -s "$BS1/bs1.conf" ] || [ ! -s "$BS1/bs1-lane" ]; then
    die "no bs1.conf and bs1-lane in $BS1: run it from the lane drive's backshot1/midnightbsd/"
fi
INTERNAL_SERIAL=$(sh -c '. "$1"; echo "${INTERNAL_SERIAL:-}"' sh "$BS1/bs1.conf")
[ -n "$INTERNAL_SERIAL" ] || die "$BS1/bs1.conf has no INTERNAL_SERIAL"
[ "$SERIAL" = "$INTERNAL_SERIAL" ] || die "SERIAL $SERIAL isn't bs1.conf's INTERNAL_SERIAL ($INTERNAL_SERIAL)"
# D3: every disk here is the internal disk, the lane drive or the stick.
sh "$BS1/bs1-lane" guard --lane || die "the guard refused: nothing done"

DISK='' n=0
for d in $(sysctl -n kern.disks); do
    case $d in cd[0-9]*) continue ;; esac
    if [ "$(ident "$d")" = "$SERIAL" ]; then DISK=$d; n=$((n + 1)); fi
done
[ "$n" -eq 1 ] || die "$n disks have ident $SERIAL"
! umass "$DISK" || die "$DISK ($SERIAL) is a USB disk: the internal disk isn't"

# Nothing in use that this would take down.
if [ -s "$PIDF" ] && kill -0 "$(cat "$PIDF")" 2>/dev/null; then die "an install is running already (pid $(cat "$PIDF"))"; fi
mount -p | while read -r src _; do
    case $src in /dev/*) [ "$(disk_of "$src")" != "$DISK" ] || die "$src (on $DISK) is mounted" ;; esac
done
swapctl -l 2>/dev/null | awk 'NR > 1 { print $1 }' | while read -r s; do
    [ "$(disk_of "$s")" != "$DISK" ] || die "$s (on $DISK) is a swap in use"
done
pools=$(zpool list -H -o name 2>/dev/null || true)
[ -z "$pools" ] || die "ZFS pools are imported ($(echo "$pools" | tr '\n' ' ')): export them first"
elis=$(geli status -s 2>/dev/null | awk '{ print $1 }' | tr '\n' ' ')
[ -z "$elis" ] || die "GELI providers are attached ($elis): detach them first"
[ -z "$(mounts_under "$W")" ] || die "something is mounted under $W (an earlier run's): $(mounts_under "$W" | tr '\n' ' ')"

echo "MidnightBSD $VERSION from $MEDIA"
echo "the disk to ERASE: /dev/$DISK ($SERIAL)"
diskinfo -v "$DISK" | grep -E '# (mediasize in bytes|Disk descr\.|Disk ident\.|Attachment)'
gpart show -l "$DISK" 2>/dev/null || echo "  (no partition table)"

# This run's directory, in the stick's /tmp (a tmpfs): the keys, this
# script's copy, the disk's partition GUIDs before the wipe.
rm -rf "$W"
mkdir -m 700 "$W" "$W/keys"
cp "$0" "$W/midnightbsd-bootstrap.sh"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do
    cp "$KEYS/$f" "$W/keys/$f"
done
chmod 600 "$W"/keys/*
part_guids "$DISK" >"$W/stale-guids"

mkdir -p "$RUNDIR"
chmod 700 "$RUNDIR"
rm -f "$EXIT"
: >"$OUT"
# shellcheck disable=SC2016
daemon -o "$OUT" -p "$PIDF" /bin/sh -c '
    w=$1 exitf=$2; shift 2
    rm -f "$w/rc"
    /bin/sh "$w/midnightbsd-bootstrap.sh" --run "$@"
    rc=$?
    [ ! -s "$w/rc" ] || rc=$(cat "$w/rc")
    rm -rf "$w/keys"
    echo "$rc" >"$exitf"' sh "$W" "$EXIT" "$DISK" "$LAYOUT" "$HOST" "$MEDIA" </dev/null >/dev/null 2>&1 ||
    die "daemon couldn't start the install"
echo "started: output in $OUT, exit status in $EXIT once it ends"
