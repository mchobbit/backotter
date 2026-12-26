#!/bin/sh
# OtterGrind2 S3 [bb]'s round trip inside a throwaway guest (docs/design/ottergrind2.md
# §4.3), one direction: plant a hostile tree with og2-plant, list it with the OS's own tools,
# back it up with BACKUP, restore it with RESTORE, list the restore; and rt_nodes of the
# source's snapshot, of the restore's (backed up again with BACKUP), and (BACKUP not RESTORE)
# of RESTORE's own snapshot of the source.  The host (og2lib/guestrt.py) compares them.
#
# Usage: inner.sh BACKUP RESTORE     (restic or rustic; as root, in /root/og2)
# /root/og2 holds: inner.env (below), og2-plant, tree.json, restic-bko, rustic-bko (a wrapper
# plant's: the wrapper, running ...-bko.real), rt-common.sh, fsmeta.py (Linux, where python3
# is), nbtools/ (AlpineBSD: NetBSD's tools).  Writes /root/og2/out/:
#   prep.txt (BASE, ATIME yes|no, what prep did), plant.json (og2-plant's not-covered list),
#   src.list, dst.list (og2lib/listings.py's format), src.fsmeta.json, dst.fsmeta.json,
#   src.nodes, src2.nodes, dst.nodes (rt_nodes), rc.txt ("STEP EXIT" lines), sha.txt (the
#   tools' sha256 here), *.log (each step's output)
# Exit: 0 done (the tools' own exits are in rc.txt), 4 not-covered (prep could not make the
# filesystem: "not-covered: why" on stdout), 3 og2's own failure (a planter or listing fault).
#
# inner.env (KEY='value' lines): OG2_OS linux|freebsd|netbsd|openbsd|dragonfly|illumos,
# OG2_FS, OG2_PREP none|noatime|ufs-md|netbsd-ea|zfs|linux-disk, OG2_DIR (the plant base;
# prep's mount point), OG2_DISK_BYTES (linux-disk: the extra disk's size), OG2_FSMETA 1|0.
# POSIX sh (illumos' ksh, the BSDs' sh, dash), no bashisms: DragonFly root's shell is csh, so
# this is run as `sh inner.sh`.

B=$1 R=$2
G=${OG2_G:-/root/og2}           # replay.sh's: a dir of its own
OUT=$G/out
mkdir -p $OUT
. $G/inner.env
[ -d $G/nbtools ] && PATH=$G/nbtools:$PATH
PATH=$PATH:/sbin:/usr/sbin:/bin:/usr/bin:/usr/local/sbin:/usr/local/bin
LC_ALL=C                         # names are bytes; stat's %F and %HT in English
export PATH LC_ALL
RT_TMP=/tmp/og2rt
mkdir -p $RT_TMP
export RT_TMP
. $G/rt-common.sh
REPOS=$G/repos
PW=backotter-compare            # rt-common.sh's: rt_backup and rt_nodes use it
rc() { echo "$1 $2" >>$OUT/rc.txt; }
die3() { echo "og2-s3: $*"; exit 3; }

