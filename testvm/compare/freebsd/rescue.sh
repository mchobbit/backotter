#!/bin/sh
# The FreeBSD side of ../compare-freebsd.sh, run as root in a FreeBSD guest
# standing in for a rescue system, with the system to test attached as vtbd1
# and a blank disk as vtbd2.  It adds torture.sh's files to vtbd1, backs it up
# with restic as a rescue system would (mounted read-only), lays vtbd2 out
# like vtbd1 (partitions, boot code, UFS with the same newfs and tunefs
# settings, or a ZFS pool with the same datasets and properties), restores
# onto it, and compares the two with fsmeta.sh, both mounted read-only (the
# listing moves directories' atimes on a file system that keeps them, as
# ZFS's atime=on datasets do).  A ZFS target then gets a zpool.cache for its
# own pool, as an installer gives one, in place of the source's restored
# one, which names the old pool's GUID: the restored system would log
# "cannot import" for it at every boot.
#
# MidnightBSD has FreeBSD's layout under partition types of its own, which
# FreeBSD's gpart may know only as raw GUIDs.  The target gets the same types
# (gpart backup and restore pass an unknown one as !GUID), and boot code from
# the source's /boot, as FreeBSD's looks for its own types alone.  That can be
# newer than what is in the source's boot partition: a MidnightBSD upgraded
# from source has the new files in /boot, and the old release's code in the
# partition until gpart bootcode is run.  So the target's boot code isn't a
# copy of the source's, and this doesn't test that one.  Its older ZFS
# also gets a pool with the source's features, not all of this system's.
#
# Usage: rescue.sh BACKUP [RESTORE]
# BACKUP and RESTORE are restic or BackOtter's rustic; RESTORE defaults to
# BACKUP.  Results in /root/results: before/ and after/ (fsmeta.sh),
# diff.txt, restore.txt (the restore's messages).

set -eu
[ $# -eq 1 ] || [ $# -eq 2 ] || { echo "usage: $0 BACKUP [RESTORE]" >&2; exit 1; }
R=$1 RR=${2:-$1}
here=$(cd "$(dirname "$0")" && pwd)
SRC=vtbd1 DST=vtbd2
OUT=/root/results
export RESTIC_PASSWORD=backotter-compare RESTIC_REPOSITORY=/root/repo
# Back up with $R, restore with $RR.  BackOtter's rustic (a binary named
# *rustic*) takes the same repository as restic.  BackOtter's flags (both
# forks keep stock's defaults): the real atime (restic --with-atime, rustic
# --set-atime yes) and numeric ids (rustic --numeric-id; restic's default).
export RUSTIC_PASSWORD=$RESTIC_PASSWORD RUSTIC_REPOSITORY=$RESTIC_REPOSITORY
is_rustic() { case $(basename "$1") in *rustic*) true ;; *) false ;; esac; }
bko_init() {
    if is_rustic $R; then $R --no-progress --no-cache init >/dev/null; else $R init -q; fi
}
bko_backup() {
    if is_rustic $R; then $R --no-progress --no-cache backup --set-atime yes "$@" >/dev/null
    else $R backup -q --with-atime "$@"; fi
}
bko_restore() {
    if is_rustic $RR; then $RR --no-progress --no-cache restore --numeric-id --sparse by-content "$1" "$2"
    else $RR restore -q --sparse "$1" --target "$2"; fi
}
bko_exclude() { if is_rustic $R; then echo "--glob !$(basename "$1")"; else echo "--exclude $1"; fi; }
rm -rf $OUT $RESTIC_REPOSITORY
mkdir -p $OUT /mnt/src /mnt/dst
say() { echo "== $*"; }

# The target must be blank: this script partitions it.
if gpart show $DST >/dev/null 2>&1; then
    echo "rescue: $DST already has a partition table; not touching it" >&2
    exit 1
fi
part() { gpart show -p $SRC | awk -v t="$1" '$4 == t { print $3; exit }'; }
bootpart=$(part freebsd-boot) ufspart=$(part freebsd-ufs) zfspart=$(part freebsd-zfs)
# Where the target's boot code comes from; for MidnightBSD, OWNBOOT: a copy of
# the files in the source's /boot (above).
bootfrom=/boot OWNBOOT=/tmp/bko-rescue-boot
if [ -z "$bootpart" ]; then
    rawpart() { gpart show -rp $SRC | awk -v t="$1" 'tolower($4) == t { print $3; exit }'; }
    bootpart=$(rawpart 85d5e45e-237c-11e1-b4b3-e89a8f7fc3a7)   # mnbsd-boot
    ufspart=$(rawpart 0394ef8b-237e-11e1-b4b3-e89a8f7fc3a7)    # mnbsd-ufs
    zfspart=$(rawpart 85d5e45d-237c-11e1-b4b3-e89a8f7fc3a7)    # mnbsd-zfs
    bootfrom=$OWNBOOT
