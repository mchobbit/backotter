#!/usr/bin/env bash
# cmp-wd.sh's side in the rescuer (the whole-disk comparison, the user's of
# 2026-12-23): the shapes, made, checked, put in use and used targets made.
# Run there from the share, as root:
#
#   cmp-wd-guest.sh sizes SHAPE            its disks' sizes, bytes (the host's too)
#   cmp-wd-guest.sh root DEV               a source root on DEV, left mounted at $M
#   cmp-wd-guest.sh root-done DEV          its GRUB, then unmounted
#   cmp-wd-guest.sh make SHAPE DEV...      the shape on DEV..., its fstab, crypttab and
#                                          mdadm.conf lines in $M/etc, files in it
#   cmp-wd-guest.sh check SHAPE DEV...     the bytes the shape stands for, after a boot
#   cmp-wd-guest.sh use SHAPE DEV...       as the system of $M starts it, by $M/etc's
#                                          lines (read-only, noatime)
#   cmp-wd-guest.sh rearm SHAPE            its automount waiting again
#   cmp-wd-guest.sh unuse SHAPE DEV...
#   cmp-wd-guest.sh used DEV...            a target used before: a GPT, an ext4 in it
#   cmp-wd-guest.sh edges DEV...           size, and SHA-256 of the first and last MiB
#
# M: the root's mount point (default /mnt/src).  WD_PER_SHAPE=1: a shape's fstab
# line goes to a fstab of its own, bound over $M/etc/fstab while it is in use.
# "Old GPT": sfdisk's, with its copy at the disk's end left where it was.  A line
# "BAD why" and exit 1: the shape isn't what it stands for, which is the rig's
# failure, never a verdict.
set -u

M=${M:-/mnt/src}
L=$(dirname "$(realpath "$0")")
MIB=1048576
# (A shape's place here is in its UUIDs.)
WD_ALL="ext4 f2fs swap pv luks auto md12 pext4 pbtrfs md11 md090 fat16 fatnombr fatodd fat32 fat32b code idle stage mid tail fatgrow p1 swap64 xfs copy fatidle md11s autopath mdauto mdhalf"

