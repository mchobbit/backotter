#!/usr/bin/env bash
# What cell.sh runs in the rescue system, as root (docs/design/mondo-testing.md,
# "Tier 3: a real restore").  bko-mondo, bko-holt, fsmeta.py and volumes.py lie beside
# this script; for `prove` repack.py too.
#
#   rescuer.sh record OUT.json.gz DISK...   fsmeta's record of the system on DISKs,
#                   mounted read-only as its own fstab says, and that of volumes.py in
#                   volumes.json.gz; with SINCE=SECONDS also the paths changed since
#                   then, NUL after each, in `changed`
#   rescuer.sh mount DISK...         only that, at /mnt/tree
#   rescuer.sh prove LIST.json SCRATCH DISK...   after `steps`: repack.py's proof of what
#                   btrfs leaves unpacked by itself, in repack.json.gz.  The DISKs with the
#                   restored system are set read-only and mounted so; and if their counters
#                   show a write or a discard all the same, there is no proof.  (Read-only
#                   alone isn't enough: a dd to such a disk still counted as a write, seen.)
#                   SCRATCH is a blank disk
#   rescuer.sh media                 mount the disk with the backup, and its ISO files
#   rescuer.sh keep                  the records of the media, as tar on stdout: all but
#                   the sets, and of these the ones cut.py reads
#   rescuer.sh sets N...             these sets, as tar on stdout
#   rescuer.sh layout                make the layout
#   rescuer.sh accept                accept it, as a front end does
#   rescuer.sh room                  whether the files fit on the accepted layout, and a
#                   check of the whole backup; nothing if that is a step of the page
#   rescuer.sh steps [LOAD-OPTION...]   the steps that the accepted page prints, as
#                   printed; each `load` with the options as well, and with those in LOAD,
#                   which don't mean a larger disk
#   rescuer.sh check                 bko-mondo check, of the whole backup
#   rescuer.sh unpack DISK           all of it, without a layout, onto one new ext4 on
#                   DISK, and fsmeta's record of that in dst.json.gz (old.sh)
#
# Each command's output is left in out/NAME.out and .err, its exit status and
# seconds in out/steps.tsv.
set -u
HERE=$(cd "$(dirname "$0")" && pwd); cd "$HERE" && mkdir -p out || exit 1
export PATH=$HERE:$PATH LC_ALL=C.UTF-8
T=/mnt/tree M=/mnt/media L=$HERE/layout.json

# t NAME CMD...: one step.
t() {
    local n=$1 s=$SECONDS rc; shift
    "$@" > "out/$n.out" 2> "out/$n.err" < /dev/null; rc=$?
    printf '%s\t%s\t%s\n' "$n" "$rc" "$((SECONDS - s))" | tee -a out/steps.tsv
    return $rc
}