# --- prep: the plant base (BASE) and whether atimes hold still (ATIME) -------------------------------------
prep() {
    BASE=$OG2_DIR ATIME=yes
    case $OG2_PREP in
    none) ATIME=no ;;          # no remount asked: listing and backup reads may move atimes
    noatime)
        mkdir -p "$OG2_DIR"
        mp=$(df "$OG2_DIR" | awk 'NR == 2 { print $NF }')
        mount -u -o noatime "$mp" 2>/dev/null || ATIME=no ;;
    ufs-md)
        md=$(mdconfig -a -t swap -s 256m) && newfs -U "/dev/$md" >/dev/null && tunefs -a enable "/dev/$md" >/dev/null &&
            mkdir -p "$OG2_DIR" && mount -o noatime "/dev/$md" "$OG2_DIR" ||
            { echo "not-covered: no UFS md disk with POSIX.1e ACLs (mdconfig, newfs -U, tunefs -a enable)"; return 4; } ;;
    netbsd-ea)
        dd if=/dev/zero of=/root/og2s3-vnd.img bs=1048576 count=0 seek=256 2>/dev/null
        newfs -F -O 2ea -s 256m /root/og2s3-vnd.img >/dev/null &&
            vndconfig vnd3 /root/og2s3-vnd.img && mkdir -p "$OG2_DIR" &&
            { mount_ffs -o posix1eacls,noatime /dev/vnd3a "$OG2_DIR" ||
              mount_ffs -o posix1eacls,noatime /dev/vnd3d "$OG2_DIR"; } ||
            { echo "not-covered: no FFSv2ea vnd image (newfs -O 2ea, posix1eacls)"; return 4; } ;;
    zfs)
        ds=$(zfs list -H -o name / 2>/dev/null | head -n 1)
        pool=${ds%%/*}
        [ -n "$pool" ] || { echo "not-covered: no ZFS pool under /"; return 4; }
        if [ "$OG2_OS" = linux ]; then
            zfs create -o mountpoint="$OG2_DIR" -o atime=off -o acltype=posixacl -o xattr=sa "$pool/og2s3" ||
                { echo "not-covered: zfs create $pool/og2s3"; return 4; }
        else
            zfs create -o mountpoint="$OG2_DIR" -o atime=off "$pool/og2s3" ||
                { echo "not-covered: zfs create $pool/og2s3"; return 4; }
        fi ;;
    linux-disk)
        dev=$(lsblk -bdnpo NAME,SIZE 2>/dev/null | awk -v s="$OG2_DISK_BYTES" '$2 == s { print $1; exit }')
        [ -n "$dev" ] || { echo "not-covered: no $OG2_DISK_BYTES-byte disk"; return 4; }
        modprobe "$OG2_FS" 2>/dev/null
        mkdir -p "$OG2_DIR"
        mount -t "$OG2_FS" -o noatime "$dev" "$OG2_DIR" ||
            { echo "not-covered: mount -t $OG2_FS $dev (no kernel support in this guest?)"; return 4; } ;;
    *) die3 "prep $OG2_PREP?" ;;
    esac
    echo "BASE=$BASE ATIME=$ATIME PREP=$OG2_PREP FS=$(df "$BASE" | awk 'NR == 2 { print $1 }')" >$OUT/prep.txt
    return 0
}

# --- the listing (og2lib/listings.py parses it) ---------------------------------------------------------
if command -v sha256sum >/dev/null 2>&1; then
    og2_hash() { sha256sum <"$1" | cut -c1-64; }
elif [ "$(sha256 -q /dev/null 2>/dev/null | wc -c | tr -d ' ')" = 65 ]; then
    og2_hash() { sha256 -q "$1"; }
elif command -v digest >/dev/null 2>&1; then
    og2_hash() { digest -a sha256 "$1"; }
else
    og2_hash() { $G/og2-plant hash "$1"; }
fi

case $OG2_OS in
linux)
    og2_stat() { TZ=UTC stat -c 'S %F|%u|%g|%a|%h|%s|%t,%T|%.9X|%.9Y' -- "$1"; }
    og2_flags() { { [ -f "$1" ] || [ -d "$1" ]; } && [ ! -L "$1" ] &&
        lsattr -d -- "$1" 2>/dev/null | awk '{ print "F " $1 }'; }
    og2_acl() { [ -L "$1" ] || getfacl -c -E -n -p -- "$1" 2>/dev/null | sed -n 's/^\([a-z]\)/A \1/p'; }
    og2_xattrs() { getfattr -h -d -m - -e hex --absolute-names -- "$1" 2>/dev/null | sed -n 's/^\([^#]\)/X \1/p'; } ;;
freebsd|netbsd|openbsd|dragonfly)
    og2_stat() { stat -f 'S %HT|%u|%g|%Mp%Lp|%l|%z|%Hr,%Lr|%Fa|%Fm' "$1"; }
    og2_flags() { stat -f 'F 0x%Xf' "$1"; }
    og2_acl() {
        [ -L "$1" ] && return 0
        getfacl -q -n "$1" 2>/dev/null | sed -n 's/^[ 	]*\([a-z]\)/A \1/p'
        [ -d "$1" ] && getfacl -q -n -d "$1" 2>/dev/null | sed -n 's/^[ 	]*\([a-z]\)/D \1/p'
        return 0
    }
    og2_xattrs() {
        for ns in user system; do
            for n in $(lsextattr -q -h $ns "$1" 2>/dev/null); do
                echo "X $ns.$n=$(getextattr -q -h -x $ns "$n" "$1" 2>/dev/null | tr -d ' \n')"
            done
        done
    } ;;
illumos)
    GSTAT=/usr/gnu/bin/stat                       # GNU coreutils' (OmniOS: not on root's PATH)
    [ -x $GSTAT ] || GSTAT=stat
    og2_stat() { TZ=UTC $GSTAT -c 'S %F|%u|%g|%a|%h|%s|%t,%T|%.9X|%.9Y' "$1"; }
    og2_flags() { [ -L "$1" ] || /usr/bin/ls -d/v "$1" 2>/dev/null | tail -n +2 | tr -d ' \t' | sed 's/^/F /'; }
    og2_acl() { [ -L "$1" ] || /usr/bin/ls -dV "$1" 2>/dev/null | tail -n +2 | sed 's/^[ 	]*/A /'; }
    og2_xattrs() {
        { [ -f "$1" ] || [ -d "$1" ]; } && [ ! -L "$1" ] || return 0
        runat "$1" 'for a in *; do case $a in SUNWattr_r[ow]) ;; *) [ -f "$a" ] &&
            echo "X attr.$a=$(od -An -tx1 "$a" | tr -d " \n")" ;; esac; done' 2>/dev/null
        return 0
    } ;;
*) die3 "OG2_OS $OG2_OS?" ;;
esac