bad() { echo "BAD ${s:-}: $*"; exit 1; }
sizes() {
    case $1 in
        md11 | md11s | md090 | mdauto | mdhalf | copy) echo $((256 * MIB)) $((256 * MIB)) ;;
        md12) echo $((512 * MIB)) $((512 * MIB)) ;;
        xfs) echo $((512 * MIB)) ;;
        fat32 | fat32b) echo $((600 * MIB)) ;;
        fatodd | fatgrow) echo $((1000003 * 512)) ;;   # an odd number of sectors
        *) case " $WD_ALL " in *" $1 "*) echo $((256 * MIB)) ;; *) return 1 ;; esac ;;
    esac
}
[ "${1:-}" != sizes ] || { sizes "${2:-}"; exit $?; }
exec </dev/null
[ $# -ge 1 ] || { echo "usage: cmp-wd-guest.sh VERB ..." >&2; exit 2; }

nth() { local i=0 x; for x in $WD_ALL; do i=$((i + 1)); [ "$x" != "$1" ] || { echo "$i"; return 0; }; done; return 1; }
# uuid SHAPE [N]: a fixed one of the shape's; N 1: of the filesystem inside it.
uuid() { local n; n=$(nth "$1") || return 1; printf '7d1550ae-%04d-400%d-8000-%012d\n' "$n" "${2:-0}" "$n"; }
volid() { printf 'B0D1%04X\n' "$(nth "$1")"; }
bytes() { blockdev --getsize64 "$1"; }
sectors() { blockdev --getsz "$1"; }
settle() { sync; udevadm settle; }
reread() { settle; blockdev --flushbufs "$1"; blockdev --rereadpt "$1" 2>/dev/null; settle; }
zero() { dd if=/dev/zero of="$1" bs=512 seek="$2" count="$3" conv=notrunc,fsync status=none || bad "zero $1 $2 $3"; }
sect() { dd if="$1" bs=512 skip="$2" count=1 status=none; }
magic() { sect "$1" "$2" | head -c 8 | tr -d '\0'; }
primary() { [ "$(magic "$1" 1)" = "EFI PART" ]; }
backup() { [ "$(magic "$1" $(($(sectors "$1") - 1)))" = "EFI PART" ]; }
# The four entries' types, as one hex string (ee000000: a protective MBR), or "none" with no 55aa.
types() {
    [ "$(sect "$1" 0 | tail -c 2 | od -An -tx1 | tr -d ' \n')" = 55aa ] || { echo none; return; }
    local o out=""
    for o in 450 466 482 498; do out+=$(sect "$1" 0 | od -An -tx1 -j "$o" -N 1 | tr -d ' \n'); done
    echo "$out"
}
old_gpt() {  # DEV [N]: a GPT with N partitions, one over all the disk or N of 20 MiB; nothing else on it touched
    local n=${2:-1} i
    { echo "label: gpt"; if [ "$n" = 1 ]; then echo "start=2048, type=L"; else for ((i = 0; i < n; i++)); do echo "size=20M, type=L"; done; fi; } |
        sfdisk -q --wipe never --wipe-partitions never "$1" || bad "sfdisk $1"
    settle
    primary "$1" && backup "$1" || bad "sfdisk left no two GPT copies on $1"
}
no_backup() { zero "$1" $(($(sectors "$1") - 33)) 33; }
line() {  # SPEC POINT TYPE OPTS: the shape's fstab line
    local f=$M/etc/fstab
    if [ "${WD_PER_SHAPE:-}" = 1 ]; then f=$M/root/fstab-$s; cp "$M/etc/fstab" "$f" || bad "fstab"; fi
    echo "$1 $2 $3 $4 0 0" >> "$f"
}
corpus() {  # DEV [fat]: files in it
    local at=/mnt/wd-fill
    mkdir -p $at && mount "$1" $at || bad "mount $1 to fill it"
    python3 "$L/cmp-wd.py" corpus $at ${2:+--fat} || bad "the files of $1"
    sync; umount $at || bad "umount $1"
}
# ext4 DEV UUID LABEL [all]: 4 MiB smaller than DEV, unless all: mke2fs zeroes the end of what
# it is given, and what is left of a GPT there is what the shape is about (as LVM leaves it, too).
ext4() {
    local n=$((($(bytes "$1") - 4 * MIB) / 4096)); [ "${4:-}" != all ] || n=""
    mke2fs -q -F -t ext4 -E nodiscard -b 4096 -U "$2" -L "$3" "$1" $n || bad "mke2fs $1"
}
lvm_() { "$@" --devicesfile "" >/dev/null; }
md_make() {  # MD META DEV DEV: a RAID1 of two whole disks
    local md=$1 meta=$2 name=(--homehost=wdhost --name="wd-$s"); shift 2
    [ "$meta" != 0.90 ] || name=(--homehost='<none>')
    mdadm --create "$md" --run --quiet --level=1 --raid-devices=2 --metadata="$meta" --bitmap=none --assume-clean \
        --uuid="$(uuid "$s")" "${name[@]}" "$@" || bad "mdadm --create $md"
    settle
}
md_line() {  # MD META
    echo "ARRAY $1 metadata=$2 UUID=$(uuid "$s" | tr -d - | sed 's/......../&:/g; s/:$//')" >> "$M/etc/mdadm/mdadm.conf"
}
# 440 bytes that are nobody's boot code, a disk signature, and nothing else.
code() { python3 - "$1" <<'EOF' || bad "boot code on $1"
import sys
b = bytes([0xfa, 0x31, 0xc0, 0x8e, 0xd8]) + bytes((i * 37 + 11) % 251 + 1 for i in range(435))
with open(sys.argv[1], "r+b") as f:
    f.write(b + bytes.fromhex("d1b0c0de") + bytes(66) + b"\x55\xaa")
EOF
}

make() {
    local d=$1 e=${2:-} u l x
    u=$(uuid "$s") l=wd-$s
    mkdir -p "$M/srv/wd-$s"
    case $s in
        # --- in use, over an older GPT whose copy at the end is there still
        ext4) old_gpt "$d"; ext4 "$d" "$u" "$l"
            line "UUID=$u" "/srv/wd-$s" ext4 defaults; corpus "$d" ;;
        auto) old_gpt "$d"; ext4 "$d" "$u" "$l"
            line "UUID=$u" "/srv/wd-$s" auto x-systemd.automount; corpus "$d" ;;
        autopath) old_gpt "$d"; ext4 "$d" "$u" "$l"
            line "$d" "/srv/wd-$s" auto x-systemd.automount; corpus "$d" ;;
        f2fs) old_gpt "$d"; mkfs.f2fs -q -f -t 0 -U "$u" -l "$l" "$d" >/dev/null || bad mkfs.f2fs
            line "UUID=$u" "/srv/wd-$s" f2fs defaults; corpus "$d" ;;
        swap) old_gpt "$d"; mkswap -f -U "$u" -L "$l" "$d" >/dev/null || bad mkswap
            line "UUID=$u" none swap sw ;;
        pv) old_gpt "$d"; zero "$d" 0 34
            lvm_ pvcreate "$d" && lvm_ vgcreate wdvg "$d" && lvm_ lvcreate -y -L 160M -n data wdvg || bad "LVM"
            settle; ext4 /dev/wdvg/data "$(uuid pv 1)" "$l" all
            line "UUID=$(uuid pv 1)" "/srv/wd-$s" ext4 defaults; corpus /dev/wdvg/data; lvm_ vgchange -an wdvg ;;
        luks) old_gpt "$d"; x="--pbkdf argon2id --pbkdf-memory 32768 --pbkdf-parallel 1 --pbkdf-force-iterations 4"
            cryptsetup luksFormat -q --type luks2 --disable-blkid $x --uuid "$u" --label "$l" --key-file /run/wd/pass "$d" || bad luksFormat
            (umask 077; head -c 64 /dev/urandom > "$M/etc/wd-luks.key")
            cryptsetup luksAddKey -q $x --key-file /run/wd/pass "$d" "$M/etc/wd-luks.key" || bad luksAddKey
            cryptsetup open --key-file "$M/etc/wd-luks.key" "$d" wdcrypt || bad "cryptsetup open"
            ext4 /dev/mapper/wdcrypt "$(uuid luks 1)" "$l"
            echo "wdcrypt UUID=$u /etc/wd-luks.key luks" >> "$M/etc/crypttab"
            line "UUID=$(uuid luks 1)" "/srv/wd-$s" ext4 defaults; corpus /dev/mapper/wdcrypt; cryptsetup close wdcrypt ;;
        # (A 1.1 superblock is of 1024 bytes, or of 512 where it counts at most 128 roles, as
        # mdadm 4.4's does.  The first takes the old GPT's header, md11; the second leaves both
        # its copies whole, less the protective MBR, md11s.)
        md11 | md11s) x=/dev/md11; [ $s = md11 ] || x=/dev/md13
            old_gpt "$d"; old_gpt "$e"; md_make $x 1.1 "$d" "$e"; ext4 $x "$(uuid $s 1)" "$l"
            md_line $x 1.1; line "UUID=$(uuid $s 1)" "/srv/wd-$s" ext4 defaults; corpus $x; mdadm --quiet --stop $x
            [ $s != md11 ] || { zero "$d" 1 1; zero "$e" 1 1; } ;;
        md090) old_gpt "$d"; old_gpt "$e"; md_make /dev/md9 0.90 "$d" "$e"; ext4 /dev/md9 "$(uuid $s 1)" "$l" all
            md_line /dev/md9 0.90; line "UUID=$(uuid $s 1)" "/srv/wd-$s" ext4 defaults; corpus /dev/md9; mdadm --quiet --stop /dev/md9 ;;
        # (The halves of a 0.90 mirror show its ext4 at their start, and an automount of that waits.)
        mdauto) old_gpt "$d"; old_gpt "$e"; md_make /dev/md8 0.90 "$d" "$e"; ext4 /dev/md8 "$(uuid $s 1)" "$l" all
            md_line /dev/md8 0.90; line "UUID=$(uuid $s 1)" "/srv/wd-$s" ext4 x-systemd.automount; corpus /dev/md8; mdadm --quiet --stop /dev/md8 ;;
        # (mkfs.xfs zeroes both ends of a device: an image's copy doesn't.)
        xfs) old_gpt "$d"; rm -f /tmp/wd-xfs.img; truncate -s $((400 * MIB)) /tmp/wd-xfs.img
            mkfs.xfs -q -m "uuid=$u" -L "$l" /tmp/wd-xfs.img && dd if=/tmp/wd-xfs.img of="$d" bs=1M conv=notrunc,fsync status=none || bad mkfs.xfs
            rm -f /tmp/wd-xfs.img
            line "UUID=$u" "/srv/wd-$s" xfs defaults; corpus "$d" ;;
        # --- in use, over the protective MBR of a GPT no copy of which is left
        md12) for x in "$d" "$e"; do old_gpt "$x"; no_backup "$x"; done
            md_make /dev/md12 1.2 "$d" "$e"; mkfs.xfs -q -f -K -m "uuid=$(uuid $s 1)" -L "$l" /dev/md12 || bad mkfs.xfs
            md_line /dev/md12 1.2; line "UUID=$(uuid $s 1)" "/srv/wd-$s" xfs defaults; corpus /dev/md12; mdadm --quiet --stop /dev/md12 ;;
        pext4 | pbtrfs) old_gpt "$d"; sect "$d" 0 > /run/wd-pmbr
            if [ $s = pext4 ]; then ext4 "$d" "$u" "$l" all; else mkfs.btrfs -q -f -K -U "$u" -L "$l" "$d" || bad mkfs.btrfs; fi
            zero "$d" 1 1; no_backup "$d"; dd if=/run/wd-pmbr of="$d" bs=512 count=1 conv=notrunc,fsync status=none
            line "UUID=$u" "/srv/wd-$s" "${s#p}" defaults; corpus "$d" ;;
        # --- FATs, over an older GPT
        fat16 | fatnombr | fatodd | fat32 | fat32b | fatgrow | fatidle)
            old_gpt "$d"; x="-I"
            case $s in fatnombr) x="-I --mbr=n" ;; fatodd | fatgrow) x="-I -a" ;; fat32) x="-I -F 32" ;; fat32b) x="-I -F 32 -b 12" ;; esac
            mkfs.fat $x -i "$(volid $s)" -n "$(echo "WD$s" | tr a-z A-Z | cut -c1-11)" "$d" >/dev/null || bad mkfs.fat
            reread "$d"
            case $s in fatgrow | fatidle) ;; *) x=$(volid $s); line "UUID=${x:0:4}-${x:4}" "/srv/wd-$s" vfat umask=0022 ;; esac
            corpus "$d" fat ;;
        # --- in use by nothing
        code) code "$d" ;;
        stage) code "$d"; python3 -c 'import sys; f = open(sys.argv[1], "r+b"); f.seek(512); f.write((bytes(range(1, 252)) * 3)[:512])' "$d" || bad stage ;;
        mid) mke2fs -q -F -t ext4 -E "nodiscard,offset=$MIB" -b 4096 -U "$u" -L "$l" "$d" 51200 || bad mke2fs; code "$d" ;;
        tail) code "$d"; python3 -c 'import os, sys; f = open(sys.argv[1], "r+b"); f.seek(-500000, 2); f.write(b"x")' "$d" || bad tail ;;
        idle) old_gpt "$d"; ext4 "$d" "$u" "$l"; corpus "$d" ;;
        mdhalf) old_gpt "$d"; old_gpt "$e"; md_make /dev/md7 0.90 "$d" "$e"; ext4 /dev/md7 "$(uuid $s 1)" "$l" all; mdadm --quiet --stop /dev/md7 ;;
        # (Older than the GPT written over it, whose first header is damaged since.)
        p1) mkfs.btrfs -q -f -K -U "$u" -L "$l" "$d" || bad mkfs.btrfs; old_gpt "$d"; zero "$d" 1 1 ;;
        swap64) mkswap -f -p 65536 -U "$u" -L "$l" "$d" >/dev/null 2>&1 || bad mkswap
            old_gpt "$d" 2; zero "$d" 1 1 ;;
        copy) mkfs.btrfs -q -f -K -U "$u" -L "$l" "$e" || bad mkfs.btrfs; corpus "$e"
            dd if="$e" of="$d" bs=1M conv=fsync status=none; old_gpt "$d" 3; zero "$d" 1 1
            line "UUID=$u" "/srv/wd-$s" btrfs x-systemd.automount ;;
        *) bad "no such shape" ;;
    esac
    for x in "$@"; do reread "$x"; done
}

