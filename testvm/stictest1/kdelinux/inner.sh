#!/bin/bash
# In the kdelinux throwaway guest, as root, from /root/bk: a scratch disk
# (vdb) laid out like the guest's: an ESP of its size (FAT32) and a btrfs
# with simple quotas, its top level mounted as the guest mounts /system, the
# ESP at @system/boot in it.  Source and targets take turns on the one pair
# of partitions, each target made as bko-holt load makes it: mkfs with the
# source's label, UUID, node size and -O squota, the subvolumes made in path
# order before the restore, the read-only flags set after it.  (One at a
# time, because two mounted btrfs can't share a UUID.)  The directories above
# the tree, the repositories and the logs are on vdc (ext4).
#
# Directions rr, uu, ru, ur; over-restic and over-rustic restore once more
# over changed files on rr and uu; "bad" is a restore broken on purpose, in
# every way breakit() knows, which judge.py has to catch one by one.
# STC_BREAK=LEG (rr, uu, ru, ur) breaks that real direction the same way, to
# see the check FAIL.
set -u
B=/root/bk RESTIC=/root/bk/restic-bko RUSTIC=/root/bk/rustic-bko W=/mnt/bkw L=/mnt/bkw/logs
export RESTIC_PASSWORD=backotter-compare RUSTIC_PASSWORD=backotter-compare LC_ALL=C RT_TMP=/tmp
. $B/rt-common.sh
P=/mnt/src/up1/up2/tree ESP=/dev/vdb1 BTR=/dev/vdb2 NR=/dev/vdb3
VA=202601010254 VB=202601020254 VC=202601030254
export LOWER_DIR=/var/lib/bko-lower
die() { echo "FAIL harness: $*"; exit 2; }
mkfs.ext4 -q -F /dev/vdc && mkdir -p $W && mount -o noatime /dev/vdc $W || die "no work disk"
mkdir -p $L
st() { echo "$1 $2" >>$L/status; }

# --- What the guest has ------------------------------------------------------
ls /boot >/dev/null      # (an automount)
rootdev=$(findmnt -n -o SOURCE /system); espdev=$(findmnt -rn -t vfat -o SOURCE | head -1)
mopts() { findmnt -n -t "$2" -o OPTIONS "$1" | tr , '\n' | grep -vE '^(subvolid=.*|subvol=.*)$' | paste -sd,; }
BOPTS=$(mopts /system btrfs) EOPTS=$(mopts /boot vfat)
[[ -b $rootdev && -b $espdev && $BOPTS == *compress=* && $EOPTS == *fmask=* ]] || die "the guest's layout: $rootdev $espdev ($BOPTS) ($EOPTS)"
{ . /etc/os-release; echo "$PRETTY_NAME $IMAGE_VERSION"; uname -r; btrfs --version | head -1
  echo "btrfs $BOPTS"; echo "ESP $EOPTS"; } >$L/env.txt
quotamode() { cat "/sys/fs/btrfs/$(findmnt -n -o UUID "$1")/qgroups/mode" 2>/dev/null || echo none; }
python3 $B/facts.py super $rootdev >$L/guest.super; quotamode /system >$L/guest.quota
fatgeom() { python3 - "$1" <<'PY'
import struct, sys
b = open(sys.argv[1], "rb").read(512)
bps, spc, res, nf = struct.unpack_from("<HBHB", b, 11)
print(f"FAT32={struct.unpack_from('<H', b, 22)[0] == 0} bps={bps} spc={spc} nfats={nf} reserved={res}")
PY
}
fatgeom $espdev >$L/guest.fat
NODE=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["nodesize"])' $L/guest.super)
FATC=$(sed 's/.*spc=\([0-9]*\).*/\1/' $L/guest.fat)

