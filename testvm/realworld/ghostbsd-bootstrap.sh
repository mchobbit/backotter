#!/bin/sh
# Install GhostBSD on a real machine from the FreeBSD rescue stick, the way
# GhostBSD's own installer does it: Install Station's pc-sysinstall
# configuration, run by pc-sysinstall from the ISO's live system, which it
# copies onto the disk (docs/design/freebsd-bs1.md, "GhostBSD, the
# follow-on", F13).  As root (mdo), on the stick, over SSH:
#
#   ghostbsd-bootstrap.sh SERIAL LAYOUT MEDIA_DIR KEYS_DIR HOSTNAME [--no-drm] [--stock-esp]
#
#   SERIAL     the one disk to ERASE, by its FreeBSD ident (diskinfo -v,
#              "Disk ident."); it must be bs1.conf's INTERNAL_SERIAL
#   LAYOUT     zfs        Install Station's ZFS default, by UEFI: the ESP
#                         (p1, 260 MB FAT16), pool zroot (p2: BE
#                         zroot/ROOT/default and Install Station's datasets),
#                         swap last (p3, as big as hw.realmem)
#   MEDIA_DIR  one GhostBSD-*.iso and its .sha256 ("SHA256 (NAME) = HEX", as
#              GhostBSD publishes it): the lane drive's backshot1/ghostbsd/media
#   KEYS_DIR   authorized_keys (root's login) and ssh_host_ed25519_key{,.pub}
#              (the fixed host key): the lane drive's backshot1/keys
#   HOSTNAME   the installed system's host name (BackShot1's: a100)
#   --no-drm   xconfig off (/etc/rc.conf.d/xconfig): no i915kms at boot, X on
#              the EFI framebuffer.  A deviation from what users get, for a
#              machine whose first boot hangs in drm-kmod; say so in the run's
#              notes
#   --stock-esp
#              no fstab line for the ESP, as a stock install has it (the
#              user's real layout; the spec's F13 risk R1): the backup
#              doesn't hold the unmounted ESP, bko-holt's dump keeps it as
#              an image (esp_image) and load writes it back with the
#              table; adopt and the preflight accept it as such
#
# The checks are freebsd-bootstrap.sh's (the stick booted by UEFI, D3's
# guard, exactly one non-USB disk with ident SERIAL, nothing of it mounted
# or swapping, no imported pool, no attached GELI provider), plus: no live
# system left over by an earlier run (pool bkoghostlive, its md, mounts
# under the run's directory).  They run in the foreground; the rest runs
# detached (daemon(8)), so a dropped SSH session doesn't stop it halfway:
# its output in /var/run/backotter/ghostbsd-install.out (cpdup's line per
# file left out), its exit status in ghostbsd-install.exit there once it
# ends, pc-sysinstall's own log, filtered the same way, in
# ghostbsd-pc-sysinstall.log.
#
# Detached, in this order, nothing on the disk changed before step 4:
#
#  1. The ISO's SHA-256 against MEDIA_DIR's .sha256 (GhostBSD signs nothing;
#     the .sha256 came over HTTPS, as make-ghostbsd.sh fetches it).
#  2. The live system, as the ISO's own init (ramdisk.ufs.gz's init.sh)
#     makes it: data/system.img is a ZFS send stream of the live root, read
#     out of the ISO by tar (libarchive reads ISO9660) into `zfs recv` on a
#     pool bkoghostlive on a swap-backed md (no swap on the stick: RAM, as
#     it fills, about 4 GB of the 8g; primarycache=none, the ARC capped at
#     2 GiB for the run and put back after), lz4 not the stream's zstd-9
#     (slow on an N100), cachefile=none, mounted at $W/live with devfs and a
#     tmpfs /tmp of its own.  cpdup, pc-sysinstall's copy, doesn't cross
#     mount points, so neither /dev nor that /tmp (this run's files) reaches
#     the disk; nothing else is written into the live root.
#  3. `zfs version` in it, against the stick's kernel module: a different
#     major.minor stops here.
#  4. What the last install left on the disk's partitions (freebsd-bootstrap.sh's
#     clear_part), then pc-sysinstall -c, chrooted in the live system, with
#     Install Station's configuration for one disk wiped whole (its
#     create_cfg.py, use_zfs.py and data.py: the datasets, the sizes as it
#     computes them, its runCommand lines), and BackShot1's additions: a
#     runExtCommand that copies the keys into the new system's /tmp and
#     one mounting its devfs, then a runScript (post-install, chrooted in
#     the new system; a last runExtCommand unmounts the devfs) doing what
#     Setup Station does at the first boot (the host name, a user "tester"
#     with a random password in /root/tester-password, UTC, Setup Station
#     off: its wizard blocks rc on a headless boot) and BackShot1's way in
#     (DHCP on every Ethernet interface the stick sees, as NetworkMgr's
#     setup-nic.py writes it, sshd with the fixed host key alone, root's
#     authorized_keys, PermitRootLogin prohibit-password, UseDNS no (no
#     ~10 s wait for sshd's banner), root's password locked, 22/tcp
#     through GhostBSD's ipfw "workstation" rules), GhostBSD's
#     26.2 fix (XDrivers' repository and /xdrivers removed), and, but for
#     --stock-esp, the ESP in fstab at /boot/efi.  The desktop stays.
#     pc-sysinstall goes on past a failed runScript, so its line
#     BACKOTTER-POST-INSTALL: OK is looked for.
#  5. The live system taken down (mounts, pool, md, the ARC's cap), zroot
#     exported, nothing of the disk mounted; runExtCommand's key copy in
#     the new system's /tmp removed first, if a stop left it there.
#  6. The NVRAM.  pc-sysinstall's own step runs in the chroot, where
#     libefivar would build the device path from a mount path the chroot
#     doesn't have, and it deletes any entry labelled GhostBSD, on any disk.
#     So a shim, first in the chroot's PATH, passes efibootmgr's listing
#     through and only logs every other call (pc-sysinstall's copies of
#     loader.efi into the ESP still happen; the boot entries must read the
#     same before and after pc-sysinstall), and a kldload shim answers 0
#     for a module already in the kernel (efirt, zfs); an umount shim
#     names each mount point by its path outside the chroot, as umount(8)
#     matches names in the whole mount table first (pc-sysinstall's
#     "umount -f /mnt" took the stick's own /mnt).  Then, here, as
#     freebsd-bootstrap.sh: the entries labelled FreeBSD or GhostBSD that
#     pointed at this disk's partitions before the wipe (or after it, made
#     around the shim) are deleted, "GhostBSD" is made on the new ESP's
#     \EFI\ghostbsd\BOOTX64.EFI (the label and file pc-sysinstall asks for,
#     checked against the shim's log), first in BootOrder, and BootNext set
#     to it.  Prints BKO-GHOSTBSD-INSTALL-OK.