# want DEV TYPES PRIMARY BACKUP [PARTS]: the four MBR types ("none", no 55aa), whether each GPT
# header is there, and how many partitions the kernel shows.
want() {
    local d=$1 t p=0 b=0 n
    t=$(types "$d"); ! primary "$d" || p=1; ! backup "$d" || b=1
    n=$(find "/sys/block/${d#/dev/}/" -maxdepth 1 -name "${d#/dev/}[0-9]*" | wc -l)
    echo "$s $d: MBR types $t, GPT header at LBA 1: $p, at the end: $b, the kernel's partitions: $n"
    [ "$t $p $b $n" = "$2 $3 $4 ${5:-0}" ] || bad "$d: want types $2, headers $3 $4, ${5:-0} partitions"
}
# Whatever array udev assembled from the DEVs as they appeared, stopped: a dump of
# another shape's disk alone would have it, on disks that aren't in that dump.
md_free() {
    local d h
    for d; do for h in "/sys/block/${d#/dev/}/holders/md"*; do [ ! -e "$h" ] || mdadm --quiet --stop "/dev/${h##*/}" || bad "mdadm --stop ${h##*/}"; done; done
    settle
}
check() {
    local d=$1 e=${2:-}
    case $s in md*) md_free "$@" ;; esac
    case $s in
        ext4 | auto | autopath | f2fs | swap | pv | luks | idle | xfs) want "$d" none 0 1 ;;
        md11s) want "$d" none 1 1; want "$e" none 1 1 ;;
        md11 | md090 | mdauto | mdhalf) want "$d" none 0 1; want "$e" none 0 1 ;;
        md12) want "$d" ee000000 1 0; want "$e" ee000000 1 0 ;;
        pext4 | pbtrfs) want "$d" ee000000 0 0 ;;
        fatnombr) want "$d" 00000000 0 1 ;;
        # (mkfs.fat's own entry, from sector 0: the kernel shows it as a partition.)
        fat16 | fatodd | fat32 | fat32b | fatgrow | fatidle) want "$d" "$(types "$d")" 0 1 1
            case $(types "$d") in none | 00*) bad "no entry in its first sector" ;; esac
            [ "$(cat "/sys/block/${d#/dev/}/${d#/dev/}1/start")" = 0 ] || bad "its partition isn't from sector 0" ;;
        code | stage | mid | tail) want "$d" 00000000 0 0 ;;
        p1 | swap64) want "$d" ee000000 0 1 ;;
        copy) want "$d" ee000000 0 1; want "$e" none 0 0 ;;
    esac
}

