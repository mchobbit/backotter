#!/bin/bash
# In the gnomeos51 throwaway guest, as root, from /root/bk: a scratch disk
# (vdb) laid out like the guest's: an ESP of its size (FAT32, the guest's
# cluster size) and a btrfs with the guest's root's node size, its top level
# mounted as the guest mounts / (subvol=/, the guest's options), the ESP at
# boot/ in it (the guest's options).  Source and targets take turns on the
# one pair of partitions, each target made as bko-holt load makes it: mkfs,
# then the subvolumes (home, srv, var/lib/portables, var/lib/machines,
# var/tmp) before the restore.  (One at a time, as kdelinux's: the same
# UUID each time.)  The directories above the tree, the repositories, the
# composed view's lower layer and the logs are on vdc (ext4).  Everything of
# ours is mounted under /run: the guest's root has no /mnt, and a directory
# made on it would show in the physical root the fixture copies.
#
# Directions rr, uu, ru, ur; over-restic and over-rustic restore once more
# over changed files on rr and uu; "bad" is a restore broken on purpose, in
# every way breakit() knows, which judge.py has to catch one by one.
# STC_BREAK=LEG (rr, uu, ru, ur) breaks that real direction the same way, to
# see the check FAIL.
set -u
B=/root/bk RESTIC=/root/bk/restic-bko RUSTIC=/root/bk/rustic-bko W=/run/bkw L=/run/bkw/logs
export RESTIC_PASSWORD=backotter-compare RUSTIC_PASSWORD=backotter-compare LC_ALL=C RT_TMP=/tmp
. $B/rt-common.sh
P=/run/bkos/up1/up2/tree ESP=/dev/vdb1 BTR=/dev/vdb2 NR=/dev/vdb3
VN=51.1-70
export LOWER_DIR=$W/lower PHYS=/run/bko-phys
die() { echo "FAIL harness: $*"; exit 2; }
mkfs.ext4 -q -F /dev/vdc && mkdir -p $W && mount -o noatime /dev/vdc $W || die "no work disk"
mkdir -p $L
st() { echo "$1 $2" >>$L/status; }

# --- What the guest has ------------------------------------------------------
ls /boot >/dev/null      # (an automount)
rootdev=$(findmnt -n -o SOURCE /); espdev=$(findmnt -rn -t vfat -o SOURCE /boot | head -1)
mopts() { findmnt -n -t "$2" -o OPTIONS "$1" | tr , '\n' | grep -vE '^(subvolid=.*|subvol=.*)$' | paste -sd,; }
BOPTS=$(mopts / btrfs) EOPTS=$(mopts /boot vfat)
[[ -b $rootdev && -b $espdev && $BOPTS == *space_cache* && $EOPTS == *fmask=* ]] || die "the guest's layout: $rootdev $espdev ($BOPTS) ($EOPTS)"
{ . /etc/os-release; echo "$PRETTY_NAME $IMAGE_VERSION"; uname -r; btrfs --version | head -1
  echo "btrfs $BOPTS"; echo "ESP $EOPTS"; cat /proc/swaps; } >$L/env.txt
# The physical root: a non-recursive bind of /, where etc/ is /etc's upper.
mkdir -p $PHYS && mount --bind / $PHYS || die "no bind of / at $PHYS"
python3 $B/facts.py super $rootdev >$L/guest.super
python3 $B/facts.py subvols $PHYS >$L/guest.subvols 2>&1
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
FATR=$(sed 's/.*reserved=\([0-9]*\).*/\1/' $L/guest.fat)