fi
[ -n "$bootpart" ] || { echo "rescue: no freebsd-boot or mnbsd-boot partition on $SRC" >&2; exit 1; }
# From a pool's "PROPERTY VALUE" lines, the zpool create options for its features.
pool_features() { awk '$1 ~ /^feature@/ && $2 != "disabled" { printf "-o %s=enabled ", $1 }'; }
dstpart() { echo "$1" | sed "s/^$SRC/$DST/"; }

mount_zfs() {  # POOL-OR-GUID ALTROOT [readonly]: import and mount every dataset
    # The target pool has the source's name, and once both are exported an
    # import by name finds two ("more than one matching pool"): the target
    # is imported by its GUID, and its boot file system is $bootfs.
    if [ "${3:-}" = readonly ]; then
        zpool import -f -N -o readonly=on -R "$2" "$1"
    else
        zpool import -f -N -R "$2" "$1"
    fi
    zfs mount "${bootfs:-$(zpool get -H -o value bootfs "$pool")}"
    zfs mount -a
}

export_pool() {  # POOL [force]: export, retrying while it's briefly busy
    # Reading every file's extended attributes (fsmeta.sh) leaves ZFS on
    # FreeBSD holding the pool for a moment; an export then fails with "pool
    # is busy", and a later one succeeds.
    for _ in 1 2 3 4 5; do
        zpool export "$1" 2>/dev/null && return 0
        sleep 2
    done
    if [ "${2:-}" = force ]; then
        zpool export -f "$1"
    else
        zpool export "$1"
    fi
}

# --- The source, with test files, then read-only -----------------------------------
if [ -n "$ufspart" ]; then
    kind=ufs
    # POSIX.1e ACLs, so that there are some to test.
    tunefs -a enable /dev/$ufspart >/dev/null
    mount /dev/$ufspart /mnt/src
    sh "$here/torture.sh" /mnt/src
    umount /mnt/src
    mount -r /dev/$ufspart /mnt/src
else
    kind=zfs
    pool=$(zdb -l /dev/$zfspart | awk '$1 == "name:" { gsub(/\047/, "", $2); print $2; exit }')
    mount_zfs "$pool" /mnt/src
    sh "$here/torture.sh" /mnt/src
    export_pool "$pool"
    mount_zfs "$pool" /mnt/src readonly
fi
say "source: $kind on $SRC"
gpart show $SRC
if [ $bootfrom = $OWNBOOT ]; then
    rm -rf $OWNBOOT
    mkdir $OWNBOOT
    cp /mnt/src/boot/pmbr /mnt/src/boot/gptboot /mnt/src/boot/gptzfsboot $OWNBOOT/
fi

say "recording the source's metadata"
sh "$here/fsmeta.sh" /mnt/src $OUT/before

say "backup"
# The UFS journal belongs to the file system, which newfs -j makes anew.
start=$(date +%s)
bko_init
bko_backup $(bko_exclude /mnt/src/.sujournal) /mnt/src
echo "backup took $(( $(date +%s) - start )) s, repository $(du -sh $RESTIC_REPOSITORY | cut -f1)"

# --- The target, laid out like the source -----------------------------------------
if [ $kind = ufs ]; then
    newfs_cmd=$(dumpfs -m /dev/$ufspart | sed -n 's/^newfs /newfs /p')
    acls=$(tunefs -p /dev/$ufspart 2>&1)
    umount /mnt/src
else
    props=$(zfs get -H -o name,property,value -s local -r all "$pool")
    datasets=$(zfs list -H -o name -r "$pool")
    bootfs=$(zpool get -H -o value bootfs "$pool")
    # The vdev's, from its label: the pool property is 0 ("automatic").
    ashift=$(zdb -l /dev/$zfspart | awk '$1 == "ashift:" { print $2; exit }')
    features=""
    if [ $bootfrom != /boot ]; then
        features=$(zpool get -H -o property,value all "$pool" | pool_features)
        # With none, -d would make a pool with every feature off.
        [ -n "$features" ] || { echo "rescue: zpool get lists no feature of $pool in use" >&2; exit 1; }
        features="-d $features"
    fi
    export_pool "$pool" force   # read-only, so forcing loses nothing
fi