fstab_of() {  # -> SPEC TYPE of the shape's line
    awk -v p="/srv/wd-$s" -v s="$s" '$1 !~ /^#/ && ($2 == p || s == "swap" && $3 == "swap") { print $1, $3; exit }' "$M/etc/fstab"
}
mnt() {
    local f; f=$(fstab_of); [ -n "$f" ] || bad "no fstab line"
    mount -t "${f#* }" -o ro,noatime "${f% *}" "$M/srv/wd-$s" || bad "mount ${f% *}"
    echo "$s: $(findmnt -n -o SOURCE,FSTYPE "$M/srv/wd-$s")"
}
unit() { systemd-escape -p "$M/srv/wd-$s"; }
arm() {
    local f n w; f=$(fstab_of); n=$(unit); [ -n "$f" ] || bad "no fstab line"
    w=${f% *}; case $w in UUID=*) w=/dev/disk/by-uuid/${w#UUID=} ;; esac
    printf '[Mount]\nWhat=%s\nWhere=%s\nType=%s\nOptions=ro,noatime\n' "$w" "$M/srv/wd-$s" "${f#* }" > "/run/systemd/system/$n.mount"
    printf '[Automount]\nWhere=%s\n' "$M/srv/wd-$s" > "/run/systemd/system/$n.automount"
    systemctl daemon-reload && systemctl start "$n.automount" || bad "the automount didn't start"
    waits
}
waits() { [ "$(findmnt -n -o FSTYPE -M "$M/srv/wd-$s" | tr '\n' ' ')" = "autofs " ] || bad "its automount isn't waiting: $(findmnt -n -o FSTYPE -M "$M/srv/wd-$s" | tr '\n' ' ')"; echo "$s: its automount waits"; }
md_up() {  # MD DEV DEV: by $M's mdadm.conf, whatever udev assembled first stopped
    local md=$1; shift
    md_free "$@"
    mdadm --quiet --assemble --config="$M/etc/mdadm/mdadm.conf" "$md" "$@" || bad "mdadm --assemble $md"
    settle; grep "^${md#/dev/} " /proc/mdstat
}
use() {
    local x k
    [ ! -f "$M/root/fstab-$s" ] || mount --bind "$M/root/fstab-$s" "$M/etc/fstab" || bad "its fstab"
    case $s in
        swap) x=$(fstab_of); swapon "${x% *}" || bad "swapon ${x% *}"; swapon --show=NAME --noheadings ;;
        pv) lvm_ vgchange -ay wdvg || bad "vgchange -ay wdvg"; settle; mnt ;;
        luks) x=$(awk '$1 == "wdcrypt" { print $2 }' "$M/etc/crypttab") k=$(awk '$1 == "wdcrypt" { print $3 }' "$M/etc/crypttab")
            [ -n "$x" ] && [ -f "$M$k" ] || bad "no crypttab line or key file"
            cryptsetup open --key-file /run/wd/pass --test-passphrase "$x" && echo "luks: the passphrase opens it" || echo "luks: the passphrase does NOT open it"
            cryptsetup open --key-file "$M$k" "$x" wdcrypt || bad "its key file doesn't open it"
            echo "luks: its key file opens it"; settle; mnt ;;
        md11) md_up /dev/md11 "$@"; mnt ;;
        md11s) md_up /dev/md13 "$@"; mnt ;;
        md090) md_up /dev/md9 "$@"; mnt ;;
        md12) md_up /dev/md12 "$@"; mnt ;;
        mdauto) md_up /dev/md8 "$@"; arm ;;
        copy) x=/dev/disk/by-uuid/$(uuid copy); echo "copy: udev's link was $(readlink "$x")"; ln -sfn "../../${2#/dev/}" "$x"; arm ;;
        auto | autopath) arm ;;
        code | idle | stage | mid | tail | fatgrow | p1 | swap64 | fatidle | mdhalf) ;;
        *) mnt ;;
    esac
}
unuse() {
    case $s in
        swap) swapoff "$1" ;;
        auto | autopath | mdauto | copy) systemctl stop "$(unit).mount" "$(unit).automount" 2>/dev/null ;;
        code | idle | stage | mid | tail | fatgrow | p1 | swap64 | fatidle | mdhalf) ;;
        *) umount "$M/srv/wd-$s" ;;
    esac
    case $s in
        pv) lvm_ vgchange -an wdvg ;; luks) cryptsetup close wdcrypt ;;
        md11) mdadm --quiet --stop /dev/md11 ;; md11s) mdadm --quiet --stop /dev/md13 ;; md090) mdadm --quiet --stop /dev/md9 ;; mdauto) mdadm --quiet --stop /dev/md8 ;; md12) mdadm --quiet --stop /dev/md12 ;;
    esac
    [ ! -f "$M/root/fstab-$s" ] || umount "$M/etc/fstab"
}