set -eu
PATH=/sbin:/bin:/usr/sbin:/usr/bin:/usr/local/sbin:/usr/local/bin
export PATH
USAGE="usage: ghostbsd-bootstrap.sh SERIAL LAYOUT MEDIA_DIR KEYS_DIR HOSTNAME [--no-drm] [--stock-esp]"
RUNDIR=/var/run/backotter
OUT=$RUNDIR/ghostbsd-install.out
EXIT=$RUNDIR/ghostbsd-install.exit
PIDF=$RUNDIR/ghostbsd-install.pid
PCLOG=$RUNDIR/ghostbsd-pc-sysinstall.log
MDF=$RUNDIR/ghostbsd-live.md
W=/tmp/bko-bs1-ghost
C=$W/live
LIVEPOOL=bkoghostlive
MD_SIZE=8g
ARC_RUN=2147483648
MARKER=/.disk/backotter.json
LABEL=GhostBSD
# The entries an earlier install on this disk left: FreeBSD's lane and this.
OLD_LABELS=FreeBSD,GhostBSD
# Install Station's ZFS datasets (install_station/data.py's zfs_datasets).
DATASETS='/,/home(mountpoint=/home),/tmp(mountpoint=/tmp|exec=on|setuid=off),/usr(mountpoint=/usr|canmount=off),/usr/ports(setuid=off),/usr/src,/var(mountpoint=/var|canmount=off),/var/audit(exec=off|setuid=off),/var/crash(exec=off|setuid=off),/var/log(exec=off|setuid=off),/var/mail(atime=on),/var/tmp(setuid=off)'
# cpdup's line per file in pc-sysinstall's output and log.
NOISE='-ok$|: linked$'

die() { echo "ghostbsd-bootstrap: $*" >&2; exit 1; }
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

