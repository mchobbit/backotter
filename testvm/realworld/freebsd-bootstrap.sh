#!/bin/sh
# Install FreeBSD on a real machine from the FreeBSD rescue stick, with
# FreeBSD's own installer (`bsdinstall script`), from the memstick's pkgbase
# repository staged on BackShot1's lane drive (docs/design/freebsd-bs1.md,
# "The install", D6).  As root (mdo), on the stick, over SSH:
#
#   freebsd-bootstrap.sh [--release R] SERIAL LAYOUT MEDIA_DIR KEYS_DIR HOSTNAME
#
#   --release  the FreeBSD release MEDIA_DIR's repository holds: 15.2 (the
#              default since 2026-12-19) or 15.1; refused unless
#              MEDIA_DIR/offline has its FreeBSD-runtime-R.pkg.  The
#              installer itself is the stick's
#              (its bsdinstall, zfsboot, pkg and kernel: 15.1's on the lane's
#              stick, whichever release is installed); the release picks the
#              packages, and which of the repairs below apply (REPAIRS)
#   SERIAL     the one disk to ERASE, by its FreeBSD ident (diskinfo -v,
#              "Disk ident."); it must be bs1.conf's INTERNAL_SERIAL
#   LAYOUT     zfs        ESP, 8 GiB swap, pool zroot (BE zroot/ROOT/default)
#              ufs        ESP, 8 GiB swap, UFS /
#              zfs-geli   zfs on GELI (GELIBOOT: the loader asks for the
#                         passphrase at boot), swap onetime-encrypted; the
#                         passphrase is KEYS_DIR/disk-passphrase's bytes,
#                         answered to the installer by bsddialog-bs1
#              zfs-bootpool-geli
#                         zfs-geli with the installer's boot pool
#                         (ZFSBOOT_BOOT_POOL, 2 GiB): ESP, a plain pool
#                         bootpool for /boot, swap onetime-encrypted, zroot
#                         on GELI made without GELIBOOT (geli init -b),
#                         keyed by the passphrase and /boot/encryption.key
#                         (loader.conf's geli_PROV_keyfile0_*); loader.lua
#                         asks "GELI Passphrase:" until bs1-adopt's family F
#                         (bs1-luks, D7) reads it from the lane drive; the
#                         ESP's fstab entry is made "late" (below)
#   MEDIA_DIR  the memstick's usr/freebsd-packages (offline/, the repository
#              the install takes every package from): the lane drive's
#              backshot1/freebsd/media-15.2 (15.2's: TOOLS_DIR/freebsd/media-15.2,
#              staged), or backshot1/freebsd/media (15.1's, with --release 15.1)
#   KEYS_DIR   authorized_keys (root's login) and ssh_host_ed25519_key{,.pub}
#              (the fixed host key): the lane drive's backshot1/keys
#   HOSTNAME   the installed system's host name (BackShot1's: a100)
#
# It refuses unless this is the FreeBSD rescue stick booted by UEFI, D3's
# guard (bs1-lane guard --lane, by the bs1.conf beside backshot1/'s scripts)
# passes, exactly one disk has ident SERIAL and it is no USB disk, and nothing
# is in use that the installer would take down: a mount or swap on that disk,
# any imported ZFS pool or attached GELI provider (zfsboot exports and
# detaches them all, and destroys a pool named zroot).  The checks run in the
# foreground; then the install runs detached (daemon(8) around script(1),
# whose terminal bsdinstall's dialogs want), so a dropped SSH session doesn't
# stop it halfway: its output in /var/run/backotter/freebsd-install.out, its
# exit status in freebsd-install.exit there once it ends (phase2's way).
#
# The install: the guests' installerconfig (testvm/freebsd/installerconfig)
# naming that disk, UEFI, COMPONENTS=base from MEDIA_DIR's repository
# (BSDINSTALL_PKG_REPOS_DIR; the image's pkg needs no bootstrap from the
# network), its new root at /mnt/bko-install (BSDINSTALL_CHROOT: the default
# /mnt would cover the lane drive at /mnt/bs1-backup), and the guests'
# bsdinstall() wrapper for 15.1's ZFS `umount -F` failure.  Its setup part,
# chrooted: the host name, DHCP on every interface, sshd with the fixed host
# key alone (rsa and ecdsa off, and 15.2's mldsa44-ed25519 where the new
# system's rc.d/sshd makes one), root's authorized_keys, PermitRootLogin
# prohibit-password, root's password locked.  The keys go from KEYS_DIR to
# this script's directory in /tmp (mode 700) before the install, from there
# into the new system's /tmp after the installer's config step, and are
# removed from both.  The passphrase is never on a command line or in a log.
#
# Then the NVRAM: bootconfig makes no entry under `bsdinstall script`
# (BSDINSTALL_CONFIGCURRENT is the interactive installer's), and asks in a
# dialog when one labelled FreeBSD exists, so this makes it: "FreeBSD", the
# new ESP's \efi\freebsd\loader.efi (efibootmgr --create puts it first in
# BootOrder, as the installer does), after deleting the entries labelled
# FreeBSD or GhostBSD (ghostbsd-bootstrap.sh's, F13) that pointed at this
# disk's partitions before the wipe (the last install's); then BootNext to
# it.  Prints which repairs fired (umount: ...), then BKO-FREEBSD-INSTALL-OK.