# The source's root: the rescuer's own tree, as cmp-loop.sh's 01-L source.
root() {
    local d=$1 u rc x
    sgdisk -n 1:2048:+1M -t 1:ef02 -c 1:bios -n 2:0:0 -t 2:8300 -c 2:root "$d" >/dev/null || bad "sgdisk $d"
    udevadm settle; partprobe "$d" 2>/dev/null; udevadm settle
    [ -b "${d}2" ] || bad "no ${d}2 after sgdisk"
    mkfs.ext4 -q -F -L cmproot "${d}2" || bad "mkfs.ext4 ${d}2"
    mkdir -p "$M" && mount "${d}2" "$M" || bad "mount ${d}2"
    tar -C / --one-file-system --numeric-owner --xattrs --xattrs-include='*' --acls \
        --exclude='./mnt/*' --exclude='./tmp/*' --exclude='./var/tmp/*' --exclude=./swapfile --exclude=./swap.img \
        --exclude='./usr/share/doc/*' --exclude='./usr/share/man/*' --exclude='./usr/share/locale/*' --exclude='./usr/src/*' \
        --exclude='./var/cache/apt/*' --exclude='./var/lib/apt/lists/*' --exclude='./var/log/journal/*' --exclude='./root/.cache' \
        -cf - . 2>/run/wd-tar-c.err | tar -C "$M" --numeric-owner --xattrs --xattrs-include='*' --acls -xpf - 2>/run/wd-tar-x.err
    rc=("${PIPESTATUS[@]}")
    # (tar -c's 1 is "file changed as we read it", on a live tree.)
    [ "${rc[0]}" -le 1 ] && [ "${rc[1]}" -eq 0 ] || bad "copy of the rescuer's tree: tar ${rc[*]}: $(tail -n 2 /run/wd-tar-c.err /run/wd-tar-x.err | tr '\n' ' ')"
    if mountpoint -q /boot; then
        tar -C /boot --one-file-system --numeric-owner --xattrs --xattrs-include='*' --acls -cf - . |
            tar -C "$M/boot" --numeric-owner --xattrs --xattrs-include='*' --acls -xpf - || bad "copy of the rescuer's /boot"
    fi
    u=$(blkid -s UUID -o value "${d}2")
    printf '# cmp-wd.sh: the whole-disk comparison'"'"'s source\nUUID=%s / ext4 errors=remount-ro 0 1\n' "$u" > "$M/etc/fstab"
    rm -f "$M/etc/crypttab" "$M/etc/initramfs-tools/conf.d/resume"
    # (Without one, mdadm's initramfs hook writes it in the boot stage's update-initramfs.)
    mkdir -p "$M/etc/mdadm" && printf 'HOMEHOST <ignore>\nMAILADDR root\n' > "$M/etc/mdadm/mdadm.conf" || bad "mdadm.conf"
    echo "root-uuid $u"
}
root_done() {
    local d=$1 x
    for x in dev proc sys run; do mount --rbind /$x "$M/$x" && mount --make-rslave "$M/$x" || bad "bind /$x"; done
    chroot "$M" grub-install --target=i386-pc "$d" > /run/wd-grub.log 2>&1 || bad "grub-install: $(tail -n 3 /run/wd-grub.log | tr '\n' ' ')"
    chroot "$M" update-grub >> /run/wd-grub.log 2>&1 || bad "update-grub: $(tail -n 3 /run/wd-grub.log | tr '\n' ' ')"
    for x in run sys proc dev; do umount -R "$M/$x"; done
    df -h "$M" | tail -n 1
    # The chrooted dump's LVM reads the same config: it must see the VG without --devicesfile "".
    [ "$(vgs --noheadings --devicesfile "" -o vg_name wdvg 2>/dev/null)" = "$(vgs --noheadings -o vg_name wdvg 2>/dev/null)" ] ||
        bad "the rescuer's LVM doesn't list wdvg without --devicesfile \"\" (a devices file?)"
    umount "$M" || bad "umount the source's root"
}
used() {
    local d
    for d; do
        printf 'label: gpt\nstart=2048, type=L\n' | sfdisk -q --wipe always "$d" || bad "sfdisk $d"
        settle; mke2fs -q -F -t ext4 -L was-here "${d}1" || bad "mke2fs ${d}1"
    done
    settle
}
edges() {
    local d n a b
    for d; do
        n=$(bytes "$d") || exit 1
        a=$(dd if="$d" bs=1M count=1 status=none | sha256sum | cut -c1-64)
        b=$(tail -c 1048576 "$d" | sha256sum | cut -c1-64)
        echo "${d#/dev/} $n $a $b"
    done
}

v=$1; shift; s=""
case $v in
    root) root "$@" ;;
    root-done) root_done "$@" ;;
    used) used "$@" ;;
    edges) edges "$@" ;;
    make | check | use | unuse) s=$1; shift; uuid "$s" >/dev/null || bad "no such shape"; "$v" "$@" ;;
    rearm) s=$1; systemctl stop "$(unit).mount" 2>/dev/null; waits ;;
    *) echo "cmp-wd-guest.sh: no verb $v" >&2; exit 2 ;;
esac