# iso_sha FILE: the SHA-256 a .sha256 file gives (its first 64 hex digits).
iso_sha() { grep -Eo '[0-9A-Fa-f]{64}' "$1" 2>/dev/null | head -n 1 | tr 'A-F' 'a-f'; }
# zfs_mm TEXT: the major.minor of each zfs-X.Y.Z or zfs-kmod-X.Y.Z line.
zfs_mm() { sed -n "s/^$1-\([0-9]*\.[0-9]*\)\..*/\1/p" | head -n 1; }
# pool_on DISK POOL: one of POOL's vdevs is on DISK.
pool_on() {
    if zpool list -vHP "$2" 2>/dev/null | awk '$1 ~ /^\/dev\// { print $1 }' | while read -r v; do
        [ "$(disk_of "$v")" != "$1" ] || exit 1
    done; then return 1; fi
    return 0
}
# nvram_request_ok LOG: the last create in the efibootmgr shim's LOG is
# what the bootstrap makes itself, "-c -l FILE -L GhostBSD" (or the long
# options) with FILE on EFI/ghostbsd/BOOTX64.EFI; why not, otherwise.
nvram_request_ok() {
    req=$(grep -E '(^| )(-c|--create)( |$)' "$1" 2>/dev/null | tail -n 1)
    [ -n "$req" ] || { echo "pc-sysinstall asked efibootmgr for no entry (no -c in the shim's log): its EFI step didn't run as expected"; return 1; }
    if ! echo "$req" | grep -Eq -- "(-L|--label) $LABEL( |\$)" || ! echo "$req" | grep -Eiq '/efi/ghostbsd/bootx64\.efi( |$)'; then
        echo "pc-sysinstall asked for \"$req\", not a $LABEL entry on EFI/ghostbsd/BOOTX64.EFI"; return 1
    fi
}
# nvram_list: the boot entries' lines, sorted (pc-sysinstall must leave them
# as they were: the shim holds its changes).
nvram_list() { efibootmgr -v 2>/dev/null | grep -E '^[+ ]?Boot[0-9A-Fa-f]{4}[* ] ' | sort; }
# keys_off DISK: runExtCommand's copy of the keys (authorized_keys, the
# fixed host key), removed from a new system on DISK still imported:
# the post-install's trap removes it, but not when pc-sysinstall stops
# between the two.  A pool's tmp dataset that isn't mounted is mounted here
# for it.
keys_off() {
    for p in $(zpool list -H -o name 2>/dev/null); do
        [ "$p" != "$LIVEPOOL" ] || continue
        pool_on "$1" "$p" || continue
        zfs list -H -r -t filesystem -o name "$p" 2>/dev/null | while read -r ds; do
            mp=$(mount -p 2>/dev/null | awk -v s="$ds" '$1 == s && $3 == "zfs" { print $2; exit }')
            if [ -n "$mp" ]; then
                for k in "$mp/tmp/bko-bs1-keys" "$mp/bko-bs1-keys"; do
                    if [ -e "$k" ]; then rm -rf "$k" && echo "  $k removed" || echo "  $k: not removed"; fi
                done
            elif [ "${ds##*/}" = tmp ]; then
                mkdir -p "$W/kmnt" || continue
                if mount -t zfs "$ds" "$W/kmnt" 2>/dev/null; then
                    if [ -e "$W/kmnt/bko-bs1-keys" ]; then rm -rf "$W/kmnt/bko-bs1-keys" && echo "  $ds: bko-bs1-keys removed" || echo "  $ds: bko-bs1-keys not removed"; fi
                    umount "$W/kmnt" || echo "  $W/kmnt: umount failed"
                fi
                rmdir "$W/kmnt" 2>/dev/null || true
            fi
        done
    done
}
# mounts_under DIR: the mount points at or under DIR, deepest first.
mounts_under() {
    mount -p 2>/dev/null | awk -v m="$1" '$2 == m || index($2, m "/") == 1 { print $2 }' | sort -r
}

# live_down DISK: the live system and what pc-sysinstall may have left
# imported, taken down; safe to run more than once, and after a failure.
live_down() {
    keys_off "$1"
    for m in $(mounts_under "$C"); do
        umount -f "$m" 2>/dev/null && echo "  $m unmounted" || echo "  $m: umount failed"
    done
    for p in $(zpool list -H -o name 2>/dev/null); do
        [ "$p" != "$LIVEPOOL" ] || continue
        if pool_on "$1" "$p"; then zpool export -f "$p" && echo "  pool $p exported" || echo "  pool $p: export failed"; fi
    done
    if zpool list -H -o name "$LIVEPOOL" >/dev/null 2>&1; then
        zpool destroy -f "$LIVEPOOL" && echo "  the live pool $LIVEPOOL destroyed" || echo "  the live pool $LIVEPOOL: destroy failed"
    fi
    if [ -s "$MDF" ]; then
        md=$(cat "$MDF")
        if mdconfig -l 2>/dev/null | tr ' ' '\n' | grep -qx "$md"; then
            mdconfig -d -u "$md" && echo "  $md detached" && rm -f "$MDF" || echo "  $md: mdconfig -d failed"
        else
            rm -f "$MDF"
        fi
    fi
    if [ -s "$W/arc0" ]; then
        sysctl vfs.zfs.arc.max="$(cat "$W/arc0")" >/dev/null 2>&1 && rm -f "$W/arc0" || echo "  vfs.zfs.arc.max not put back to $(cat "$W/arc0")"
    fi
    # pc-sysinstall sets kern.geom.debugflags=16 (writes to open disks) and
    # turns disk_ident labels off, on the stick's kernel: put back.
    if [ -s "$W/geom0" ]; then
        while read -r o v; do
            sysctl "$o=$v" >/dev/null 2>&1 || echo "  $o not put back to $v"
        done <"$W/geom0"
        rm -f "$W/geom0"
    fi
}

