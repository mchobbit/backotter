#!/bin/bash
# In the tinyhat64 throwaway guest, as root, from /root/bk: a scratch disk
# (vdb) laid out like the guest's own: an MBR with the image's id, p1 FAT16
# as the image's ESP (its geometry and volume id), p2 an XFS as TINYHAT (the
# image's features and 4 MiB log, its size as upstream computes it: content
# + 1/32 + 8 MiB, the content the guest's own boot files and a 256 MiB
# squashfs's place), p3 an XFS as THDATA (upstream's own mkfs.xfs line), p4
# for the non-root run.  The tree is vm-mount's tinyhat mode: P/run/tinyhat/esp,
# P/run/tinyhat/boot and P/persist, P's directories and the ones above it on
# vdc (ext4), with the repositories and the logs.  The source and the
# targets take turns on vdb's partitions, each target made as bko-holt load
# makes it: the FAT with the source's volume id and geometry, each XFS from
# the source's xfs_info (its UUID, label, geometry, log size and features,
# with mkfs.xfs's test variables under its minimums), TINYHAT mounted with
# its reserved block pool released (xfs_io resblks 0: its free room is less
# than what a read-write mount holds back).
#
# Directions rr, uu, ru, ur; over-restic and over-rustic restore once more
# over changed files on rr and uu; "bad" is a restore broken on purpose
# (plain mkfs, another FAT geometry, no resblks 0, and breakit()'s changes), which judge.py has to
# catch need by need.  STC_BREAK=LEG (rr, uu, ru, ur) breaks that real
# direction the same way, to see the check FAIL.
set -u
B=/root/bk RESTIC=/root/bk/restic-bko RUSTIC=/root/bk/rustic-bko W=/mnt/bkw L=/mnt/bkw/logs
export RESTIC_PASSWORD=backotter-compare RUSTIC_PASSWORD=backotter-compare LC_ALL=C RT_TMP=/tmp
. $B/rt-common.sh
P=/mnt/src/up1/up2/tree DISK=/dev/vdb ESP=/dev/vdb1 BOOT=/dev/vdb2 DATA=/dev/vdb3 NR=/dev/vdb4
EMP=run/tinyhat/esp BMP=run/tinyhat/boot DMP=persist
REALBOOT=/run/bko-realboot
export LOWER_DIR=$W/lower
BOOT_UUID=7417a700-0000-4000-8000-0000000b5002 DATA_UUID=7417a700-0000-4000-8000-0000000b5003
die() { echo "FAIL harness: $*"; exit 2; }
mkfs.ext4 -q -F /dev/vdc && mkdir -p $W && mount -o noatime /dev/vdc $W || die "no work disk"
mkdir -p $L
st() { echo "$1 $2" >>$L/status; }