set -eu
PATH=/sbin:/bin:/usr/sbin:/usr/bin:/usr/local/sbin:/usr/local/bin
export PATH
USAGE="usage: freebsd-bootstrap.sh [--release R] SERIAL LAYOUT MEDIA_DIR KEYS_DIR HOSTNAME"
RUNDIR=/var/run/backotter
OUT=$RUNDIR/freebsd-install.out
EXIT=$RUNDIR/freebsd-install.exit
PIDF=$RUNDIR/freebsd-install.pid
W=/tmp/bko-bs1-install
CHROOT=/mnt/bko-install
MARKER=/.disk/backotter.json
LABEL=FreeBSD

die() { echo "freebsd-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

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

# ---------------------------------------------------------------------------
# The install itself, detached, in script(1)'s terminal: --run DISK LAYOUT HOSTNAME
if [ "${1:-}" = --run ]; then
    DISK=$2 LAYOUT=$3 HOST=$4
    rc=1
    trap 'echo "$rc" >"$W/rc"' EXIT
    # script(1)'s terminal has no size when its stdin isn't one; dialog boxes
    # want one.
    stty rows 40 columns 120 2>/dev/null || true
    step "clearing what the last install left on $DISK"
    for p in $(providers "$DISK"); do
        [ "$p" = "$DISK" ] || clear_part "$p"
    done
    export BSDINSTALL_CHROOT=$CHROOT
    # zfsboot's boot pool mounts a tmpfs on the new root before anything
    # makes it, and on a failed mount in a script it starts over, for good
    # (F11: the default /mnt exists, $CHROOT doesn't).  Empty (checked
    # above), and removed at the end.
    mkdir -p "$CHROOT"
    case $LAYOUT in *-geli) PATH=$W/bin:$PATH ;; esac
    step "bsdinstall script ($LAYOUT on $DISK; new root $CHROOT)"
    if ! bsdinstall script "$W/installerconfig"; then
        echo "bsdinstall script failed; its log, the end:"
        tail -n 40 /tmp/bsdinstall_log 2>/dev/null | grep -v '^$' || true
        exit 1
    fi
    rm -rf "$W/keys" "$W/geli"
    # What the wrapper's repairs met (REPAIRS): whether each is still needed.
    if [ -s "$W/repairs" ]; then sed 's/^/  repair: /' "$W/repairs"; fi
    # zroot is exported; the boot pool (zfs-bootpool-geli) may not be.
    for p in $(zpool list -H -o name 2>/dev/null); do
        if zpool list -vHP "$p" 2>/dev/null | awk '$1 ~ /^\/dev\// { print $1 }' | while read -r v; do [ "$(disk_of "$v")" != "$DISK" ] || exit 1; done; then :; else
            zpool export "$p" && echo "  pool $p exported"
        fi
    done
    # The pool is exported; its GELI provider stays attached until this.
    for g in $(geli status -s 2>/dev/null | awk '{ print $1 }'); do
        [ "$(disk_of "/dev/$g")" != "$DISK" ] || { geli detach "$g" && echo "  $g detached"; }
    done
    gpart show -l "$DISK"
    if mount -p | awk '{ print $1 }' | while read -r s; do [ "$(disk_of "$s")" != "$DISK" ] || exit 1; done; then :; else
        echo "something of $DISK is still mounted after the install:"; mount -p; exit 1
    fi

    step "the NVRAM entry"
    esp=$(gpart show -p "$DISK" | awk '$4 == "efi" { print $3; exit }')
    [ -n "$esp" ] || { echo "the install made no ESP on $DISK"; exit 1; }
    mkdir -p "$W/esp"
    mount -t msdosfs -o ro "/dev/$esp" "$W/esp"
    loader=$W/esp/efi/freebsd/loader.efi
    if [ ! -s "$loader" ]; then umount "$W/esp"; echo "no efi/freebsd/loader.efi on $esp"; exit 1; fi
    # (GhostBSD's too: the lane's other install, ghostbsd-bootstrap.sh.)
    for n in $(entries_on "$W/stale-guids" "FreeBSD,GhostBSD"); do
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
    rmdir "$CHROOT" 2>/dev/null || true
    echo BKO-FREEBSD-INSTALL-OK
    rc=0
    exit 0
