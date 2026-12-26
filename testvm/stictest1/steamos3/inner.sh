#!/bin/bash
# In the steamos3 throwaway guest, as root, from /root/bk: a scratch disk
# laid out like the guest's: its eight GPT partitions, with their names,
# types, attributes and sizes (home 4 GiB), and one more for the non-root
# run.  The file systems are made as Valve's installer makes them, the FAT
# ones with the guest's geometry, and mounted as the guest mounts them, the
# btrfs with compress-force=zstd, as bko-holt load does for its restore: the
# tree of docs/design/steamos.md ("One tree convention"), the booted slot
# (S) at /, /var, /efi, /esp and /home, the other (O) at /var/mnt.  Source
# and targets take turns on the one disk, so that each target has the
# source's labels, UUIDs and volume IDs (two mounted btrfs can't share a
# UUID).  The directories above the tree, the repositories and the logs are
# on the second disk (ext4).  Everything of ours is mounted under /run: the
# guest's /mnt is a symlink into its 256 MiB /var.
#
# The whole of it once for each label form (STC_FORMS): "installer" (esp, efi
# twice, rootfs twice, var twice, home) and "image" (Valve's system image:
# efi-A, efi-B, var-A, var-B).  Directions rr, uu, ru, ur; over-restic and
# over-rustic restore once more over changed files on rr and uu; "bad" is a
# restore broken on purpose, in every way breakit() knows, which judge.py has
# to catch one by one.  STC_BREAK=LEG (rr, uu, ru, ur) breaks that real
# direction the same way, to see the check FAIL.
#
# STC_DISK, STC_WORK: the two disks (default: by vm-run's NVMe serials).
set -u
B=/root/bk RESTIC=/root/bk/restic-bko RUSTIC=/root/bk/rustic-bko W=/run/bkw LL=/run/bkw/logs G=/run/bkguest
export RESTIC_PASSWORD=backotter-compare RUSTIC_PASSWORD=backotter-compare LC_ALL=C RT_TMP=/tmp GUESTFS=$G
. $B/rt-common.sh
SRC=/run/bkos P=/run/bkos/up1/up2/tree DST=/run/bkod
L=$LL
die() { echo "FAIL harness: $*"; exit 2; }
st() { echo "$1 $2" >>$L/status; }
by_serial() { local d; for d in /sys/block/nvme*n1; do [[ $(tr -d ' ' <$d/device/serial 2>/dev/null) == "$1" ]] && echo /dev/${d##*/}; done; }
DISK=${STC_DISK:-$(by_serial backotter1)} WORKD=${STC_WORK:-$(by_serial backotter2)}
[[ -b $DISK && -b $WORKD && $DISK != "$WORKD" ]] || die "no scratch disks (NVMe serials backotter1, backotter2): '$DISK' '$WORKD'"
mkfs.ext4 -q -F $WORKD && mkdir -p $W && mount -o noatime $WORKD $W || die "no work disk"
mkdir -p $LL

# --- What the guest has ------------------------------------------------------
ls /esp /efi >/dev/null      # (automounts)
rootdev=$(findmnt -nv -o SOURCE /) gdisk=/dev/$(lsblk -no PKNAME "$(findmnt -nv -o SOURCE /)" | head -1)
declare -A GP PART      # GPT name -> the guest's partition, the scratch's
while read -r path name; do [[ -n $name ]] && GP[$name]=$path; done < <(lsblk -nro PATH,PARTLABEL $gdisk)
for k in esp efi-A efi-B rootfs-A rootfs-B var-A var-B home; do [[ -b ${GP[$k]:-} ]] || die "the guest's disk $gdisk has no $k"; done
S="" O=""
[[ $rootdev == "${GP[rootfs-A]}" ]] && S=A O=B
[[ $rootdev == "${GP[rootfs-B]}" ]] && S=B O=A
[[ -n $S ]] || die "/ is on $rootdev, no slot's rootfs"
mopts() { findmnt -n -t "$2" -o OPTIONS "$1" | head -1 | tr , '\n' | grep -vE '^(subvolid=.*|subvol=.*|ro|rw|compress.*)$' | paste -sd,; }
declare -A OPTS=([rootfs]="$(mopts / btrfs),compress-force=zstd" [var]=$(mopts /var ext4) [home]=$(mopts /home ext4) [efi]=$(mopts /efi vfat) [esp]=$(mopts /esp vfat))
for k in rootfs var home efi esp; do [[ ${OPTS[$k]} == *relatime* ]] || die "the guest's mount options for $k: ${OPTS[$k]}"; done
{ . /etc/os-release; echo "$PRETTY_NAME ${VERSION_ID:-} ${BUILD_ID:-}, slot $S"; uname -r; btrfs --version | head -1; mkfs.ext4 -V 2>&1 | head -1
  for k in rootfs var home efi esp; do echo "$k ${OPTS[$k]}"; done; } >$LL/env.txt
python3 $B/gpt.py $gdisk >$LL/guest.gpt
python3 $B/facts.py super $rootdev >$LL/guest.super
python3 $B/facts.py ext ${GP[var-$S]} >$LL/guest.ext-var; python3 $B/facts.py ext ${GP[home]} >$LL/guest.ext-home
{ btrfs property get -ts / ro; btrfs property get -t inode / compression; } >$LL/guest.ro 2>&1
fatgeom() {  # DEV: "16 512 8 2 1": the FAT's bits, bytes a sector, sectors a cluster, FATs, reserved sectors
    python3 - "$1" <<'PY'
import struct, sys
b = open(sys.argv[1], "rb").read(512)
bps, spc, res, nf, _, t16, _, fsz16 = struct.unpack_from("<HBHBHHBH", b, 11)
tot = t16 or struct.unpack_from("<I", b, 32)[0]
rootents = struct.unpack_from("<H", b, 17)[0]
fsz = fsz16 or struct.unpack_from("<I", b, 36)[0]
n = (tot - res - nf * fsz - (rootents * 32 + bps - 1) // bps) // spc
print(32 if not fsz16 else 16 if n >= 4085 else 12, bps, spc, nf, res)
PY
}
for k in esp efi-A efi-B; do echo "$k $(fatgeom ${GP[$k]})"; done >$LL/guest.fat
# The guest's eight file systems without what is mounted over them.
mkdir -p $G/{root,var,efi,esp,home,oroot,ovar,oefi}
mount --bind / $G/root && mount --bind /var $G/var && mount --bind /efi $G/efi && mount --bind /esp $G/esp && mount --bind /home $G/home &&
    mount -t btrfs -o ro,rescue=nologreplay ${GP[rootfs-$O]} $G/oroot && mount -t ext4 -o ro,noload ${GP[var-$O]} $G/ovar && mount -t vfat -o ro ${GP[efi-$O]} $G/oefi ||
    die "the guest's file systems at $G"

# --- The scratch disk --------------------------------------------------------
{ echo "label: gpt"
  tail -n +2 $LL/guest.gpt | while read -r _ _ size type attrs name; do
      [[ $name == home ]] && size=$((4 << 21))
      echo "size=$size, type=$type, name=\"$name\""
      [[ $attrs == 0x0 ]] || echo "the guest's $name has GPT attributes $attrs: not made" >>$LL/harness.err
  done
  echo 'size=1048576, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="bko-nr"'; } >$LL/sfdisk.in
sfdisk -q --wipe always $DISK <$LL/sfdisk.in >$LL/sfdisk.log 2>&1 || die "no partitions on $DISK: $(tail -3 $LL/sfdisk.log)"
udevadm settle
p=$DISK; [[ $DISK == *[0-9] ]] && p=${DISK}p
while read -r n _ _ _ _ name; do PART[$name]=$p$n; done < <(tail -n +2 $LL/guest.gpt)
NR=${p}9
for k in "${PART[@]}" $NR; do [[ -b $k ]] || die "no $k"; done
python3 $B/gpt.py $DISK >$LL/scratch.gpt

MOUNTS="rootfs-$S:. var-$S:var efi-$S:efi esp:esp home:home rootfs-$O:var/mnt var-$O:var/mnt/var efi-$O:var/mnt/efi"
declare -A UUID=([esp]=BC0A0001 [efi-A]=BC0A0002 [efi-B]=BC0A0003
    [rootfs-A]=11111111-2222-4333-8444-00000000000a [rootfs-B]=11111111-2222-4333-8444-00000000000b
    [var-A]=22222222-2222-4333-8444-00000000000a [var-B]=22222222-2222-4333-8444-00000000000b [home]=33333333-2222-4333-8444-000000000001)
NODE=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["nodesize"])' $LL/guest.super)
# (Which block size a small ext4 gets depends on the e2fsprogs: the guest's, as load gives it.)
extopt() { python3 -c 'import json,sys; e=json.load(open(sys.argv[1])); print("-b", e["Block size"], "-I", e["Inode size"])' $LL/guest.ext-$1; }
VAROPT=$(extopt var) HOMEOPT=$(extopt home)
# (Newer btrfs-progs make a block group tree by default; Valve's rootfs has none.)
BGT=$(python3 -c 'import json,sys; print("" if json.load(open(sys.argv[1]))["compat_ro"] & 8 else "-O ^block-group-tree")' $LL/guest.super)
label() {  # GPT-NAME: its file system's label in this form
    case $FORM:$1 in installer:efi-?) echo efi ;; installer:var-?) echo var ;; *:rootfs-?) echo rootfs ;; *) echo "$1" ;; esac
}
mk() {  # good|bad: the eight file systems; bad: without labels, UUIDs and volume IDs, the btrfs with another node size
    local k d lab bits bps spc nf res
    for k in "${!PART[@]}"; do
        d=${PART[$k]}; wipefs -a -q $d; blkdiscard -f $d >/dev/null 2>&1; btrfs device scan --forget $d >/dev/null 2>&1
        lab=()
        case $k in
        rootfs-*)
            if [[ $1 == good ]]; then mkfs.btrfs -q -f -d single -m dup -n $NODE $BGT -L "$(label $k)" -U ${UUID[$k]} $d
            else mkfs.btrfs -q -f -d single -m dup -n 32768 $BGT $d; fi ;;
        var-*) [[ $1 == good ]] && lab=(-L "$(label $k)" -U "${UUID[$k]}"); mkfs.ext4 -q -F $VAROPT "${lab[@]}" $d ;;
        home) [[ $1 == good ]] && lab=(-L home -U "${UUID[$k]}"); mkfs.ext4 -q -F -O casefold -T huge $HOMEOPT "${lab[@]}" $d && tune2fs -m 0 $d ;;
        *)
            read -r _ bits bps spc nf res < <(grep "^$k " $LL/guest.fat)
            [[ $1 == good ]] && lab=(-n "$(label $k)" -i "${UUID[$k]}")
            mkfs.vfat -F $bits -S $bps -s $spc -f $nf -R $res "${lab[@]}" $d ;;
        esac >>$L/mkfs.log 2>&1 || { echo "mkfs of $k ($d) failed" >>$L/mkfs.log; return 1; }
    done
    udevadm settle
}
mnt() {  # TREE guest|quiet: the eight file systems at TREE, on the guest's mount options; quiet: noatime
    local m k at o
    for m in $MOUNTS; do
        k=${m%%:*} at=$1/${m#*:}
        [[ -d $at ]] || mkdir -p "$at" || return 1
        o=${OPTS[${k%-[AB]}]}; [[ $2 == quiet ]] && o=${o//relatime/noatime}
        mount -o "$o" ${PART[$k]} "$at" 2>>$L/harness.err || return 1
    done
}
umnt() { sync; umount -R "$1" || echo "umount $1 failed" >>$L/harness.err; }
# A frame is shared (a group of its own, not the work disk's): a service that
# starts while a tree is mounted has the mount in its own namespace, and only
# a shared one's umount reaches it (private, the btrfs stays busy for mkfs).
frame() { mkdir -p $W/frame/$FORM-$1 "$2"; mount --bind $W/frame/$FORM-$1 "$2" && mount --make-private "$2" && mount --make-shared "$2"; }
view() {  # OUT ROOTFS VAR: the slot's composed /etc/bko, read only (both as lower layers), so nothing is written to the upper
    local v=/run/bko-view
    mkdir -p $v
    mount -t overlay -o "ro,noatime,lowerdir=$3/lib/overlays/etc/upper:$2/etc,redirect_dir=follow,metacopy=on,index=off" overlay $v 2>$1.err && {
        python3 $B/facts.py view $v/bko >$1.json 2>>$1.err; umount $v; }
}
record() {  # ROOT NAME: everything known of the tree at ROOT$P's place (ROOT holds up1), freshly mounted quiet
    local r=$1 n=$2 t=$1/up1/up2/tree k
    # Measured, not judged: what the restore itself left (load sets ro after it).
    { btrfs property get -ts $t ro; btrfs property get -ts $t/var/mnt ro; } >$L/$n.ro 2>&1
    umnt $t; mnt $t quiet || { echo "remount of $n failed" >>$L/harness.err; return 1; }
    { python3 $B/facts.py used $t; python3 $B/facts.py used $t/var/mnt; } >$L/$n.used 2>&1
    command -v compsize >/dev/null && compsize -x $t >$L/$n.compsize 2>&1
    python3 $B/fsmeta.py record $r $L/$n.json
    python3 $B/facts.py casefold $t/home >$L/$n.casefold.json 2>$L/$n.casefold.err
    for k in esp efi var/mnt/efi; do python3 $B/fatattr.py $t/$k $L/$n.fat-${k//\//-}.json; done
    for k in esp efi-A efi-B; do echo "$k $(fatgeom ${PART[$k]})"; done >$L/$n.fatgeom
    for k in rootfs-A rootfs-B; do python3 $B/facts.py super ${PART[$k]}; done >$L/$n.super
    for k in var-A var-B home; do python3 $B/facts.py ext ${PART[$k]}; done >$L/$n.ext
    for k in esp efi-A efi-B rootfs-A rootfs-B var-A var-B home; do
        echo "$k $(for x in TYPE LABEL UUID; do blkid -p -s $x -o value ${PART[$k]} | grep . || echo -; done | paste -sd' ')"
    done >$L/$n.ids
    view $L/$n.view-self $t $t/var; view $L/$n.view-other $t/var/mnt $t/var/mnt/var
}
viewrw() {  # ROOT NAME: the booted slot's /etc mounted read-write as 3.9's initrd mounts it, read, and written through (the tree's last use)
    local t=$1/up1/up2/tree u=$1/up1/up2/tree/var/lib/overlays/etc v=/run/bko-view
    mkdir -p $v
    mount -t overlay -o "noatime,lowerdir=$t/etc,upperdir=$u/upper,workdir=$u/work,redirect_dir=on,metacopy=on,index=off" overlay $v 2>$L/$2.viewrw.err || return
    python3 $B/facts.py view $v/bko >$L/$2.viewrw.json 2>>$L/$2.viewrw.err
    { echo written >$v/bko/written.conf && rm $v/bko/keep.conf && [[ -c $u/upper/bko/keep.conf && -f $u/upper/bko/written.conf ]] && echo ok >$L/$2.viewrw.write; } 2>>$L/$2.viewrw.err
    umount $v
}
restore() {  # TOOL REPO TARGET
    if [[ $1 == rustic ]]; then $RUSTIC --no-progress --no-cache -r $2 restore --numeric-id latest $3
    else $RESTIC -r $2 restore latest --target $3; fi
}
flip() {  # FILE: one bit of it, its times kept
    python3 - "$1" <<'PY'
import os, sys
st = os.stat(sys.argv[1]); f = open(sys.argv[1], "r+b"); f.seek(st.st_size // 2); c = f.read(1); f.seek(-1, 1); f.write(bytes([c[0] ^ 1])); f.close()
os.utime(sys.argv[1], ns=(st.st_atime_ns, st.st_mtime_ns))
PY
}
breakit() {  # everything the check should catch on a restored tree
    local t=${DST:?}$P; local u=$t/var/lib/overlays/etc/upper/bko o=$t/var/mnt/var/lib/overlays/etc/upper f=$t/home/deck/.local/share/Steam/steamapps
    chattr -F "$f/compatdata/220/pfx/drive_c/Empty"                   # an empty +F directory without it
    mv "$f/common/Half-Life 2/bin" $t/home/bin-was                    # one with entries made anew without it
    mkdir "$f/common/Half-Life 2/bin"; chattr -F "$f/common/Half-Life 2/bin"; echo dll >"$f/common/Half-Life 2/bin/Engine.DLL"
    mkdir $t/home/deck/.steam-new; chattr +F $t/home/deck/.steam-new  # and one that is new
    rm -f $u/deleted.conf; : >$u/deleted.conf                         # a whiteout back as an empty file
    rm -f $u/sub/gone.conf                                            # a whiteout not restored
    setfattr -x trusted.overlay.opaque $u/replaced.d                  # an opaque directory no longer opaque
    setfattr -n trusted.overlay.redirect -v /elsewhere $u/newdir      # another mark's value
    setfattr -x trusted.overlay.origin $o                             # the mark on the other upper's root
    flip $t/usr/share/bko/text0; flip $t/var/mnt/usr/share/bko/random
    rm -f $t/efi/bko/MixedCase.Txt; flip $t/var/mnt/efi/bko/big
    python3 -c 'import fcntl,os,struct,sys; fd=os.open(sys.argv[1],os.O_RDONLY); fcntl.ioctl(fd,0x40047211,struct.pack("I",0x20))' $t/esp/bko/attrs/hidden
    chmod 0751 $t/var/mnt/var/lib/overlays/etc; echo changed >$t/var/lib/bko/empty
}
change() {  # on a restored tree, before the restore over it
    local t=${DST:?}$P x; local u=$t/var/lib/overlays/etc/upper/bko f=$t/home/deck/.local/share/Steam/steamapps
    for x in $t/bko $t/var/lib/bko $t/home/bko $t/var/mnt/bko $t/var/mnt/var/lib/bko; do
        chattr -i $x/immutable $x/immutable-dir && echo changed >$x/immutable && echo y >$x/immutable-dir/f && chattr +i $x/immutable $x/immutable-dir &&
            echo appended >>$x/append-only && echo "$x changed"
    done
    rm -f $u/deleted.conf && echo no-whiteout >$u/deleted.conf && setfattr -x trusted.overlay.opaque $u/replaced.d &&
        setfattr -n trusted.overlay.opaque -v y $u/merged.d && setfattr -n trusted.overlay.redirect -v /elsewhere $u/newdir && echo "upper changed"
    echo changed >"$f/common/HALF-LIFE 2/hl2.exe" && chmod 0777 "$f/compatdata/220/pfx/drive_c/Empty" && rm "$f/compatdata/220/pfx/drive_c/windows/System32/Kernel32.dll" &&
        chattr -d "$f/compatdata/220/pfx/drive_c/Marked" && echo "casefold tree changed"
    truncate -s 1M $t/esp/bko/big && rm $t/efi/bko/UPPER.TXT && truncate -s 1M $t/usr/share/bko/text1 && echo "the rest changed"
}

run() {  # one label form, $FORM, its logs in $L
    local n b r kind
    frame src $SRC
    mk good || { echo "FAIL harness: no source file systems ($FORM): $(tail -3 $L/mkfs.log)"; return 1; }
    mnt $P guest || { echo "FAIL harness: source mounts ($FORM): $(tail -3 $L/harness.err)"; umnt $SRC; return 1; }
    FIXLOG=$L bash $B/fixture.sh $P >$L/fixture.out 2>$L/fixture.err; st fixture $?
    findmnt -rn -o TARGET,FSTYPE,OPTIONS -R $P >$L/src.mounts
    record $SRC src
    df -m $P $P/var $P/home $P/esp $P/efi $P/var/mnt $P/var/mnt/var $P/var/mnt/efi >$L/df.txt
    # The backups with atimes held still (relatime moves the symlinks', which
    # readlink(2) reads: the second backup would see what the first moved), then
    # dry runs that read everything again on the guest's own mounts (relatime).
    umnt $P; mnt $P quiet
    ( cd /; time rt_backup $RESTIC $W/repo-restic $P ) >$L/backup-restic.log 2>&1; st backup-restic $?
    ( cd /; time rt_backup $RUSTIC $W/repo-rustic $P ) >$L/backup-rustic.log 2>&1; st backup-rustic $?
    umnt $P; mnt $P guest
    ( cd /; time $RESTIC -r $W/repo-restic backup --dry-run --force --with-atime $P ) >$L/dry-restic.log 2>&1; st dry-restic $?
    ( cd /; time $RUSTIC --no-progress --no-cache -r $W/repo-rustic backup --dry-run --force --set-atime yes $P ) >$L/dry-rustic.log 2>&1; st dry-rustic $?
    umnt $P; mnt $P quiet
    python3 $B/fsmeta.py record $SRC $L/src-after.json
    rt_nodes $RESTIC $W/repo-restic $P >$L/nodes-restic.txt 2>$L/nodes-restic.err
    rt_nodes $RESTIC $W/repo-rustic $P >$L/nodes-rustic.txt 2>$L/nodes-rustic.err
    rt_node_diff $L/nodes-restic.txt $L/nodes-rustic.txt >$L/nodes.diff 2>&1; st nodes $?
    du -sh $W/repo-restic $W/repo-rustic >$L/repo-size.txt 2>&1
    umnt $SRC
    for d in rr:restic:restic uu:rustic:rustic ru:restic:rustic ur:rustic:restic bad:rustic:rustic; do
        IFS=: read -r n b r <<<"$d"
        kind=good; [[ $n == bad ]] && kind=bad
        frame $n $DST; mk $kind && mnt $DST$P guest || { echo "FAIL harness: no target file systems for $n ($FORM): $(tail -3 $L/mkfs.log)"; umnt $DST; continue; }
        ( time restore $r $W/repo-$b $DST ) >$L/restore-$n.log 2>&1; st restore-$n $?
        [[ $n != bad && $n != "${STC_BREAK:-}" ]] || breakit >$L/break-$n.log 2>&1
        record $DST$SRC $n
        # Once more over what is there, changed since, with rr's and uu's tool.
        if [[ $n == rr || $n == uu ]]; then
            umnt $DST$P; mnt $DST$P guest
            change >$L/over-$r.before 2>&1
            ( time restore $r $W/repo-$b $DST ) >$L/restore-over-$r.log 2>&1; st restore-over-$r $?
            record $DST$SRC over-$r
        fi
        [[ $n == bad ]] || viewrw $DST$SRC $n
        umnt $DST
    done
    rm -rf ${W:?}/repo-restic ${W:?}/repo-rustic
    df -m $W >>$L/df.txt
}
for FORM in ${STC_FORMS:-installer image}; do
    L=$LL/$FORM; mkdir -p $L; run
done
L=$LL
# One non-root run (nonroot-inner.sh) on a file system made and mounted as home.
mkdir -p /run/bkonr && mkfs.ext4 -q -F -O casefold -T huge $NR >>$L/mkfs-nr.log 2>&1 && mount -t ext4 -o "${OPTS[home]//relatime/noatime}" $NR /run/bkonr || echo "FAIL harness: no file system for the non-root run"
NB=$W/bin; install -d -m 755 $NB && install -m 755 $RESTIC $RUSTIC $NB/
FSMETA_DIR=$B timeout 400 sh $B/nonroot-inner.sh /run/bkonr $NB/restic-bko $NB/rustic-bko >$L/nonroot.log 2>&1; st nonroot $?
python3 $B/judge.py $LL; rc=$?
tar -C $LL -cf /root/bk/logs.tar . || exit 1
exit $rc  # 0: the judge got to its end (its FAILs are lines)