# --- What the guest has ------------------------------------------------------
# Its udev rule mounts every other vfat/ext/xfs (but TINYHAT and THDATA)
# read-write under /media: not the scratch disk's.
ln -sf /dev/null /etc/udev/rules.d/90-tinyhat-automount.rules && udevadm control --reload || die "the automount rule"
ROOTN=$(cat /run/tinyhat/persistroot 2>/dev/null)
[[ $ROOTN == root-* && -d /persist/$ROOTN/upper ]] || die "no persistroot ($ROOTN)"
export ROOTN
mkdir -p $REALBOOT && mount -o ro,nouuid,noatime /dev/vda2 $REALBOOT || die "the guest's TINYHAT (vda2) beside its own mount"
POPTS=$(findmnt -n -o OPTIONS --target /persist -S /dev/vda3 | head -1)
EOPTS=$(findmnt -n -o OPTIONS -S /dev/vda1 | head -1)
[[ -n $POPTS && -n $EOPTS ]] || die "the guest's mounts: /persist ($POPTS), p1 ($EOPTS)"
# FAT's date-only atimes: reading must not move them.  tz=UTC: FAT keeps
# local times, and Tiny Hat sets the kernel's time zone (sys_tz) some time
# after boot, which moved every restored atime by an hour (TH5).
EOPTS=${EOPTS//relatime/noatime},tz=UTC
{ . /etc/os-release; echo "$PRETTY_NAME $VERSION_ID"; uname -r; mkfs.xfs -V
  echo "persist $POPTS"; echo "ESP $EOPTS"; echo "upper $ROOTN"; } >$L/env.txt
xfs_db -r -c info /dev/vda2 >$L/guest.p2.info 2>&1 || die "xfs_db of the guest's TINYHAT"
python3 $B/facts.py xfs $L/guest.p2.info >$L/guest.p2.json
xfs_info /persist >$L/guest.p3.info 2>&1 || die "xfs_info of the guest's THDATA"
python3 $B/facts.py fatgeom /dev/vda1 >$L/guest.fat
blkid -p -s UUID -s LABEL -s VERSION -o export /dev/vda1 >$L/guest.p1.ids
# Every trusted.overlay.* name on the guest's own upper and work, and their modes.
getfattr -R -h -d -m '^trusted\.overlay\.' -e hex /persist/$ROOTN 2>/dev/null | sed -n 's/=.*//p' | sort -u >$L/guest.ovlnames
stat -c '%a %n' /persist/$ROOTN/upper /persist/$ROOTN/work/work | sed "s|/persist/$ROOTN/||" >$L/guest.modes
echo $(( $(sfdisk --disk-id /dev/vda) )) >$L/guest.diskid

# --- The scratch disk --------------------------------------------------------
# p2's size as upstream sizes it: C + C/32 + 8 MiB, C the boot files (the
# guest's own) and a 256 MiB squashfs's place.
read -r p1start p1size < <(sfdisk -d /dev/vda | awk -F'[=,]' '/vda1 :/ { gsub(/ /, ""); print $2, $4 }')
real=$(du -sb $REALBOOT | cut -f1) sfs=$(stat -c %s $REALBOOT/tinyhat/root.sfs)
C=$(( real - sfs + (256 << 20) ))
P2MIB=$(( (C + C / 32 + (1 << 20) - 1) / (1 << 20) + 8 ))
echo "content $C bytes (the guest's boot files $((real - sfs)), squashfs place $((256 << 20))): p2 $P2MIB MiB" >$L/sizing
echo "the guest's: $real bytes -> $(( (real + real / 32 + (1 << 20) - 1) / (1 << 20) + 8 )) MiB (its p2 is $(( $(blockdev --getsize64 /dev/vda2) >> 20 )) MiB)" >>$L/sizing
sfdisk -q --wipe always $DISK >$L/sfdisk.log 2>&1 <<EOT || die "no partitions on $DISK: $(tail -3 $L/sfdisk.log)"
label: dos
label-id: $(cat $L/guest.diskid | xargs printf '0x%08x')
start=$p1start, size=$p1size, type=ef
size=${P2MIB}MiB, type=83, bootable
size=512MiB, type=83
type=83
EOT
udevadm settle
sfdisk -d $DISK >$L/scratch.sfdisk
python3 - $L/guest.fat <<'PY' >$L/fatargs || die "the guest's FAT geometry"
import re, sys
g = dict(re.findall(r"(\w+)=(\d+)", open(sys.argv[1]).read()))
print(f"-S {g['bps']} -s {g['spc']} -f {g['nfats']} -R {g['reserved']} -r {g['rootents']}")
PY
FATARGS=$(cat $L/fatargs) FID=$(sed -n 's/^UUID=//p' $L/guest.p1.ids | tr -d -) FLABEL=$(sed -n 's/^LABEL=//p' $L/guest.p1.ids)
mkxfs() {  # INFO DEV UUID LABEL [BYTES]: as load makes it (facts.py mkxfs)
    local w=() x
    while IFS= read -r x; do w+=("$x"); done < <(python3 $B/facts.py mkxfs "$@")
    echo "${w[*]}" >>$L/mkfs.log
    "${w[@]}"
}
mk() {  # src|good|bad: the three file systems.  src: from the guest's own; good: from the source's; bad: plain
    local d
    for d in $ESP $BOOT $DATA; do wipefs -a -q $d; blkdiscard -f $d >/dev/null 2>&1; done
    case $1 in
    src)
        mkfs.vfat -F 16 $FATARGS -i $FID ${FLABEL:+-n "$FLABEL"} $ESP &&
            mkxfs $L/guest.p2.info $BOOT $BOOT_UUID TINYHAT $(( P2MIB << 20 )) &&
            # Tiny Hat's persist script's own line (TH1), with a UUID of ours.
            env TEST_DIR=1 TEST_DEV=1 QA_CHECK_FS=xfs mkfs.xfs -q -f -K -l size=16m -L THDATA -m uuid=$DATA_UUID $DATA ;;
    good)
        mkfs.vfat -F 16 $FATARGS -i $FID ${FLABEL:+-n "$FLABEL"} $ESP &&
            mkxfs $L/src.p2.info $BOOT "$(sed -n 's/^UUID=//p' $L/src.p2.ids)" TINYHAT &&
            mkxfs $L/src.p3.info $DATA "$(sed -n 's/^UUID=//p' $L/src.p3.ids)" THDATA ;;
    bad)
        mkfs.vfat -F 16 -s 2 $ESP && mkfs.xfs -q -f $BOOT && mkfs.xfs -q -f $DATA ;;
    esac >>$L/mkfs.log 2>&1 || return 1
    udevadm settle
}
# A frame is shared (a group of its own): a service that starts while a
# tree is mounted has the mount in its own namespace, and only a shared
# one's umount reaches it.
frame() { mkdir -p $W/frame/$1 "$2"; mount --bind $W/frame/$1 "$2" && mount --make-private "$2" && mount --make-shared "$2"; }
mnt() {  # TREE good|bad|src: the three at their places in TREE (TINYHAT read-write, its pool released but for bad)
    local t=$1
    mkdir -p "$t/$EMP" "$t/$BMP" "$t/$DMP" || return 1
    mount -t xfs -o noatime $BOOT "$t/$BMP" || return 1
    xfs_io -x -c resblks "$t/$BMP" >$L/resblks.$2 2>&1
    [[ $2 == bad ]] || xfs_io -x -c "resblks 0" "$t/$BMP" >>$L/resblks.$2 2>&1 || return 1
    mount -t xfs -o "$POPTS" $DATA "$t/$DMP" && mount -t vfat -o "$EOPTS" $ESP "$t/$EMP"
}
umnt() { sync; umount -R "$1" || echo "umount $1 failed" >>$L/harness.err; }
xinfo() { xfs_db -r -c info "$1" 2>>$L/xinfo.err | sed '1s/=[^ ]*/=/'; }  # DEV: its geometry (xfs_info's lines)
ids() { local d; for d in $ESP $BOOT $DATA; do echo "$(blkid -p -s LABEL -s UUID -s TYPE -s VERSION -o export $d | grep -v DEVNAME | tr '\n' ' ')"; done; }
record() {  # ROOT NAME: everything known of the tree at ROOT$P's place (ROOT holds up1)
    local r=$1 n=$2 t=$1/up1/up2/tree v=/run/bko-view
    python3 $B/fsmeta.py record $r $L/$n.json
    python3 $B/facts.py fat $t/$EMP >$L/$n.fat.json 2>$L/$n.fat.err
    python3 $B/facts.py fatgeom $ESP >$L/$n.fatgeom
    xinfo $BOOT >$L/$n.p2.info; xinfo $DATA >$L/$n.p3.info
    python3 $B/facts.py xfs $L/$n.p2.info >$L/$n.p2.json; python3 $B/facts.py xfs $L/$n.p3.info >$L/$n.p3.json
    ids >$L/$n.ids
    blkid -p -s UUID -o export $BOOT >$L/$n.p2.ids; blkid -p -s UUID -o export $DATA >$L/$n.p3.ids
    stat -f -c '%b %a %S' $t/$BMP >$L/$n.p2.df
    # The composed /: the upper over the lower layer, both as lower layers
    # (read-only), so nothing is written to the upper.
    mkdir -p $v; mount -t overlay -o "ro,lowerdir=$t/$DMP/$ROOTN/upper:$LOWER_DIR" overlay $v 2>$L/$n.view.err && {
        python3 $B/facts.py view $v >$L/$n.view.json 2>>$L/$n.view.err; umount $v; }
}