og2_list() {  # ROOT: every name below ROOT (not ROOT, not sockets), one block each
    (cd "$1" || exit 3
     find . | LC_ALL=C sort | while IFS= read -r p; do
        [ "$p" = . ] && continue
        [ -S "$p" ] && continue
        echo "P $p"
        og2_stat "$p"
        if [ -L "$p" ]; then
            echo "L $(readlink "$p")"
        elif [ -f "$p" ]; then
            echo "H $(og2_hash "$p")"
        fi
        og2_flags "$p"
        og2_acl "$p"
        og2_xattrs "$p"
     done)
}

# --- the round trip -------------------------------------------------------------------------------------
restore() {  # TOOL REPO SRC DST
    if rt_is_rustic "$1"; then
        RUSTIC_PASSWORD=$PW "$1" --no-progress --no-cache -r "$2" restore --numeric-id --sparse by-content "latest:$3" "$4"
    else
        RESTIC_PASSWORD=$PW "$1" -r "$2" restore -q --sparse "latest:$3" --target "$4"
    fi
}

prep >$OUT/prep.log 2>&1
s=$?
if [ $s -ne 0 ]; then
    cat $OUT/prep.log
    exit $s
fi
SRC=$BASE/src DST=$BASE/dst
rm -rf "$SRC" "$DST" $REPOS
mkdir -p "$SRC" $REPOS
for f in restic-bko rustic-bko restic-bko.real rustic-bko.real og2-plant; do
    [ -f $G/$f ] && echo "$(og2_hash $G/$f) $f"
done >$OUT/sha.txt

$G/og2-plant plant $G/tree.json "$SRC" >$OUT/plant.json 2>$OUT/plant.err
s=$?; rc plant $s
[ $s -eq 0 ] || die3 "og2-plant exit $s: $(tail -n 3 $OUT/plant.err)"
og2_list "$SRC" >$OUT/src.list 2>$OUT/src.list.err || die3 "listing the source failed"
if [ "${OG2_FSMETA:-0}" = 1 ] && command -v python3 >/dev/null 2>&1 && [ -f $G/fsmeta.py ]; then
    python3 $G/fsmeta.py record "$SRC" $OUT/src.fsmeta.json >$OUT/fsmeta.log 2>&1; rc fsmeta-src $?
fi

rt_backup $G/$B-bko $REPOS/r1 "$SRC" >$OUT/backup.log 2>&1; s=$?; rc backup $s
if [ $s -eq 0 ]; then
    rt_nodes $G/restic-bko $REPOS/r1 "$SRC" >$OUT/src.nodes 2>$OUT/nodes.err; rc nodes-src $?
fi
if [ "$B" != "$R" ]; then
    rt_backup $G/$R-bko $REPOS/r2 "$SRC" >$OUT/backup2.log 2>&1; s2=$?; rc backup2 $s2
    [ $s2 -eq 0 ] && { rt_nodes $G/restic-bko $REPOS/r2 "$SRC" >$OUT/src2.nodes 2>>$OUT/nodes.err; rc nodes-src2 $?; }
fi
if [ $s -eq 0 ]; then
    restore $G/$R-bko $REPOS/r1 "$SRC" "$DST" >$OUT/restore.log 2>&1; rc restore $?
    if [ -d "$DST" ]; then
        og2_list "$DST" >$OUT/dst.list 2>$OUT/dst.list.err || die3 "listing the restore failed"
        if [ -f $OUT/src.fsmeta.json ]; then
            python3 $G/fsmeta.py record "$DST" $OUT/dst.fsmeta.json >>$OUT/fsmeta.log 2>&1; rc fsmeta-dst $?
        fi
        rt_backup $G/$B-bko $REPOS/r3 "$DST" >$OUT/backup3.log 2>&1; s3=$?; rc backup3 $s3
        [ $s3 -eq 0 ] && { rt_nodes $G/restic-bko $REPOS/r3 "$DST" >$OUT/dst.nodes 2>>$OUT/nodes.err; rc nodes-dst $?; }
    fi
fi
echo OG2-INNER-DONE
exit 0