say "target: partitions and boot code"
gpart backup $SRC | gpart restore -F $DST
bootidx=${bootpart##*p}
if [ $kind = ufs ]; then
    gpart bootcode -b $bootfrom/pmbr -p $bootfrom/gptboot -i "$bootidx" $DST
    dst=$(dstpart "$ufspart")
    say "target: $(echo "$newfs_cmd" | sed "s#/dev/$ufspart#/dev/$dst#")"
    $(echo "$newfs_cmd" | sed "s#/dev/$ufspart#/dev/$dst#") >/dev/null
    echo "$acls" | grep -q 'POSIX.1e ACLs: (-a) *enabled' && tunefs -a enable /dev/$dst
    echo "$acls" | grep -q 'NFSv4 ACLs: (-N) *enabled' && tunefs -N enable /dev/$dst
    mount /dev/$dst /mnt/dst
else
    gpart bootcode -b $bootfrom/pmbr -p $bootfrom/gptzfsboot -i "$bootidx" $DST
    dst=$(dstpart "$zfspart")
    # Local properties, with the import's altroot taken off mountpoints.
    opts() {  # DATASET: -o/-O property=value for its local properties
        echo "$props" | awk -F'\t' -v ds="$1" -v flag="$2" '
            $1 == ds { v = $3; if ($2 == "mountpoint") { sub("^/mnt/src", "", v); if (v == "") v = "/" }
                       printf "%s %s=%s ", flag, $2, v }'
    }
    say "target: zpool create $pool on $dst, ashift $ashift"
    # shellcheck disable=SC2046
    zpool create -f $features -o altroot=/mnt/dst -o cachefile=none -o ashift="$ashift" \
        $(opts "$pool" -O) "$pool" /dev/$dst
    dstguid=$(zpool get -H -o value guid "$pool")   # see mount_zfs
    for ds in $datasets; do
        [ "$ds" = "$pool" ] && continue
        # shellcheck disable=SC2046
        zfs create -u $(opts "$ds" -o) "$ds"
    done
    zfs mount "$bootfs"
    zfs mount -a
    zfs list -o name,mountpoint,canmount,compression -r "$pool"
fi

say "restore"
start=$(date +%s)
if bko_restore "latest:/mnt/src" /mnt/dst >$OUT/restore.txt 2>&1; then
    echo "restore OK"
else
    echo "restore reported errors:"
fi
cat $OUT/restore.txt
echo "restore took $(( $(date +%s) - start )) s"

say "recording the target's metadata (mounted read-only), and comparing"
# Read-only, as the source was recorded: listing a directory on a file
# system with atimes on (ZFS's atime=on, as freebsd15's zroot/var/mail has)
# moves its atime, which would show as a difference the restore didn't make.
if [ $kind = ufs ]; then
    umount /mnt/dst
    mount -r /dev/$dst /mnt/dst
else
    export_pool "$pool"
    mount_zfs "$dstguid" /mnt/dst readonly
fi
sh "$here/fsmeta.sh" /mnt/dst $OUT/after
{
    echo "== mtree: type, owner, group, mode, flags, links, size, mtime, symlink target, SHA-256"
    (cd /mnt/dst && mtree -f $OUT/before/spec -X $OUT/before/mtree-exclude) && echo "identical"
    # On ZFS, compression rather than holes decides what a file allocates.
    checks="acls extattrs hardlinks births"
    [ $kind = ufs ] && checks="$checks sparse"
    for f in $checks; do
        echo "== $f"
        diff $OUT/before/$f.txt $OUT/after/$f.txt && echo "identical ($(wc -l <$OUT/before/$f.txt | tr -d ' ') lines)"
    done
} >$OUT/diff.txt 2>&1 || true
cat $OUT/diff.txt

if [ $kind = ufs ]; then
    umount /mnt/dst
else
    export_pool "$pool" force   # read-only, so forcing loses nothing
    mount_zfs "$dstguid" /mnt/dst
    zpool set bootfs="$bootfs" "$pool"
    # The restored zpool.cache is the source pool's, by its GUID; the new
    # pool has another.  The pool's own, written where the restored one is,
    # as bsdinstall does (it keeps a copy elsewhere: the export below takes
    # the pool out of the cache file it was set to).
    cache=/tmp/bko-rescue-zpool.cache
    if [ -f /mnt/dst/boot/zfs/zpool.cache ]; then
        rm -f $cache
        zpool set cachefile=$cache "$pool"
        # ZFS writes it a moment later (an async config update).
        for _ in 1 2 3 4 5 6 7 8 9 10; do
            [ -s $cache ] && break
            sleep 1
        done
        if [ -s $cache ]; then
            cp $cache /mnt/dst/boot/zfs/zpool.cache
            say "target: /boot/zfs/zpool.cache written for the new pool (guid $(zpool get -H -o value guid "$pool"))"
        else
            echo "rescue: ZFS wrote no $cache; the restored zpool.cache is the old pool's" >&2
        fi
    fi
    export_pool "$pool"
    rm -f $cache
fi
say "done"