frame src /mnt/src
mk src || die "no source file systems: $(tail -3 $L/mkfs.log)"
mkdir -p $P && mnt $P src || die "source mounts"
xinfo $BOOT >$L/src.p2.info; xinfo $DATA >$L/src.p3.info
bash $B/fixture.sh $P esp 2>$L/fixture.err; st fixture-esp $?
REALBOOT=$REALBOOT bash $B/fixture.sh $P boot 2>>$L/fixture.err; st fixture-boot $?
bash $B/fixture.sh $P data 2>>$L/fixture.err; st fixture-data $?
bash $B/fixture.sh $P seal 2>>$L/fixture.err; st fixture-seal $?
# TINYHAT read-only, as the guest mounts it.
mount -o remount,ro $P/$BMP || echo "remount of TINYHAT read-only failed" >>$L/harness.err
findmnt -rn -o TARGET,FSTYPE,OPTIONS -R $P >$L/src.mounts
record /mnt/src src
df -m $P/$EMP $P/$BMP $P/$DMP >$L/df.txt
( cd /; time rt_backup $RESTIC $W/repo-restic $P ) >$L/backup-restic.log 2>&1; st backup-restic $?
( cd /; time rt_backup $RUSTIC $W/repo-rustic $P ) >$L/backup-rustic.log 2>&1; st backup-rustic $?
python3 $B/fsmeta.py record /mnt/src $L/src-after.json
rt_nodes $RESTIC $W/repo-restic $P >$L/nodes-restic.txt 2>$L/nodes-restic.err
rt_nodes $RESTIC $W/repo-rustic $P >$L/nodes-rustic.txt 2>$L/nodes-rustic.err
rt_node_diff $L/nodes-restic.txt $L/nodes-rustic.txt >$L/nodes.diff 2>&1; st nodes $?
umnt /mnt/src