# ---------------------------------------------------------------------------
# The install itself, detached: --run DISK HOSTNAME ISO NODRM STOCKESP
if [ "${1:-}" = --run ]; then
    DISK=$2 HOST=$3 ISO=$4 NODRM=$5 STOCKESP=$6
    rc=1
    # (rmdir, never rm -rf: a mount left under $C could be the new system.)
    trap 'set +e; live_down "$DISK"; rm -rf "$W/keys"; rmdir "$C" 2>/dev/null; echo "$rc" >"$W/rc"' EXIT

    step "the ISO's SHA-256 ($ISO)"
    want=$(iso_sha "$ISO.sha256")
    got=$(sha256 -q "$ISO")
    [ "$got" = "$want" ] || { echo "$ISO's SHA-256 is $got, its .sha256 says $want"; exit 1; }
    echo "  $got, as its .sha256 says"

    step "the live system: $LIVEPOOL on a $MD_SIZE md, the ISO's data/system.img received into it"
    kldload -n zfs
    arc0=$(sysctl -n vfs.zfs.arc.max 2>/dev/null || true)
    if [ -n "$arc0" ] && sysctl vfs.zfs.arc.max=$ARC_RUN >/dev/null 2>&1; then
        echo "$arc0" >"$W/arc0"
        echo "  the ARC capped at $ARC_RUN for the run (was $arc0)"
    else
        echo "  (the ARC's cap couldn't be set; going on)"
    fi
    member=$(tar -tf "$ISO" | grep -E '^(\./)?data/system\.img$' | head -n 1)
    [ -n "$member" ] || { echo "no data/system.img in $ISO"; exit 1; }
    md=$(mdconfig -a -t swap -s $MD_SIZE)
    echo "$md" >"$MDF"
    zpool create -o cachefile=none -O primarycache=none -O compression=lz4 -O atime=off -m none "$LIVEPOOL" "/dev/$md"
    { tar -xOf "$ISO" "$member"; echo $? >"$W/tar.rc"; } |
        zfs recv -u -F -o mountpoint=legacy -o canmount=noauto -o compression=lz4 "$LIVEPOOL" ||
        { echo "zfs recv of $member failed"; exit 1; }
    [ "$(cat "$W/tar.rc")" = 0 ] || { echo "tar couldn't read $member out of $ISO"; exit 1; }
    mkdir -p "$C"
    mount -t zfs "$LIVEPOOL" "$C"
    mount -t devfs devfs "$C/dev"
    mount -t tmpfs tmpfs "$C/tmp"
    zfs list -H -o used,logicalused "$LIVEPOOL" | awk '{ print "  the live root: " $1 " (" $2 " logical)" }'
    for f in /usr/local/sbin/pc-sysinstall /usr/local/bin/cpdup /etc/rc.d/os-release; do
        [ -e "$C$f" ] || { echo "the live root has no $f: not GhostBSD's live system?"; exit 1; }
    done

    step "ZFS: the live system's userland against the stick's kernel module"
    chroot "$C" /sbin/zfs version 2>&1 | sed 's/^/  /'
    zu=$(chroot "$C" /sbin/zfs version 2>/dev/null | zfs_mm zfs)
    zk=$(chroot "$C" /sbin/zfs version 2>/dev/null | zfs_mm zfs-kmod)
    if [ -z "$zu" ] || [ -z "$zk" ]; then echo "  (can't read both versions above; going on)"
    elif [ "$zu" != "$zk" ]; then echo "the live system's zfs is $zu, the stick's module $zk: not one release"; exit 1
    fi

    # This run's files, in the live system's /tmp (tmpfs): the keys, the
    # shims, the configuration and the post-install script.
    T=$C/tmp/bko
    mkdir -m 700 "$T" "$T/bin"
    cp -Rp "$W/keys" "$T/keys"
    cat >"$T/bin/efibootmgr" <<'EOF'
#!/bin/sh
# BackShot1's stand-in for efibootmgr in pc-sysinstall's chroot
# (ghostbsd-bootstrap.sh): a listing (no arguments, or only -v, -E, -d
# and their long forms) passes through; anything else is logged, not made,
# so a change in a form this doesn't know (-ca, --label=X) is held too, and
# the bootstrap makes the entry outside the chroot.  (The two variables are
# the unit tests'; pc-sysinstall runs it with neither.)
for a; do
    case $a in
    -v | --verbose | -E | --esp | -d | --device-path) ;;
    *)
        printf '%s\n' "$*" >>"${BKO_SHIM_LOG:-/tmp/bko/efibootmgr.log}"
        exit 0 ;;
    esac
done
exec "${BKO_SHIM_REAL:-/usr/sbin/efibootmgr}" "$@"
EOF
    cat >"$T/bin/kldload" <<'EOF'