fi

# ---------------------------------------------------------------------------
# The checks, in the foreground, then the start.
REL=15.2
if [ "${1:-}" = --release ]; then
    REL=${2:?$USAGE}
    shift 2
fi
SERIAL=${1:?$USAGE}
LAYOUT=${2:?$USAGE}
MEDIA=${3:?$USAGE}
KEYS=${4:?$USAGE}
HOST=${5:?$USAGE}
[ $# -eq 5 ] || die "$USAGE"

# REPAIRS: what each release needs of the bootstrap, each guarded by its
# flag rather than dropped.  The installer is the stick's whatever the
# release (15.1's bsdinstall), so FIX_UMOUNT (its umount step's failure on a
# ZFS root, ignored) and FIX_BOOTPOOL's first half (the boot pool unmounted,
# not exported, in that step) hang on the stick; FIX_BOOTPOOL's second half
# (its zpool.cache copied to /etc/zfs) and FIX_ESP_LATE (the ESP's fstab
# line "late") on the installed release's rc.d.  15.2 (2026-12-18, read off
# its verified memstick): rc.d/zpool, rc.d/zfs and rc.d/mountcritlocal are
# 15.1's byte for byte, and so are bsdinstall's script, zfsboot, umount,
# mount, config and bootconfig, so all three still apply.  15.2's rc.d/sshd
# makes a fourth host key, mldsa44-ed25519 (on by default), which the setup
# part turns off by what the new system's rc.d/sshd knows, not by release.
case $REL in
15.1) FIX_UMOUNT=1 FIX_BOOTPOOL=1 FIX_ESP_LATE=1 ;;
15.2) FIX_UMOUNT=1 FIX_BOOTPOOL=1 FIX_ESP_LATE=1 ;;
*) die "--release is 15.1 or 15.2, not \"$REL\" (a new one: read its memstick against REPAIRS first)" ;;
esac