restore() {  # TOOL REPO TARGET
    if [[ $1 == rustic ]]; then $RUSTIC --no-progress --no-cache -r $2 restore --numeric-id latest $3
    else $RESTIC -r $2 restore latest --target $3; fi
}
target() {  # NAME good|bad: fresh file systems mounted where a restore to /mnt/d puts the tree
    frame $1 /mnt/d; mk $2 && mkdir -p /mnt/d$P && mnt /mnt/d$P $2
}
breakit() {  # everything the check should catch on a restored tree
    local t=/mnt/d$P; local u=$t/$DMP/$ROOTN/upper
    flip() { python3 - "$1" <<'PY'
import os, sys
st = os.stat(sys.argv[1]); f = open(sys.argv[1], "r+b"); f.seek(st.st_size // 2); c = f.read(1); f.seek(-1, 1); f.write(bytes([c[0] ^ 1])); f.close()
os.utime(sys.argv[1], ns=(st.st_atime_ns, st.st_mtime_ns))
PY
    }
    rm -f $u/usr/share/licenses/dropbear/LICENSE; : >$u/usr/share/licenses/dropbear/LICENSE   # a whiteout back as an empty file
    setfattr -x trusted.overlay.opaque $u/usr/share/licenses/zlib                            # an opaque directory no longer opaque
    setfattr -n trusted.overlay.redirect -v /elsewhere $u/newdir                             # another redirect
    setfattr -x trusted.overlay.uuid $u; chmod 0755 $u                                       # the upper root's uuid and mode
    chmod 0755 $t/$DMP/$ROOTN/work/work                                                      # work/work no longer 0
    [[ -f $t/$BMP/tinyhat/root.sfs ]] && flip $t/$BMP/tinyhat/root.sfs                       # one bit of the squashfs, its times kept
    chmod 0644 $t/$BMP/boot/grub/grub.cfg                                                    # grub.cfg readable by all
    chown -h 0:0 $t/$BMP/boot/vmlinuz; touch -r $L/src.json $t/$BMP/boot/vmlinuz             # an owner and a time of TINYHAT's
    python3 -c 'import fcntl,os,struct,sys; fd=os.open(sys.argv[1],os.O_RDONLY); fcntl.ioctl(fd,0x40047211,struct.pack("I",0x20))' $t/$EMP/attrs/hidden
}
for d in rr:restic:restic uu:rustic:rustic ru:restic:rustic ur:rustic:restic bad:rustic:rustic; do
    IFS=: read n b r <<<"$d"
    kind=good; [[ $n == bad ]] && kind=bad
    target $n $kind || { echo "FAIL harness: no target file systems for $n: $(tail -3 $L/mkfs.log)"; umnt /mnt/d; continue; }
    restore $r $W/repo-$b /mnt/d >$L/restore-$n.log 2>&1; st restore-$n $?
    [[ $n != bad && $n != "${STC_BREAK:-}" ]] || breakit
    mount -o remount,ro /mnt/d$P/$BMP || echo "remount of $n's TINYHAT read-only failed" >>$L/harness.err
    record /mnt/d/mnt/src $n
    # Once more over what is there, changed since, with rr's and uu's tool.
    if [[ $n == rr || $n == uu ]]; then
        t=/mnt/d$P; u=$t/$DMP/$ROOTN/upper X=$t/$DMP/bko
        mount -o remount,rw $t/$BMP; xfs_io -x -c "resblks 0" $t/$BMP >>$L/resblks.over-$r 2>&1
        chattr -i $X/immutable $X/immutable-dir && echo changed >$X/immutable && echo y >$X/immutable-dir/f && chattr +i $X/immutable $X/immutable-dir
        echo appended >>$X/append-only
        rm -f $u/etc/b.conf; echo no-whiteout >$u/etc/b.conf
        setfattr -x trusted.overlay.opaque $u/var/lib/pacman/local; setfattr -n trusted.overlay.redirect -v /other $u/newdir
        chmod 0700 $u; chmod 0755 $t/$DMP/$ROOTN/work/work
        rm -f $X/links/whiteout-3 $X/hardlink-c; echo copy >$X/hardlink-c
        dd if=/dev/zero of=$t/$BMP/tinyhat/root.sfs bs=4096 count=64 seek=1000 conv=notrunc status=none
        chmod 0644 $t/$BMP/boot/grub/grub.cfg; chown 0:0 $t/$BMP/boot/initramfs.img
        rm -f $t/$EMP/attrs/readonly; echo changed >$t/$EMP/attrs/system
        restore $r $W/repo-$b /mnt/d >$L/restore-over-$r.log 2>&1; st restore-over-$r $?
        mount -o remount,ro $t/$BMP
        record /mnt/d/mnt/src over-$r
    fi
    umnt /mnt/d
done
umount $REALBOOT
# One non-root run (nonroot-inner.sh) on an XFS mounted as THDATA is.
mkdir -p /mnt/nr && env TEST_DIR=1 TEST_DEV=1 QA_CHECK_FS=xfs mkfs.xfs -q -f -K $NR >>$L/mkfs.log 2>&1 && mount -t xfs -o "$POPTS" $NR /mnt/nr || echo "FAIL harness: no file system for the non-root run"
NB=/var/lib/bko-bin; install -d -m 755 $NB && install -m 755 $RESTIC $RUSTIC $NB/
FSMETA_DIR=$B timeout 400 sh $B/nonroot-inner.sh /mnt/nr $NB/restic-bko $NB/rustic-bko >$L/nonroot.log 2>&1; st nonroot $?
umount /mnt/nr
df -m $W >>$L/df.txt
python3 $B/judge.py $L; rc=$?
tar -C $L -cf /root/bk/logs.tar . || exit 1
exit $rc  # 0: the judge got to its end (its FAILs are lines)