#!/bin/sh
# BackShot1's kldload in pc-sysinstall's chroot (ghostbsd-bootstrap.sh): a
# module the stick's kernel has already (efirt is built in, zfs loaded)
# answers 0; anything else is loaded.  (The two variables are the unit
# tests'.)
for a; do
    case $a in -*) continue ;; esac
    m=${a##*/}; m=${m%.ko}
    if ! kldstat -q -m "$m" && ! kldstat -q -n "$m"; then exec "${BKO_SHIM_REAL:-/sbin/kldload}" "$@"; fi
done
printf '%s (already in the kernel)\n' "$*" >>"${BKO_SHIM_LOG:-/tmp/bko/kldload.log}"
exit 0
EOF
    cat >"$T/bin/umount" <<'EOF'
#!/bin/sh
# BackShot1's umount in pc-sysinstall's chroot (ghostbsd-bootstrap.sh).
# umount(8) looks its argument up in the mount table by name before it
# looks at the path, and in a chroot that table names the stick's mounts
# as the stick sees them: pc-sysinstall's "umount -f /mnt" took the
# stick's /mnt tmpfs (and the lane drive mounted on it), as "umount /dev"
# would its devfs (the QEMU rehearsal).  So each absolute path goes as
# the stick sees it, the live root's path in front, which names this
# chroot's mount alone; a device node (/dev/...) and -F's file pass as
# they are.  Each call is logged.  (The variables are the unit tests'.)
r=${BKO_LIVE_ROOT:-/tmp/bko-bs1-ghost/live}
n=$# prev=
while [ "$n" -gt 0 ]; do
    a=$1
    shift
    n=$((n - 1))
    if [ "$prev" != -F ]; then
        case $a in
        /dev/*) [ -c "$a" ] || a=$r$a ;;
        /*) a=${a%/}; a=$r$a ;;
        esac
    fi
    prev=$a
    set -- "$@" "$a"
done
printf '%s\n' "$*" >>"${BKO_SHIM_LOG:-/tmp/bko/umount.log}"
exec "${BKO_SHIM_REAL:-/sbin/umount}" "$@"
EOF
    chmod 755 "$T/bin/efibootmgr" "$T/bin/kldload" "$T/bin/umount"

    # Install Station's sizes (use_zfs.py): the disk's MB less 512, the swap
    # (hw.realmem's MB, its default) and 100 on UEFI; the swap last, 0 = the
    # rest.  The disk's MB from pc-sysinstall disk-info, as Install Station
    # reads it, unless it disagrees with diskinfo's.
    dmb=$(( $(diskinfo "$DISK" | awk '{ print $3 }') / 1048576 ))
    pmb=$(chroot "$C" /usr/local/sbin/pc-sysinstall disk-info "$DISK" 2>/dev/null | sed -n 's/^size=\([0-9][0-9]*\).*/\1/p' | head -n 1)
    if [ -n "$pmb" ] && [ "$pmb" -le "$dmb" ] && [ $((pmb * 100)) -ge $((dmb * 98)) ]; then mb=$pmb; else
        echo "  (pc-sysinstall disk-info says ${pmb:-nothing}, diskinfo $dmb MB: diskinfo's taken)"
        mb=$dmb
    fi
    swapmb=$(( $(sysctl -n hw.realmem) / 1048576 ))
    zmb=$((mb - 512 - swapmb - 100))
    [ "$zmb" -ge 16384 ] || { echo "$DISK ($mb MB) leaves $zmb MB for zroot after $swapmb MB of swap: too small"; exit 1; }
    echo "  $DISK: $mb MB; zroot $zmb MB, swap $swapmb MB (the rest)"

    nics=$(ifconfig -l ether 2>/dev/null || true)
    [ -n "$nics" ] || { echo "no Ethernet interface here (ifconfig -l ether): the installed system would have no network"; exit 1; }
    cat >"$T/pcinstall.cfg" <<EOF
# pc-sysinstall(8)'s configuration for BackShot1's GhostBSD install
# (ghostbsd-bootstrap.sh): Install Station's, for one disk wiped whole
# (install_station/create_cfg.py, use_zfs.py, data.py), with BackShot1's
# runExtCommand and runScript last.  UEFI isn't a key: pc-sysinstall reads
# machdep.bootmethod.  efiLoader=none is Install Station's default, the
# native loader.
installMode=fresh
installInteractive=no
installType=GhostBSD
installMedium=livezfs
packageType=livezfs
zpoolName=zroot
beName=default
ashift=12
disk0=$DISK
partition=ALL
partscheme=GPT
bootManager=none
efiLoader=none
commitDiskPart
disk0-part=ZFS $zmb $DATASETS
#encpass=None
disk0-part=SWAP 0 none
commitDiskLabel
hostname=installed
runCommand=sysrc hostname='installed'
runCommand=pw userdel -n ghostbsd -r
runCommand=rm -f /etc/rc.conf.d/install_station
runCommand=rm -f /root/.xinitrc
runCommand=rm -f /usr/local/share/glib-2.0/schemas/99_ghostbsd_live.gschema.override
runCommand=glib-compile-schemas /usr/local/share/glib-2.0/schemas
runCommand=sysrc -f /etc/rc.conf.d/initial_setup initial_setup_enable=YES
runCommand=sed -i '' '/^autologin-user=/d' /usr/local/etc/lightdm/lightdm.conf
runCommand=sed -i '' '/^autologin-session=/d' /usr/local/etc/lightdm/lightdm.conf
runExtCommand=cp -Rp /tmp/bko/keys \${FSMNT}/tmp/bko-bs1-keys
runExtCommand=mount -t devfs devfs \${FSMNT}/dev
runScript=/tmp/bko/post-install.sh
runExtCommand=umount \${FSMNT}/dev
EOF
    {
        cat <<'EOF'
#!/bin/sh
# BackShot1's post-install for GhostBSD (ghostbsd-bootstrap.sh):
# pc-sysinstall's runScript, chrooted in the new system after the copy and
# Install Station's own commands.  What Setup Station would do at the
# first boot, and BackShot1's way in.
set -e
# pc-sysinstall's TMPDIR isn't in the chroot: sysrc's mktemp fails.
TMPDIR=/tmp; export TMPDIR
# The new system's /dev is a devfs the runExtCommands around this script
# mount and unmount, from the live system's side: never unmount it from
# in here, as umount(8) in a chroot matches the mount table's "/dev",
# the stick's own (the QEMU rehearsal: umount -f /dev took the stick's
# devfs, and its sshd with it).  The keys go whatever happens.
k=/tmp/bko-bs1-keys
trap 'rm -rf "$k"' EXIT
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do
    [ -s "$k/$f" ] || { echo "post-install: no $k/$f (runExtCommand's copy)"; exit 1; }
done
EOF
        echo "HOST=$HOST DISK=$DISK NICS='$nics' NODRM=$NODRM STOCKESP=$STOCKESP"
        cat <<'EOF'
# Setup Station's part: the host name; a user (it makes the person's, in
# wheel, operator and video, zsh); root locked here, not the user's
# password as Setup Station sets it; UTC (Setup Station's "UTC" answer
# removes /etc/wall_cmos_clock: the A100's RTC is UTC for every lane);
# then itself off, or its wizard blocks rc at a headless first boot.
sysrc hostname="$HOST"
pw usermod root -h -
sh=/usr/local/bin/zsh
[ -x $sh ] || sh=/bin/sh
groups=wheel,operator
! pw groupshow video >/dev/null 2>&1 || groups=$groups,video
pw=$(openssl rand -hex 10)
printf '%s\n' "$pw" | pw useradd tester -c tester -s $sh -m -d /home/tester -G $groups -h 0
(umask 077; printf '%s\n' "$pw" >/root/tester-password)
rm -f /etc/rc.conf.d/initial_setup /etc/wall_cmos_clock
sysrc lightdm_enable=YES
# NetworkMgr's setup-nic.py writes the same on the live boot, for each NIC.
for n in $NICS; do sysrc "ifconfig_$n=DHCP"; done
# sshd with the fixed host key alone (rc.d/sshd makes every enabled type
# that is missing), root by key.
sysrc sshd_enable=YES sshd_rsa_enable=NO sshd_ecdsa_enable=NO
rm -f /etc/ssh/ssh_host_*
install -d -m 700 /root/.ssh
install -m 600 "$k/authorized_keys" /root/.ssh/authorized_keys
install -m 600 "$k/ssh_host_ed25519_key" /etc/ssh/ssh_host_ed25519_key
install -m 644 "$k/ssh_host_ed25519_key.pub" /etc/ssh/ssh_host_ed25519_key.pub
# FreeBSD's sshd refuses root by default; the first setting in the file wins.
printf '%s\n' '' '# BackShot1 (ghostbsd-bootstrap.sh)' 'PermitRootLogin prohibit-password' >>/etc/ssh/sshd_config
# UseDNS no: FreeBSD's sshd defaults to yes and looks the client's address
# up before it sends its banner, and GhostBSD's nsswitch.conf asks mdns
# after dns ("hosts: files dns mdns"), whose answers ipfw's "workstation"
# rules drop: every login waited ~10 s for the banner (F13's R5), and the
# driver's ssh timed out in the banner exchange now and then.  Above the
# first Match block, as sshd refuses UseDNS in one; the file rewritten in
# place, so its mode and owner stay.
awk '!d && tolower($1) == "match" { print "# BackShot1 (ghostbsd-bootstrap.sh)"; print "UseDNS no"; d = 1 }
    { print }
    END { if (!d) { print ""; print "# BackShot1 (ghostbsd-bootstrap.sh)"; print "UseDNS no" } }' /etc/ssh/sshd_config >/etc/ssh/sshd_config.bko
cat /etc/ssh/sshd_config.bko >/etc/ssh/sshd_config
rm -f /etc/ssh/sshd_config.bko
# GhostBSD's firewall (ipfw, "workstation") lets in only what
# firewall_myservices lists; it stays on.
sysrc firewall_myservices="22/tcp" firewall_allowservices="any"
# GhostBSD's fix for fresh 26.2 installs (news, 2026-11-03): the NVIDIA
# driver repository stays behind, active, with 580 MB of packages.
rm -rf /usr/local/etc/pkg/repos/XDrivers.conf /xdrivers
# The ESP in fstab (F13's R1): pc-sysinstall's native-loader path doesn't
# put it there.  The default install mounts it, so the backup holds its
# files; --stock-esp leaves it unmounted, as users have it, and bko-holt
# keeps it as an image.
if [ "$STOCKESP" = no ]; then
    esp=$(gpart show -p "$DISK" | awk '$4 == "efi" { print $3; exit }')
    [ -n "$esp" ] || { echo "post-install: no efi partition on $DISK"; exit 1; }
    mkdir -p /boot/efi
    awk '!/^[[:space:]]*#/ && $2 == "/boot/efi" { f = 1 } END { exit !f }' /etc/fstab ||
        printf '/dev/%s\t/boot/efi\tmsdosfs\trw\t2\t2\n' "$esp" >>/etc/fstab
fi
# --no-drm: xconfig off, so no i915kms (drm-kmod) at boot.
if [ "$NODRM" = yes ]; then sysrc -f /etc/rc.conf.d/xconfig xconfig_enable=NO; fi
echo "post-install: /etc/fstab:"
sed 's/^/  /' /etc/fstab
echo "BACKOTTER-POST-INSTALL: OK"
EOF
    } >"$T/post-install.sh"
    chmod 755 "$T/post-install.sh"

    step "clearing what the last install left on $DISK"
    for p in $(providers "$DISK"); do
        [ "$p" = "$DISK" ] || clear_part "$p"
    done

    step "pc-sysinstall -c (zfs on $DISK; GhostBSD's live system copied by cpdup)"
    for o in kern.geom.debugflags kern.geom.label.disk_ident.enable; do
        v=$(sysctl -n "$o" 2>/dev/null) && echo "$o $v" >>"$W/geom0"
    done
    nvram_list >"$W/nvram-pre"
    { chroot "$C" /usr/bin/env -i HOME=/root TERM=xterm \
        PATH=/tmp/bko/bin:/sbin:/bin:/usr/sbin:/usr/bin:/usr/local/sbin:/usr/local/bin \
        /usr/local/sbin/pc-sysinstall -c /tmp/bko/pcinstall.cfg 2>&1; echo $? >"$W/pc.rc"; } |
        grep --line-buffered -Ev -- "$NOISE" | tee "$W/pc.out" || true
    pcrc=$(cat "$W/pc.rc" 2>/dev/null || echo none)
    grep -Ev -- "$NOISE" "$C/tmp/.pc-sysinstall/pc-sysinstall.log" >"$PCLOG" 2>/dev/null || true
    for l in efibootmgr kldload umount; do
        if [ -s "$T/$l.log" ]; then echo "  the $l shim was asked:"; sed 's/^/    /' "$T/$l.log"; cp "$T/$l.log" "$W/$l.log"; else : >"$W/$l.log"; fi
    done
    # An efibootmgr the shim didn't stand in for (a nested chroot's).
    nvram_list >"$W/nvram-post"
    if ! cmp -s "$W/nvram-pre" "$W/nvram-post"; then
        echo "the boot entries changed while pc-sysinstall ran, past the shim:"
        diff "$W/nvram-pre" "$W/nvram-post" | sed 's/^/  /'
        exit 1
    fi
    if [ "$pcrc" != 0 ]; then
        echo "pc-sysinstall failed (exit $pcrc); its log ($PCLOG), the end:"
        tail -n 40 "$PCLOG" 2>/dev/null || true
        exit 1
    fi
    grep -q '^BACKOTTER-POST-INSTALL: OK' "$W/pc.out" "$PCLOG" || { echo "the post-install script didn't finish (no BACKOTTER-POST-INSTALL: OK; $PCLOG)"; exit 1; }

    step "the live system taken down"
    live_down "$DISK"
    [ -z "$(mounts_under "$C")" ] || { echo "still mounted under $C: $(mounts_under "$C" | tr '\n' ' ')"; exit 1; }
    rmdir "$C"
    for p in $(zpool list -H -o name 2>/dev/null); do
        ! pool_on "$DISK" "$p" || { echo "pool $p on $DISK is still imported"; exit 1; }
    done
    gpart show -l "$DISK"
    if mount -p | awk '{ print $1 }' | while read -r s; do [ "$(disk_of "$s")" != "$DISK" ] || exit 1; done; then :; else
        echo "something of $DISK is still mounted after the install:"; mount -p; exit 1
    fi

    step "the NVRAM entry"
    # What pc-sysinstall asked for: "efibootmgr -c -l FILE -L GhostBSD".
    nvram_request_ok "$W/efibootmgr.log" || exit 1
    esp=$(gpart show -p "$DISK" | awk '$4 == "efi" { print $3; exit }')
    [ -n "$esp" ] || { echo "the install made no ESP on $DISK"; exit 1; }
    mkdir -p "$W/esp"
    mount -t msdosfs -o ro "/dev/$esp" "$W/esp"
    loader=$W/esp/EFI/ghostbsd/BOOTX64.EFI
    if [ ! -s "$loader" ]; then ls -R "$W/esp"; umount "$W/esp"; echo "no EFI/ghostbsd/BOOTX64.EFI on $esp"; exit 1; fi
    part_guids "$DISK" >"$W/new-guids"
    cat "$W/stale-guids" "$W/new-guids" >"$W/disk-guids"
    for n in $(entries_on "$W/disk-guids" "$OLD_LABELS"); do
        echo "  deleting Boot$n, the last install's $(entry_label "$n") entry on $DISK"
        efibootmgr -B -b "$n" >/dev/null
    done
    efibootmgr -v 2>/dev/null | sed -n 's/^[+ ]\{0,1\}Boot\([0-9A-Fa-f]\{4\}\).*/\1/p' | sort >"$W/before"
    if ! efibootmgr --create --activate --label "$LABEL" --loader "$loader" >/dev/null; then
        umount "$W/esp"; echo "efibootmgr --create failed"; exit 1
    fi
    umount "$W/esp"
    rmdir "$W/esp"
    new=$(entries_on "$W/new-guids" | sort | comm -13 "$W/before" - | head -n 1)
    [ -n "$new" ] || { echo "efibootmgr made no $LABEL entry on $esp"; efibootmgr -v; exit 1; }
    efibootmgr -n -b "$new" >/dev/null
    efibootmgr -v | grep -E "^(BootNext|BootOrder|[+ ]?Boot$new)" || true
    echo "NVRAM: Boot$new $LABEL, BootNext"
    echo BKO-GHOSTBSD-INSTALL-OK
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
shift 5
NODRM=no STOCKESP=no
for o; do
    case $o in
    --no-drm) NODRM=yes ;;
    --stock-esp) STOCKESP=yes ;;
    *) die "$USAGE" ;;
    esac