mount_tree() {
    local p sub spec at opts
    mkdir -p $T; udevadm settle; vgchange -qay > /dev/null 2>&1; udevadm settle
    while read -r p; do
        mount -o ro "$p" $T || continue
        [ -s $T/etc/fstab ] && [ -d $T/usr/lib ] && break
        sub=$(cd $T && compgen -G '*/etc/fstab' | head -n 1); umount $T
        # btrfs: / is a subvolume.
        [ -z "$sub" ] || { mount -o "ro,subvol=${sub%%/*}" "$p" $T && break; }
    done < <(lsblk -nrpo PATH,FSTYPE "$@" | awk '$2 ~ /^(ext[234]|xfs|btrfs|f2fs|nilfs2|jfs)$/ && !s[$1]++ {print $1}')
    mountpoint -q $T || { echo "no file system of $* has an fstab"; return 1; }
    # In the order of the directories, so that none is hidden by a later one.
    while read -r spec at _ opts _; do
        spec=${spec//\"/}
        # On these disks alone: the rescue system can have the same file systems.
        case $spec in
        /dev/vd[a-z]*) p=$1${spec#/dev/vd?} ;;
        /dev/*) p=$spec ;;
        *) p=$(lsblk -nPpo PATH,UUID,LABEL,PARTUUID,PARTLABEL "$@" | grep -F " ${spec%%=*}=\"${spec#*=}\"" | head -n 1 | cut -d'"' -f2) ;;
        esac
        # A FAT has the modes and the owner that the options give it.
        opts=$(grep -oE ',(subvol(id)?|[ufd]mask|[ug]id)=[^,]*' <<< ",$opts" | tr -d '\n')
        mount -o "ro$opts" "$p" "$T$at" || return 1
    done < <(awk '!/^[ \t]*#/ && $2 ~ /^\/./ && $3 != "swap" && $4 !~ /(^|,)(noauto|bind)(,|$)/ && $1 ~ /^(UUID=|LABEL=|PARTUUID=|PARTLABEL=|\/dev\/)/ {print $2, $0}' $T/etc/fstab |
        sort -k1,1 | cut -d' ' -f2-)
    findmnt -rn -o TARGET,SOURCE,FSTYPE | grep "^$T"
}

media() {
    local i=0 d f
    mkdir -p /mnt/work $M
    d=$(blkid -t LABEL=mondo-work -o device) && mount -o ro "$d" /mnt/work || return 1
    # (Nothing makes labels up in here, as SELinux does on the source.)
    python3 -I -c 'import os; print("xattrs of the top of the disk for the backup:", *os.listxattr("/mnt/work"))' || return 1
    for f in /mnt/work/iso/*.iso; do
        i=$((i + 1)); mkdir -p $M/$i; mount -o loop,ro "$f" $M/$i || return 1
    done
    ls -l /mnt/work/iso
}
medium_args() { printf '%s\n' "$M"/* | sort -V | sed 'i --media'; }

# The names whose contents cut.py takes from a set.
WANTED='^/?(etc/(fstab|os-release|(debian_|lsb-|redhat-|rocky-|almalinux-|centos-)(version|release)|hostname|crypttab|raidtab|mke2fs\.conf|default/grub|default/grub\.d/.*|mdadm\.conf|mdadm/mdadm\.conf|kernel/cmdline|selinux/config|initramfs-tools/conf\.d/resume|lvm/devices/system\.devices|lvm/backup/.*)|usr/lib/(os|fedora)-release|boot/grub2?/(grub\.cfg|grubenv)|boot/loader/entries/.*|(boot/efi|efi|boot)/[Ee][Ff][Ii]/.*)$'
# Of lines DIR NAME, one of each NAME, as tar.
packed() { sort -u -k2 | awk '{print "-C" $1 "\n" $2}' | tar -cf - --mode=u+w -T -; }
keep() {
    local d f n
    for d in "$M"/*; do
        cd "$d" || return 1
        find images/all.tar.gz archives -type f ! -name '*.afio*' ! -name '*.star*' \
            \( ! -name 'slice-*' -o -name 'slice-*.00000.dat*' \) 2>/dev/null | sed "s,^,$d ,"
        for f in archives/filelist.*; do
            n=${f##*.}
            [ "$f" != "archives/filelist.$n" ] || ! grep -aqE "$WANTED" "$f" || the_set "$n"
        done
    done | packed
}
the_set() { (compgen -G "archives/$1.afio*"; compgen -G "archives/$1.star*") | sed "s,^,$PWD ,"; }
sets() {
    local d n
    for d in "$M"/*; do
        cd "$d" || return 1
        for n in "$@"; do the_set "$n"; done
    done | packed
}

layout() {
    local a; mapfile -t a < <(medium_args)
    t layout bko-mondo layout "${a[@]}" --output "$L"; t layout-json bko-mondo layout "${a[@]}" --json
    [ -s "$L" ]
}

accept() {
    local a token; mapfile -t a < <(medium_args)
    t draft-check bko-mondo layout --check "$L" "${a[@]}" --json
    token=$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1]))["token"])' out/draft-check.out)
    t accept bko-mondo layout --accept "$L" "${a[@]}" --hash "$token"
}

# The page's own lines.  Each disk of the layout, vda say, has the serial
# number mondo-vda in here, and TARGET is its link.
# Whether the report in FILE says of each file system that the files fit.
fits() { awk '/^Room for the files:/ { on = 1; next } !NF { on = 0 }
    on && / the files take about / { n++; if (!/: they fit$/) bad = 1 } END { exit bad || !n }' "$1"; }

room() {
    local a rc; mapfile -t a < <(medium_args)
    ! grep -qE '^  bko-mondo check --layout ' out/accept.out || return 0
    t room bko-mondo check --layout "$L" "${a[@]}"; rc=$?
    [ $rc = 0 ] || { [ $rc = 4 ] && fits out/room.out; }
}

steps() {
    local n=0 line name cmd rc more
    read -ra more <<< "${LOAD:-}"
    grep -E '^  bko-(mondo|holt) ' out/accept.out > out/page-steps
    while read -r line; do
        n=$((n + 1))
        # shellcheck disable=SC2001  # a group of the pattern is used
        line=$(sed 's,\(vd[a-z]\)=TARGET,\1=/dev/disk/by-id/virtio-mondo-\1,g' <<< "$line")
        case $line in
        *" layout --check "*) name=check ;; *" unpack "*) name=unpack ;;
        "bko-mondo check --layout "*) name=room ;;
        *"--through mount"*) name=mount ;; *"--only "*) name=${line##*--only }; name=${name%% *} ;;
        *) name=plan ;;
        esac
        read -ra cmd <<< "$line"; [[ $line != *"bko-holt load"* ]] || cmd+=("${more[@]}" "$@")
        t "$name" "${cmd[@]}"; rc=$?
        # How full the file systems got.
        [ "$name" != unpack ] || df -B1 --output=target,size,used,avail,itotal,iused | grep -E '^Mounted|^/mnt/bko-target' > out/df-unpack
        # unpack ends with 4 if anything isn't as in the backup, a lost name too.  So
        # does the count of the room, and with 7 if the files don't fit or may not: then
        # it goes on only with a larger disk, which has its options for `load`.
        case $name:$rc in
        *:0 | unpack:4) ;;
        room:7) [ $# -gt 0 ] || return 1 ;;
        room:4) [ $# -gt 0 ] || fits out/room.out || return 1 ;;
        *) return 1 ;;
        esac
        [ "$name" != mount ] || findmnt -R /mnt/bko-target > out/mounted
    done < out/page-steps
    [ "$n" -ge 6 ] || { echo "the page has $n steps" >&2; return 1; }
}

# Writes, sectors written and discards of each disk so far.
written() { local d; for d; do awk -v d="$d" '{print d, $5, $7, $12, $14}' "/sys/class/block/$(basename "$(readlink -f "$d")")/stat"; done; }
prove() {
    local list=$1 scratch=$2 d was rc; shift 2
    rm -f repack.json.gz; udevadm settle
    was=$(written "$@") && [ -n "$was" ] || return 1
    while read -r d; do blockdev --setro "$d" && [ "$(blockdev --getro "$d")" = 1 ] || return 1; done < <(lsblk -nrpo PATH "$@" | sort -u)
    mount_tree "$@" > out/prove-mounts 2>&1 || { cat out/prove-mounts >&2; return 1; }
    python3 -B repack.py prove "$list" $T out/mounted "$scratch" repack.json.gz; rc=$?
    umount -R $T; vgchange -qan > /dev/null 2>&1; sync
    { echo "$was"; written "$@"; } > out/prove-written
    [ "$was" = "$(written "$@")" ] || { rm -f repack.json.gz; echo "a restored disk was written to" >&2; return 1; }
    return $rc
}

check() { local a; mapfile -t a < <(medium_args); t check-media bko-mondo check "${a[@]}" --json; }

unpack() {
    local a rc; mapfile -t a < <(medium_args)
    mkdir -p /mnt/unpacked && mkfs.ext4 -q -m 0 "$1" && mount "$1" /mnt/unpacked || return 1
    t unpack bko-mondo unpack "${a[@]}" --target /mnt/unpacked; rc=$?
    [ $rc = 0 ] || [ $rc = 4 ] || return $rc     # 4: something isn't as in the backup
    umount /mnt/unpacked && mount -o ro "$1" /mnt/unpacked || return 1
    python3 -B fsmeta.py record /mnt/unpacked dst.json.gz > out/dst-record.out 2>&1
}

case ${1:-} in
record)
    o=$2; shift 2
    mount_tree "$@" > out/record-mounts 2>&1 || { cat out/record-mounts >&2; exit 1; }
    python3 -B fsmeta.py record $T "$o" > out/record.out 2>&1; rc=$?
    python3 -B volumes.py $T volumes.json.gz || rc=1
    # Beside it, what was changed since then, times and modes too.
    [ -z "${SINCE:-}" ] || find $T -newerct "@$SINCE" -printf '%P\0' > changed || rc=1
    umount -R $T; vgchange -qan > /dev/null 2>&1; exit $rc ;;
mount) shift; mount_tree "$@" ;;
prove) shift; prove "$@" ;;
media | keep | sets | layout | accept | room | steps | check | unpack) "$@" ;;
*) sed -n '2,/^set /s/^# \{0,1\}//p' "$0" >&2; exit 2 ;;
esac