# --- The scratch disk --------------------------------------------------------
# Not the guest's GPT names or types: its own disk's by-partlabel links stay its own.
espsz=$(blockdev --getsz $espdev)
sfdisk -q --wipe always /dev/vdb >$L/sfdisk.log 2>&1 <<EOT || die "no partitions on vdb: $(tail -3 $L/sfdisk.log)"
label: gpt
size=$espsz, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="bko-esp"
size=6GiB, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="bko-root"
type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="bko-nr"
EOT
udevadm settle
LABEL=BKOROOT UUID=11111111-2222-4333-8444-555555555555 FLABEL=BKOESP FID=9363AB12
mk() {  # good|bad: the two file systems; bad: as a plain mkfs makes them, another node size
    local d
    for d in $ESP $BTR; do wipefs -a -q $d; blkdiscard -f $d >/dev/null 2>&1; done
    btrfs device scan --forget >/dev/null 2>&1
    if [[ $1 == good ]]; then
        mkfs.btrfs -q -f -L $LABEL -U $UUID -n $NODE $BTR && mkfs.vfat -F 32 -s $FATC -R $FATR -n $FLABEL -i $FID $ESP >/dev/null
    else
        mkfs.btrfs -q -f -n 32768 $BTR && mkfs.vfat -F 32 -s $FATC $ESP >/dev/null
    fi >>$L/mkfs.log 2>&1 || return 1
    udevadm settle
}
mnt() {  # TREE guest|quiet: the top level at TREE, and the ESP in it once there is a boot/
    local b=$BOPTS e=$EOPTS
    [[ $2 == quiet ]] && b=${b//relatime/noatime} e=${e//relatime/noatime}
    mkdir -p "$1" && mount -t btrfs -o "subvolid=5,$b" $BTR "$1" || return 1
    [[ ! -d $1/boot ]] || mount -t vfat -o "$e" $ESP "$1/boot"
}
umnt() { sync; umount -R "$1" || echo "umount $1 failed" >>$L/harness.err; }
# A frame is shared (a group of its own, not vdc's): a service that starts
# while a tree is mounted has the mount in its own namespace, and only a
# shared one's umount reaches it (private, the btrfs stayed busy for mkfs).
frame() { mkdir -p $W/frame/$1 "$2"; mount --bind $W/frame/$1 "$2" && mount --make-private "$2" && mount --make-shared "$2"; }
record() {  # ROOT NAME: everything known of the tree at ROOT$P's place (ROOT holds up1), freshly mounted quiet
    local r=$1 n=$2 t=$1/up1/up2/tree v=/run/bko-view
    umnt $t; mnt $t quiet || { echo "remount of $n failed" >>$L/harness.err; return 1; }
    python3 $B/fsmeta.py record $r $L/$n.json
    python3 $B/facts.py subvols $t >$L/$n.subvols 2>&1
    python3 $B/facts.py fat $t/boot >$L/$n.fat.json 2>$L/$n.fat.err
    python3 $B/facts.py super $BTR >$L/$n.super; fatgeom $ESP >$L/$n.fatgeom
    { blkid -p -s LABEL -s UUID -s TYPE -o export $BTR | grep -v DEVNAME; blkid -p -s LABEL -s UUID -s TYPE -o export $ESP | grep -v DEVNAME; } >$L/$n.ids
    ls -1 $t/boot/EFI/Linux >$L/$n.uki
    stat -c '%s %b %B' $t/swap/default-swap >$L/$n.swap 2>&1
    # The composed /etc: the restored upper over a lower layer, read only (both
    # as lower layers, trusted.overlay.* as the guest's overlay reads them), so
    # nothing is written to the upper.
    mkdir -p $v; mount -t overlay -o "ro,lowerdir=$t/etc:$LOWER_DIR" overlay $v 2>$L/$n.view.err && {
        python3 $B/facts.py view $v >$L/$n.view.json 2>>$L/$n.view.err; umount $v; }
}

frame src /run/bkos
mk good || die "no source file systems: $(tail -3 $L/mkfs.log)"
mkdir -p $P && mnt $P guest || die "source mount"
bash $B/fixture.sh $P tree >$L/fixture.out 2>$L/fixture.err; st fixture-tree $?
mount -t vfat -o "$EOPTS" $ESP $P/boot || die "the ESP at boot/"
bash $B/fixture.sh $P esp >>$L/fixture.out 2>>$L/fixture.err; st fixture-esp $?
bash $B/fixture.sh $P seal >>$L/fixture.out 2>>$L/fixture.err; st fixture-seal $?
findmnt -rn -o TARGET,FSTYPE,OPTIONS -R $P >$L/src.mounts
record /run/bkos src
df -m $P $P/boot >$L/df.txt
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
python3 $B/fsmeta.py record /run/bkos $L/src-after.json
rt_nodes $RESTIC $W/repo-restic $P >$L/nodes-restic.txt 2>$L/nodes-restic.err
rt_nodes $RESTIC $W/repo-rustic $P >$L/nodes-rustic.txt 2>$L/nodes-rustic.err
rt_node_diff $L/nodes-restic.txt $L/nodes-rustic.txt >$L/nodes.diff 2>&1; st nodes $?
du -sh $W/repo-restic $W/repo-rustic >$L/repo-size.txt 2>&1
umnt /run/bkos

restore() {  # TOOL REPO TARGET
    if [[ $1 == rustic ]]; then $RUSTIC --no-progress --no-cache -r $2 restore --numeric-id latest $3
    else $RESTIC -r $2 restore latest --target $3; fi
}
target() {  # NAME good|bad: fresh file systems mounted where a restore to /run/bkod puts the tree; good: the subvolumes too
    local p t=/run/bkod$P
    frame $1 /run/bkod; mk $2 && mnt $t guest || return 1
    if [[ $2 == good ]]; then
        while read -r p _; do mkdir -p "$(dirname "$t/$p")"; btrfs -q subvolume create "$t/$p" || return 1; done <$L/src.subvols
    fi >>$L/mkfs.log 2>&1
    mkdir -p $t/boot && mount -t vfat -o "$EOPTS" $ESP $t/boot
}
breakit() {  # everything the check should catch on a restored tree
    local t=/run/bkod$P; local e=$t/etc
    flip() { python3 - "$1" <<'PY'
import os, sys
st = os.stat(sys.argv[1]); f = open(sys.argv[1], "r+b"); f.seek(st.st_size // 2); c = f.read(1); f.seek(-1, 1); f.write(bytes([c[0] ^ 1])); f.close()
os.utime(sys.argv[1], ns=(st.st_atime_ns, st.st_mtime_ns))
PY
    }
    rm -f $e/whited-file; : >$e/whited-file                           # a whiteout back as an empty file
    rm -f $e/issue.net                                                # the guest's own whiteout not restored
    setfattr -x trusted.overlay.opaque $e/pam.d                       # the guest's opaque directory no longer opaque
    setfattr -n trusted.overlay.origin -v 0x00 $e/ssh                 # another mark's value
    rm -f $e/machine-id                                               # the restore marker
    chmod 0755 $t/.systemd-etc-workdir/work                           # the workdir's work/ open
    rm -rf $t/root/.ssh                                               # the guest's own /root
    truncate -s 1G $t/swap/default-swap; chmod 0644 $t/swap/default-swap   # the swap file
    mv $t/boot/EFI/Linux/gnomeos_$VN+3.efi $t/boot/EFI/Linux/gnomeos_$VN.efi
    flip $t/boot/EFI/Linux/gnomeos_51.1-66.efi
    python3 -c 'import fcntl,os,struct,sys; fd=os.open(sys.argv[1],os.O_RDONLY); fcntl.ioctl(fd,0x40047211,struct.pack("I",0x20))' $t/boot/attrs/hidden
    echo changed >$t/home/tester/changed
}
for d in rr:restic:restic uu:rustic:rustic ru:restic:rustic ur:rustic:restic bad:rustic:rustic; do
    IFS=: read n b r <<<"$d"
    kind=good; [[ $n == bad ]] && kind=bad
    target $n $kind || { echo "FAIL harness: no target file systems for $n: $(tail -3 $L/mkfs.log)"; umnt /run/bkod; continue; }
    ( time restore $r $W/repo-$b /run/bkod ) >$L/restore-$n.log 2>&1; st restore-$n $?
    [[ $n != bad && $n != "${STC_BREAK:-}" ]] || breakit
    record /run/bkod/run/bkos $n
    # Once more over what is there, changed since, with rr's and uu's tool
    # (the swap file left as it is: a restore makes no existing file sparse).
    if [[ $n == rr || $n == uu ]]; then
        t=/run/bkod$P; umnt $t; mnt $t guest
        X=$t/bko E=$t/etc
        chattr -i $X/immutable $X/immutable-dir && echo changed >$X/immutable && echo y >$X/immutable-dir/f && chattr +i $X/immutable $X/immutable-dir
        echo appended >>$X/append-only
        rm -f $E/whited-file; echo no-whiteout >$E/whited-file
        setfattr -x trusted.overlay.opaque $E/opaque; setfattr -n trusted.overlay.opaque -v y $E/merged
        chmod 0644 $E/machine-id; echo 00000000000000000000000000000000 >$E/machine-id
        chmod 0755 $t/.systemd-etc-workdir/work
        truncate -s 1M $t/boot/EFI/Linux/gnomeos_51.1.efi; rm $t/boot/EFI/Linux/gnomeos_$VN+3.efi
        echo changed >$t/home/tester/changed
        ( time restore $r $W/repo-$b /run/bkod ) >$L/restore-over-$r.log 2>&1; st restore-over-$r $?
        record /run/bkod/run/bkos over-$r
    fi
    umnt /run/bkod
done
# One non-root run (nonroot-inner.sh) on a btrfs mounted like the guest's.
mkdir -p /run/bkonr && mkfs.btrfs -q -f $NR >>$L/mkfs.log 2>&1 && mount -t btrfs -o "${BOPTS//relatime/noatime}" $NR /run/bkonr || echo "FAIL harness: no file system for the non-root run"
NB=/var/lib/bko-bin; install -d -m 755 $NB && install -m 755 $RESTIC $RUSTIC $NB/
FSMETA_DIR=$B timeout 400 sh $B/nonroot-inner.sh /run/bkonr $NB/restic-bko $NB/rustic-bko >$L/nonroot.log 2>&1; st nonroot $?
df -m $W >>$L/df.txt
python3 $B/judge.py $L; rc=$?
tar -C $L -cf /root/bk/logs.tar . || exit 1
exit $rc  # 0: the judge got to its end (its FAILs are lines)