# --- The scratch disk --------------------------------------------------------
espsz=$(blockdev --getsz $espdev)
sfdisk -q --wipe always /dev/vdb >$L/sfdisk.log 2>&1 <<EOT || die "no partitions on vdb: $(tail -3 $L/sfdisk.log)"
label: gpt
size=$espsz, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="ESP"
size=5GiB, type=4F68BCE3-E8CD-4DB1-96E7-FBCAF984B709, name="KDELinux"
type=4F68BCE3-E8CD-4DB1-96E7-FBCAF984B709, name="nr"
EOT
udevadm settle
LABEL=KDELinux UUID=11111111-2222-4333-8444-555555555555 FLABEL=BKOESP FID=9363AB12
mk() {  # good|bad: the two file systems; bad: as a plain mkfs makes them
    local d
    for d in $ESP $BTR; do wipefs -a -q $d; blkdiscard -f $d >/dev/null 2>&1; done
    btrfs device scan --forget >/dev/null 2>&1
    if [[ $1 == good ]]; then
        mkfs.btrfs -q -f -L $LABEL -U $UUID -n $NODE -O squota $BTR && mkfs.vfat -F 32 -s $FATC -n $FLABEL -i $FID $ESP >/dev/null
    else
        mkfs.btrfs -q -f $BTR && mkfs.vfat -F 32 -s $FATC $ESP >/dev/null
    fi >>$L/mkfs.log 2>&1 || return 1
    udevadm settle
}
mnt() {  # TREE guest|quiet: the top level at TREE, and the ESP in it once there is an @system/boot
    local b=$BOPTS e=$EOPTS
    [[ $2 == quiet ]] && b=${b//relatime/noatime} e=${e//relatime/noatime}
    mkdir -p "$1" && mount -t btrfs -o "subvolid=5,$b" $BTR "$1" || return 1
    [[ ! -d $1/@system/boot ]] || mount -t vfat -o "$e" $ESP "$1/@system/boot"
}
umnt() { sync; umount -R "$1" || echo "umount $1 failed" >>$L/harness.err; }
# A frame is shared (a group of its own, not vdc's): a service that starts
# while a tree is mounted has the mount in its own namespace, and only a
# shared one's umount reaches it (private, the btrfs stayed busy for mkfs).
frame() { mkdir -p $W/frame/$1 "$2"; mount --bind $W/frame/$1 "$2" && mount --make-private "$2" && mount --make-shared "$2"; }
record() {  # ROOT NAME: everything known of the tree at ROOT$P's place (ROOT holds up1), freshly mounted quiet
    local r=$1 n=$2 t=$1/up1/up2/tree v=/run/bko-view m=/etc.mstack.v/etc_$VB.mstack/rw/data
    umnt $t; mnt $t quiet || { echo "remount of $n failed" >>$L/harness.err; return 1; }
    python3 $B/fsmeta.py record $r $L/$n.json
    python3 $B/facts.py subvols $t >$L/$n.subvols 2>&1
    python3 $B/facts.py fat $t/@system/boot >$L/$n.fat.json 2>$L/$n.fat.err
    python3 $B/facts.py super $BTR >$L/$n.super; quotamode $t >$L/$n.quota; fatgeom $ESP >$L/$n.fatgeom
    btrfs qgroup show --raw --sync $t >$L/$n.qgroups 2>&1
    { blkid -p -s LABEL -s UUID -s TYPE -o export $BTR | grep -v DEVNAME; blkid -p -s LABEL -s UUID -s TYPE -o export $ESP | grep -v DEVNAME; } >$L/$n.ids
    ls -1 $t/@system/boot/EFI/Linux >$L/$n.uki
    # The composed /etc: the newest mstack's upper over a lower layer, read
    # only (both as lower layers), so nothing is written to the upper.
    mkdir -p $v; mount -t overlay -o "ro,lowerdir=$t$m:$LOWER_DIR,userxattr" overlay $v 2>$L/$n.view.err && {
        python3 $B/facts.py view $v >$L/$n.view.json 2>>$L/$n.view.err; umount $v; }
}

frame src /mnt/src
mk good || die "no source file systems: $(tail -3 $L/mkfs.log)"
mkdir -p $P && mnt $P guest || die "source mount"
bash $B/fixture.sh $P tree 2>$L/fixture.err; st fixture-tree $?
mount -t vfat -o "$EOPTS" $ESP $P/@system/boot || die "the ESP at @system/boot"
bash $B/fixture.sh $P esp 2>>$L/fixture.err; st fixture-esp $?
bash $B/fixture.sh $P seal 2>>$L/fixture.err; st fixture-seal $?
findmnt -rn -o TARGET,FSTYPE,OPTIONS -R $P >$L/src.mounts
record /mnt/src src
python3 $B/facts.py placeholders $P >$L/placeholders 2>$L/placeholders.err
df -m $P $P/@system/boot >$L/df.txt
# The backups with atimes held still (relatime moves the symlinks', which
# readlink(2) reads: the second backup would see what the first moved), then
# dry runs that read everything again on the guest's own mounts (relatime).
umnt $P; mnt $P quiet
( cd /; time rt_backup $RESTIC $W/repo-restic $P ) >$L/backup-restic.log 2>&1; st backup-restic $?
( cd /; time rt_backup $RUSTIC $W/repo-rustic $P ) >$L/backup-rustic.log 2>&1; st backup-rustic $?
umnt $P; mnt $P guest
findmnt -rn -o TARGET,FSTYPE,OPTIONS -R $P >$L/backup.mounts
( cd /; time $RESTIC -r $W/repo-restic backup --dry-run --force --with-atime $P ) >$L/dry-restic.log 2>&1; st dry-restic $?
( cd /; time $RUSTIC --no-progress --no-cache -r $W/repo-rustic backup --dry-run --force --set-atime yes $P ) >$L/dry-rustic.log 2>&1; st dry-rustic $?
umnt $P; mnt $P quiet
python3 $B/fsmeta.py record /mnt/src $L/src-after.json
rt_nodes $RESTIC $W/repo-restic $P >$L/nodes-restic.txt 2>$L/nodes-restic.err
rt_nodes $RESTIC $W/repo-rustic $P >$L/nodes-rustic.txt 2>$L/nodes-rustic.err
rt_node_diff $L/nodes-restic.txt $L/nodes-rustic.txt >$L/nodes.diff 2>&1; st nodes $?
umnt /mnt/src

restore() {  # TOOL REPO TARGET
    if [[ $1 == rustic ]]; then $RUSTIC --no-progress --no-cache -r $2 restore --numeric-id latest $3
    else $RESTIC -r $2 restore latest --target $3; fi
}
target() {  # NAME good|bad: fresh file systems mounted where a restore to /mnt/d puts the tree; good: the subvolumes too
    local p t=/mnt/d$P
    frame $1 /mnt/d; mk $2 && mnt $t guest || return 1
    if [[ $2 == good ]]; then
        while read -r p _; do mkdir -p "$(dirname "$t/$p")"; btrfs -q subvolume create "$t/$p" || return 1; done <$L/src.subvols
    fi >>$L/mkfs.log 2>&1
    mkdir -p $t/@system/boot && mount -t vfat -o "$EOPTS" $ESP $t/@system/boot
}
readonly_set() {  # true|false: the source's read-only subvolumes (load's readonly_sets)
    local p f
    while read -r p f; do [[ $f != ro ]] || btrfs property set "/mnt/d$P/$p" ro $1 >>$L/mkfs.log 2>&1; done <$L/src.subvols
}
breakit() {  # everything the check should catch on a restored tree
    local t=/mnt/d$P; local d=$t/etc.mstack.v/etc_$VB.mstack/rw/data
    flip() { python3 - "$1" <<'PY'
import os, sys
st = os.stat(sys.argv[1]); f = open(sys.argv[1], "r+b"); f.seek(st.st_size // 2); c = f.read(1); f.seek(-1, 1); f.write(bytes([c[0] ^ 1])); f.close()
os.utime(sys.argv[1], ns=(st.st_atime_ns, st.st_mtime_ns))
PY
    }
    rm -f $d/whited-file; : >$d/whited-file                          # a whiteout back as an empty file
    rm -f $d/whited-later                                            # a whiteout not restored
    setfattr -x user.overlay.opaque $d/opaque                        # an opaque directory no longer opaque
    setfattr -n user.overlay.origin -v 0x00 $d/copied-up             # another mark's value
    ln -sfn /usr/share/factory/etc $t/etc.mstack.v/etc_$VA.mstack/layer@0
    flip $t/kde-linux_$VB.erofs                                      # one bit of the 1 GiB image, its times kept
    chmod 0644 $t/kde-linux_$VB.erofs
    mv $t/@system/boot/EFI/Linux/kde-linux_$VC+2-0.efi $t/@system/boot/EFI/Linux/kde-linux_$VC.efi
    flip $t/@system/boot/EFI/Linux/kde-linux_$VB+3.efi
    python3 -c 'import fcntl,os,struct,sys; fd=os.open(sys.argv[1],os.O_RDONLY); fcntl.ioctl(fd,0x40047211,struct.pack("I",0x20))' $t/@system/boot/attrs/hidden
    rm -f $t/@system/.etc.1767225600/bko-in-snapshot
    echo live >$t/@system/home/tester/.snapshots/1/snapshot/changed  # a snapshot with the live file's contents
}
for d in rr:restic:restic uu:rustic:rustic ru:restic:rustic ur:rustic:restic bad:rustic:rustic; do
    IFS=: read n b r <<<"$d"
    kind=good; [[ $n == bad ]] && kind=bad
    target $n $kind || { echo "FAIL harness: no target file systems for $n: $(tail -3 $L/mkfs.log)"; umnt /mnt/d; continue; }
    restore $r $W/repo-$b /mnt/d >$L/restore-$n.log 2>&1; st restore-$n $?
    [[ $n != bad && $n != "${STC_BREAK:-}" ]] || breakit
    [[ $kind == bad ]] || readonly_set true
    record /mnt/d/mnt/src $n
    # Once more over what is there, changed since, with rr's and uu's tool.
    if [[ $n == rr || $n == uu ]]; then
        t=/mnt/d$P; umnt $t; mnt $t guest; readonly_set false
        X=$t/@system/bko D=$t/etc.mstack.v/etc_$VB.mstack/rw/data
        chattr -i $X/immutable $X/immutable-dir && echo changed >$X/immutable && echo y >$X/immutable-dir/f && chattr +i $X/immutable $X/immutable-dir
        echo appended >>$X/append-only
        rm -f $D/whited-file; echo no-whiteout >$D/whited-file
        setfattr -x user.overlay.opaque $D/opaque; setfattr -n user.overlay.opaque -v y $D/merged
        ln -sfn /elsewhere $t/etc.mstack.v/etc_$VA.mstack/layer@0
        dd if=/dev/zero of=$t/kde-linux_$VB.erofs bs=4096 count=64 seek=1000 conv=notrunc status=none
        truncate -s 1M $t/@system/boot/EFI/Linux/kde-linux_$VA.efi; rm $t/@system/boot/EFI/Linux/kde-linux_$VC+2-0.efi
        echo changed >$t/@system/home/tester/.snapshots/1/snapshot/changed
        restore $r $W/repo-$b /mnt/d >$L/restore-over-$r.log 2>&1; st restore-over-$r $?
        readonly_set true
        record /mnt/d/mnt/src over-$r
    fi
    umnt /mnt/d
done
# One non-root run (nonroot-inner.sh) on a btrfs mounted like the guest's.
mkdir -p /mnt/nr && mkfs.btrfs -q -f -O squota $NR >>$L/mkfs.log 2>&1 && mount -t btrfs -o "${BOPTS//relatime/noatime}" $NR /mnt/nr || echo "FAIL harness: no file system for the non-root run"
NB=/var/lib/bko-bin; install -d -m 755 $NB && install -m 755 $RESTIC $RUSTIC $NB/
FSMETA_DIR=$B timeout 400 sh $B/nonroot-inner.sh /mnt/nr $NB/restic-bko $NB/rustic-bko >$L/nonroot.log 2>&1; st nonroot $?
df -m $W >>$L/df.txt
python3 $B/judge.py $L; rc=$?
tar -C $L -cf /root/bk/logs.tar . || exit 1
exit $rc  # 0: the judge got to its end (its FAILs are lines)