done

[ "$(uname -s)" = FreeBSD ] || die "this is $(uname -s), not FreeBSD"
[ "$(id -u)" -eq 0 ] || die "run it as root (mdo)"
[ -e "$MARKER" ] || die "no $MARKER: this isn't the FreeBSD rescue stick"
[ "$(sysctl -n machdep.bootmethod)" = UEFI ] || die "the stick wasn't booted by UEFI: the install is UEFI's"
case $LAYOUT in zfs) ;; *) die "LAYOUT is zfs (Install Station's ZFS default), not \"$LAYOUT\"" ;; esac
echo "$HOST" | grep -Eq '^[a-z0-9][a-z0-9-]*$' || die "HOSTNAME \"$HOST\" isn't a plain host name"
case $MEDIA in /*) ;; *) die "MEDIA_DIR must be an absolute path" ;; esac
case $MEDIA/ in "$W"/*) die "MEDIA_DIR is under $W, this run's directory" ;; esac
n=0 ISO=
for f in "$MEDIA"/GhostBSD-*.iso; do
    [ -f "$f" ] || continue
    n=$((n + 1)) ISO=$f
done
[ "$n" -eq 1 ] || die "$MEDIA holds $n GhostBSD-*.iso, not one: stage the ISO and its .sha256 there (README, GhostBSD)"
[ -n "$(iso_sha "$ISO.sha256")" ] || die "no SHA-256 in $ISO.sha256"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do [ -s "$KEYS/$f" ] || die "no $KEYS/$f"; done
for t in chroot mdconfig zpool zfs tar sha256 daemon efibootmgr gpart fstyp diskinfo camcontrol kldload kldstat; do
    command -v $t >/dev/null || die "this system has no $t"
done
mem=$(sysctl -n hw.physmem)
[ "$mem" -ge $((6 * 1073741824)) ] || die "$((mem / 1048576)) MB of RAM: the live system's md needs 6 GiB or more (GhostBSD's live boot wants 4)"

HERE=$(cd "$(dirname "$0")" && pwd)
BS1=$(dirname "$HERE")
if [ ! -s "$BS1/bs1.conf" ] || [ ! -s "$BS1/bs1-lane" ]; then
    die "no bs1.conf and bs1-lane in $BS1: run it from the lane drive's backshot1/ghostbsd/"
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

# Nothing the installer would take down, and no earlier run's live system.
if [ -s "$PIDF" ] && kill -0 "$(cat "$PIDF")" 2>/dev/null; then die "an install is running already (pid $(cat "$PIDF"))"; fi
mount -p | while read -r src _; do
    case $src in /dev/*) [ "$(disk_of "$src")" != "$DISK" ] || die "$src (on $DISK) is mounted" ;; esac
done
swapctl -l 2>/dev/null | awk 'NR > 1 { print $1 }' | while read -r s; do
    [ "$(disk_of "$s")" != "$DISK" ] || die "$s (on $DISK) is a swap in use"
done
pools=$(zpool list -H -o name 2>/dev/null || true)
if echo "$pools" | grep -qx "$LIVEPOOL"; then
    die "the pool $LIVEPOOL is imported: an earlier run's live system, left over; take it down first (zpool destroy $LIVEPOOL; mdconfig -d -u ${MDF:+\$(cat $MDF)})"
fi
[ -z "$pools" ] || die "ZFS pools are imported ($(echo "$pools" | tr '\n' ' ')): pc-sysinstall makes zroot; export them first"
if [ -s "$MDF" ] && mdconfig -l 2>/dev/null | tr ' ' '\n' | grep -qx "$(cat "$MDF")"; then
    die "$(cat "$MDF") is still attached, an earlier run's live system: mdconfig -d -u $(cat "$MDF") first"
fi
[ -z "$(mounts_under "$W")" ] || die "something is mounted under $W (an earlier run's): $(mounts_under "$W" | tr '\n' ' ')"
elis=$(geli status -s 2>/dev/null | awk '{ print $1 }' | tr '\n' ' ')
[ -z "$elis" ] || die "GELI providers are attached ($elis): detach them first"

echo "the disk to ERASE: /dev/$DISK ($SERIAL)"
diskinfo -v "$DISK" | grep -E '# (mediasize in bytes|Disk descr\.|Disk ident\.|Attachment)'
gpart show -l "$DISK" 2>/dev/null || echo "  (no partition table)"
echo "the media: $ISO"
[ "$NODRM" = no ] || echo "--no-drm: xconfig off (a deviation from what users get: say so in the run's notes)"
[ "$STOCKESP" = no ] || echo "--stock-esp: no fstab line for the ESP, as a stock install (bko-holt keeps the unmounted ESP as an image)"

# This run's directory, in the stick's /tmp (a tmpfs): the keys, this
# script's copy, the disk's partition GUIDs before the wipe.
rm -rf "$W"
mkdir -m 700 "$W" "$W/keys"
cp "$0" "$W/ghostbsd-bootstrap.sh"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do
    cp "$KEYS/$f" "$W/keys/$f"
done
chmod 600 "$W"/keys/*
part_guids "$DISK" >"$W/stale-guids"

mkdir -p "$RUNDIR"
chmod 700 "$RUNDIR"
rm -f "$EXIT" "$PCLOG"
: >"$OUT"
# shellcheck disable=SC2016
daemon -o "$OUT" -p "$PIDF" /bin/sh -c '
    w=$1 exitf=$2; shift 2
    rm -f "$w/rc"
    /bin/sh "$w/ghostbsd-bootstrap.sh" --run "$@"
    rc=$?
    [ ! -s "$w/rc" ] || rc=$(cat "$w/rc")
    rm -rf "$w/keys" "$w/live/tmp/bko/keys"
    echo "$rc" >"$exitf"' sh "$W" "$EXIT" "$DISK" "$HOST" "$ISO" "$NODRM" "$STOCKESP" </dev/null >/dev/null 2>&1 ||
    die "daemon couldn't start the install"
echo "started: output in $OUT, exit status in $EXIT once it ends"