[ "$(uname -s)" = FreeBSD ] || die "this is $(uname -s), not FreeBSD"
[ "$(id -u)" -eq 0 ] || die "run it as root (mdo)"
[ -e "$MARKER" ] || die "no $MARKER: this isn't the FreeBSD rescue stick"
[ "$(sysctl -n machdep.bootmethod)" = UEFI ] || die "the stick wasn't booted by UEFI: the install is UEFI's"
case $LAYOUT in zfs | ufs | zfs-geli | zfs-bootpool-geli) ;; *) die "LAYOUT is zfs, ufs, zfs-geli or zfs-bootpool-geli, not \"$LAYOUT\"" ;; esac
GELI=
case $LAYOUT in *-geli) GELI=1 ;; esac
echo "$HOST" | grep -Eq '^[a-z0-9][a-z0-9-]*$' || die "HOSTNAME \"$HOST\" isn't a plain host name"
case $MEDIA in /*) ;; *) die "MEDIA_DIR must be an absolute path" ;; esac
case $MEDIA/ in "$CHROOT"/*) die "MEDIA_DIR is under $CHROOT, the new system's root" ;; esac
[ -s "$MEDIA/offline/packagesite.pkg" ] || die "no repository in $MEDIA (offline/packagesite.pkg): stage the memstick's usr/freebsd-packages there"
if [ ! -s "$MEDIA/offline/FreeBSD-runtime-$REL.pkg" ]; then
    have=$(cd "$MEDIA/offline" && ls FreeBSD-runtime-*.pkg 2>/dev/null | sed 's/^FreeBSD-runtime-//; s/\.pkg$//' | tr '\n' ' ')
    die "$MEDIA isn't $REL's repository (no offline/FreeBSD-runtime-$REL.pkg; it holds ${have:-none}): --release names the media's release"
fi
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do [ -s "$KEYS/$f" ] || die "no $KEYS/$f"; done
[ -z "$GELI" ] || [ -s "$KEYS/disk-passphrase" ] || die "no $KEYS/disk-passphrase for $LAYOUT"
for t in bsdinstall script daemon efibootmgr gpart zpool geli fstyp diskinfo camcontrol; do
    command -v $t >/dev/null || die "this system has no $t"
done
[ -x /usr/libexec/bsdinstall/script ] || die "no /usr/libexec/bsdinstall/script"

HERE=$(cd "$(dirname "$0")" && pwd)
BS1=$(dirname "$HERE")
if [ ! -s "$BS1/bs1.conf" ] || [ ! -s "$BS1/bs1-lane" ]; then
    die "no bs1.conf and bs1-lane in $BS1: run it from the lane drive's backshot1/freebsd/"
fi
[ -z "$GELI" ] || [ -s "$HERE/bsddialog-bs1" ] || die "no $HERE/bsddialog-bs1"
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

# Nothing the installer would take down.
mount -p | while read -r src _; do
    case $src in /dev/*) [ "$(disk_of "$src")" != "$DISK" ] || die "$src (on $DISK) is mounted" ;; esac
done
swapctl -l 2>/dev/null | awk 'NR > 1 { print $1 }' | while read -r s; do
    [ "$(disk_of "$s")" != "$DISK" ] || die "$s (on $DISK) is a swap in use"
done
pools=$(zpool list -H -o name 2>/dev/null || true)
[ -z "$pools" ] || die "ZFS pools are imported ($(echo "$pools" | tr '\n' ' ')): the installer exports every one (and destroys zroot); export them first"
elis=$(geli status -s 2>/dev/null | awk '{ print $1 }' | tr '\n' ' ')
[ -z "$elis" ] || die "GELI providers are attached ($elis): the installer detaches every one; detach them first"
if [ -e "$CHROOT" ]; then
    ! mount -p | awk -v m="$CHROOT" '$2 == m || index($2, m "/") == 1 { f = 1 } END { exit !f }' || die "something is mounted at $CHROOT"
    [ -z "$(ls -A "$CHROOT")" ] || die "$CHROOT isn't empty"
fi
if [ -s "$PIDF" ] && kill -0 "$(cat "$PIDF")" 2>/dev/null; then die "an install is running already (pid $(cat "$PIDF"))"; fi

echo "FreeBSD $REL from $MEDIA"
echo "the disk to ERASE: /dev/$DISK ($SERIAL)"
diskinfo -v "$DISK" | grep -E '# (mediasize in bytes|Disk descr\.|Disk ident\.|Attachment)'
gpart show -l "$DISK" 2>/dev/null || echo "  (no partition table)"

# This run's directory, in the stick's /tmp (a tmpfs): the keys, the
# passphrase and its shim, the repository's conf, the installerconfig.
rm -rf "$W"
mkdir -m 700 "$W" "$W/keys" "$W/bin" "$W/repos"
cp "$0" "$W/freebsd-bootstrap.sh"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do
    cp "$KEYS/$f" "$W/keys/$f"
done
chmod 600 "$W"/keys/*
if [ -n "$GELI" ]; then
    mkdir -m 700 "$W/geli"
    (umask 077; cp "$KEYS/disk-passphrase" "$W/geli/disk-passphrase")
    cp "$HERE/bsddialog-bs1" "$W/bin/bsddialog"
    chmod 755 "$W/bin/bsddialog"
fi
part_guids "$DISK" >"$W/stale-guids"
cat >"$W/repos/FreeBSD-base.conf" <<EOF
FreeBSD-base: {
  url: "file://$MEDIA/offline",
  enabled: yes
}
EOF

{
    echo "# BackShot1's FreeBSD install (freebsd-bootstrap.sh $LAYOUT), from"
    echo "# testvm/freebsd/installerconfig; bsdinstall(8), SCRIPTING."
    echo "export nonInteractive=YES"
    echo "export BSDINSTALL_CHROOT=$CHROOT"
    echo "export COMPONENTS=base"
    echo "export BSDINSTALL_PKG_REPOS_DIR=$W/repos/"
    case $LAYOUT in
    zfs | zfs-geli | zfs-bootpool-geli)
        echo "export ZFSBOOT_DISKS=$DISK"
        echo "export ZFSBOOT_VDEV_TYPE=stripe"
        echo "export ZFSBOOT_SWAP_MIRROR="
        echo "export ZFSBOOT_PARTITION_SCHEME=GPT"
        echo "export ZFSBOOT_BOOT_TYPE=UEFI"
        echo "export ZFSBOOT_SWAP_SIZE=8g"
        echo "export ZFSBOOT_CONFIRM_LAYOUT=0"
        if [ -n "$GELI" ]; then
            # The passphrase boxes: bsddialog-bs1, first in PATH.
            echo "export ZFSBOOT_GELI_ENCRYPTION=1"
            echo "export ZFSBOOT_SWAP_ENCRYPTION=1"
        else
            echo "export ZFSBOOT_GELI_ENCRYPTION="
            echo "export ZFSBOOT_SWAP_ENCRYPTION="
        fi
        # (Without it, zfsboot's GELI on UEFI is GELIBOOT, geli init -bg,
        # with no key file: zfs-geli.)
        if [ "$LAYOUT" = zfs-bootpool-geli ]; then
            echo "export ZFSBOOT_BOOT_POOL=1"
            echo "export ZFSBOOT_BOOT_POOL_SIZE=2g"
        else
            echo "export ZFSBOOT_BOOT_POOL="
        fi
        ;;
    ufs)
        # scriptedpart adds the ESP itself on a UEFI boot.
        echo "PARTITIONS=\"$DISK GPT { 8G freebsd-swap, auto freebsd-ufs / }\""
        ;;
    esac
    cat <<EOF
# The installer runs its steps as "bsdinstall STEP" in the shell that sources
# this preamble, so this function stands in for the command.  After config,
# the keys go into the new system's /tmp for the setup part below.  On a ZFS
# root 15.1's umount step fails ("umount -F FSTAB -a" with no entry: "fstab
# reading failure"), which fails the install; the pool is exported cleanly
# afterwards anyway, so that one step's result is ignored.  The boot pool
# (zfs-bootpool-geli) is mounted inside zroot's tree, at the new root's
# /bootpool, so the installer's "zpool export zroot" after this step found
# zroot busy and failed the install (F11): it is unmounted first, not
# exported.  Its zpool.cache (the loader loads it, and the kernel imports
# the boot pool from it) lists both pools, and an export takes a pool out
# of its cache file: exported while the file was reachable, the installed
# system came up without the boot pool, /boot a dangling link.  Unmounted,
# the file is out of reach of both exports.  And 15.1 doesn't import from
# that file at boot anyway: the kernel imports only the root pool, and
# rc.d/zpool reads /etc/zfs/zpool.cache or /boot/zfs/zpool.cache, the
# latter on the boot pool itself.  So the file is copied to the new root's
# /etc/zfs, where rc.d/zpool finds it and imports the boot pool (F11,
# cinqcent 2026-12-15: without it, rc stopped at /boot/efi).  Each repair
# runs only with its REPAIRS flag ($REL: umount ${FIX_UMOUNT:-off}, boot pool
# ${FIX_BOOTPOOL:-off}), and says in $W/repairs what it met.
bsdinstall() {
	if [ "\$1" = umount ] && [ -n "\${ZFSBOOT_DISKS:-}" ]; then
		if command bsdinstall "\$@"; then
			echo "umount: the step passed (FIX_UMOUNT not needed)" >>$W/repairs
		elif [ -n "$FIX_UMOUNT" ]; then
			echo "umount: the step failed, ignored (FIX_UMOUNT)" >>$W/repairs
			f_dprintf "BackOtter: ignoring the umount step's failure"
		else
			echo "umount: the step failed (FIX_UMOUNT off for $REL)" >>$W/repairs
			return 1
		fi
		if [ -n "\${ZFSBOOT_BOOT_POOL:-}" ] && [ -n "$FIX_BOOTPOOL" ]; then
			mkdir -p "\$BSDINSTALL_CHROOT/etc/zfs"
			if cp -p "\$BSDINSTALL_CHROOT/boot/zfs/zpool.cache" "\$BSDINSTALL_CHROOT/etc/zfs/zpool.cache"; then
				echo "bootpool: zpool.cache copied to /etc/zfs (FIX_BOOTPOOL)" >>$W/repairs
			else
				f_dprintf "BackOtter: copying the boot pool's zpool.cache to /etc/zfs failed"
			fi
			zfs list -H -o name -r "\${ZFSBOOT_BOOT_POOL_NAME:-bootpool}" | sort -r | while read -r ds; do
				[ "\$(zfs get -H -o value mounted "\$ds")" = yes ] || continue
				if zfs unmount "\$ds"; then
					echo "bootpool: \$ds unmounted, not exported (FIX_BOOTPOOL)" >>$W/repairs
				else
					f_dprintf "BackOtter: unmounting \$ds failed"
				fi
			done
		fi
	elif [ "\$1" = config ]; then
		command bsdinstall "\$@" && cp -Rp $W/keys "\$BSDINSTALL_CHROOT/tmp/bko-bs1-keys"
	else
		command bsdinstall "\$@"
	fi
}

#!/bin/sh
# Post-install: runs inside the new system, chrooted.
set -e
sysrc hostname=$HOST ifconfig_DEFAULT=DHCP sshd_enable=YES sshd_rsa_enable=NO sshd_ecdsa_enable=NO
# 15.2's rc.d/sshd makes a mldsa44-ed25519 host key too unless told not to.
if grep -q 'sshd_mldsa44_ed25519_enable' /etc/rc.d/sshd; then sysrc sshd_mldsa44_ed25519_enable=NO; fi
# Root's password locked ("*"); root logs in by key alone.
pw usermod root -h -
k=/tmp/bko-bs1-keys
install -d -m 700 /root/.ssh
install -m 600 \$k/authorized_keys /root/.ssh/authorized_keys
install -m 600 \$k/ssh_host_ed25519_key /etc/ssh/ssh_host_ed25519_key
install -m 644 \$k/ssh_host_ed25519_key.pub /etc/ssh/ssh_host_ed25519_key.pub
rm -rf \$k
# FreeBSD's sshd refuses root by default; the first setting in the file wins.
printf '%s\n' '' '# BackShot1 (freebsd-bootstrap.sh)' 'PermitRootLogin prohibit-password' >>/etc/ssh/sshd_config
EOF
    if [ "$LAYOUT" = zfs-bootpool-geli ] && [ -n "$FIX_ESP_LATE" ]; then
        # 15.1's zfsboot on UEFI with a boot pool puts the ESP in fstab at
        # /boot/efi, through the /boot -> bootpool/boot link, but the boot
        # pool is mounted by rc.d/zfs after mountcritlocal mounts fstab's
        # entries: "mount: /bootpool/boot: No such file or directory", and
        # rc stops in single-user mode (F11, cinqcent 2026-12-15).  So the
        # ESP's entry is mounted late (mountlate), once the pool is there.
        cat <<'EOF'
awk -v OFS='\t' '$2 == "/boot/efi" && $4 !~ /(^|,)late(,|$)/ { $4 = $4 ",late" } { print }' /etc/fstab >/tmp/bko-fstab
cat /tmp/bko-fstab >/etc/fstab
rm -f /tmp/bko-fstab
EOF
    fi
} >"$W/installerconfig"

# Detached: daemon(8) supervises; script(1) gives the installer a terminal;
# the exit file is written whatever happens inside.
mkdir -p "$RUNDIR"
chmod 700 "$RUNDIR"
rm -f "$EXIT"
: >"$OUT"
# shellcheck disable=SC2016
daemon -o "$OUT" -p "$PIDF" /bin/sh -c '
    w=$1 exitf=$2; shift 2
    rm -f "$w/rc"
    TERM=xterm script -q /dev/null /bin/sh "$w/freebsd-bootstrap.sh" --run "$@"
    rc=$?
    [ ! -s "$w/rc" ] || rc=$(cat "$w/rc")
    rm -rf "$w/keys" "$w/geli"
    echo "$rc" >"$exitf"' sh "$W" "$EXIT" "$DISK" "$LAYOUT" "$HOST" </dev/null >/dev/null 2>&1 ||
    die "daemon couldn't start the install"
echo "started: output in $OUT, exit status in $EXIT once it ends"
