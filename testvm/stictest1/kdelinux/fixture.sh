#!/bin/bash
# The fixture for kdelinux (KDE Linux; docs/design/kde-linux.md, "Tests"):
# T: a fresh btrfs's top level with simple quotas, mounted as the guest mounts
# /system.  Three steps, the caller mounting the ESP at T/@system/boot after
# the first:
#   fixture.sh T tree    the subvolumes, the mstacks, the image files and the
#                        general checklist in @system/bko
#   fixture.sh T esp     the ESP's files at T/@system/boot
#   fixture.sh T seal    what has to come last: immutable flags, the times of
#                        the directories above T
# LOWER_DIR: where the composed view's lower layer is made (tree).
# What can't be made is reported on stderr, as "fixture: skipped: ..." or by
# the command that failed (the judge fails on any line but chattr -p's skip,
# which btrfs refuses).
set -u
T=$1 WHAT=$2
VA=202601010254 VB=202601020254 VC=202601030254
skip() { echo "fixture: skipped: $*" >&2; }
try() { "$@" 2>/dev/null || skip "$*"; }
flag() { chattr "+$1" "$2" 2>/dev/null && [[ $(lsattr -d "$2" | cut -d' ' -f1) == *"$1"* ]] || skip "chattr +$1 $2"; }
fat() {  # PATH ATTRS: FAT_IOCTL_SET_ATTRIBUTES
    python3 -c 'import fcntl,os,struct,sys; fd=os.open(sys.argv[1],os.O_RDONLY); fcntl.ioctl(fd,0x40047211,struct.pack("I",int(sys.argv[2],0))); os.close(fd)' "$1" "$2" ||
        skip "FAT attributes $2 on $1"
}
sv() { btrfs -q subvolume create "$1" >/dev/null 2>&1 || skip "btrfs subvolume create $1"; }
image() {  # FILE BYTES: BYTES of data that compresses 16:1 at most (64 KiB random, repeated through each MiB)
    python3 -c 'import os,sys
n=int(sys.argv[2])
with open(sys.argv[1],"wb") as f:
    while n>0:
        b=(os.urandom(65536)*16)[:n]; f.write(b); n-=len(b)' "$1" "$2"
}

case $WHAT in
tree)
S=$T/@system
sv "$S"; chmod 0555 "$S"
for d in boot proc sys dev run usr home opt root var var/lib var/log; do mkdir "$S/$d"; done
chmod 0750 "$S/root"
for d in srv var/lib/portables var/lib/machines var/tmp; do sv "$S/$d"; done
chmod 0700 "$S/var/lib/portables" "$S/var/lib/machines"; chmod 1777 "$S/var/tmp"
ln -s usr/bin "$S/bin"; ln -s usr/lib "$S/lib"; ln -s usr/lib "$S/lib64"; ln -s usr/bin "$S/sbin"
# @system/etc, from the guest's own, and the migration's read-write snapshot
# of it; then the installer's /etc moves on.
sv "$S/etc"
cp -a --preserve=all /system/@system/etc/. "$S/etc/" 2>/dev/null || skip "copy of /system/@system/etc"
echo "0123456789abcdef0123456789abcdef" >"$S/etc/machine-id"; chmod 0444 "$S/etc/machine-id"
echo before >"$S/etc/bko-changed"; echo gone >"$S/etc/bko-deleted"; chown 1234:5678 "$S/etc/bko-changed"
sync
btrfs -q subvolume snapshot "$S/etc" "$S/.etc.1767225600" >/dev/null 2>&1 || skip "the .etc snapshot"
echo after, and longer >"$S/etc/bko-changed"; rm -f "$S/etc/bko-deleted"
echo only-here >"$S/.etc.1767225600/bko-in-snapshot"

# etc.mstack.v: VA's mstack, VB's a snapshot of it that moved on.
M=$T/etc.mstack.v A=$M/etc_$VA.mstack B=$M/etc_$VB.mstack
mkdir "$M"; sv "$A"; chmod 0755 "$A"
ln -s /sysusr/usr/share/factory/etc "$A/layer@0"
mkdir -p "$A/rw/data" "$A/rw/work/work" "$A/rw/work/index"; chmod 0000 "$A/rw/work/work"
D=$A/rw/data
# The guest's own upper (the booted version's), marks and all.
G=/system/etc.mstack.v/etc_$(sed -n 's/^IMAGE_VERSION=//p' /etc/os-release | tr -d '"').mstack
[[ -d $G/rw/data ]] && cp -a --preserve=all "$G/rw/data/." "$D/" || skip "copy of $G/rw/data"
# Whiteouts (char 0:0): of a file, of a directory, with an owner, deep.
mknod "$D/whited-file" c 0 0; mknod "$D/whited-dir" c 0 0
mknod "$D/whited-owned" c 0 0; chown 1234:5678 "$D/whited-owned"; chmod 0600 "$D/whited-owned"
mkdir -p "$D/merged/deep"; mknod "$D/merged/deep/whited" c 0 0
touch -d '2011-01-01 01:01:01.123456789' "$D/whited-file"
# Opaque directories (user.overlay.opaque=y), one of them empty; a merged
# one; the marks overlayfs leaves with userxattr, binary values among them.
mkdir "$D/opaque" "$D/opaque-empty"; echo upper >"$D/opaque/upper-file"
for d in opaque opaque-empty; do try setfattr -n user.overlay.opaque -v y "$D/$d"; done
try setfattr -n user.overlay.impure -v y "$D/merged"
try setfattr -n user.overlay.origin -v 0x00fb21008100112233445566778899aabbccddeeff00fe "$D/merged"
try setfattr -n user.overlay.uuid -v 0x00112233445566778899aabbccddeeff "$D"
try setfattr -n user.overlay.impure -v y "$D"
echo upper >"$D/copied-up"
try setfattr -n user.overlay.origin -v 0x00fb1d008100ff00fe01fd02fc03fb04fa05f906f8 "$D/copied-up"
try setfattr -n user.overlay.nlink -v U+1 "$D/copied-up"
echo redirected >"$D/other-marks"; try setfattr -n user.overlay.redirect -v /some/where "$D/other-marks"
try setfattr -n user.overlay.upper -v 0x00fb "$A/rw/work/index"
try setfattr -n user.not-overlay -v kept "$D/other-marks"
# work/index holds what overlayfs's index does: a hard link of an upper file
# and a whiteout.
ln "$D/copied-up" "$A/rw/work/index/00fb1d00"; mknod "$A/rw/work/index/00fb1d01" c 0 0
echo "$VA" >"$D/bko-version"
# The lower layer of the composed view (made beside the tree, not in it).
mkdir -p "${LOWER_DIR:?}"/{whited-dir,opaque,opaque-empty,merged/deep,lower-dir}
for f in whited-file whited-owned whited-dir/f opaque/lower-file opaque-empty/lower-file merged/lower-file merged/deep/whited \
         merged/deep/seen lower-dir/f copied-up lower-only; do echo "lower $f" >"$LOWER_DIR/$f"; done
sync
btrfs -q subvolume snapshot "$A" "$B" >/dev/null 2>&1 || skip "the snapshot $B"
echo "$VB" >"$B/rw/data/bko-version"; rm "$B/rw/data/other-marks"
mknod "$B/rw/data/whited-later" c 0 0; echo "lower later" >"$LOWER_DIR/whited-later"
cp /etc/os-release "$M/origin-for_$VB.os-release"

# The images: sysupdate's (nocow C, 0444) of 1 GiB, standing for an erofs,
# with its .caibx; the installer's (nocompress m, 0644).
I=$T/kde-linux_$VB.erofs
touch "$I"; flag C "$I"; head -c 1G /dev/urandom >"$I"; chmod 0444 "$I"; touch -d '2026-01-02 02:54:00.5' "$I"
touch "$I.caibx"; flag C "$I.caibx"; head -c 300K /dev/urandom >"$I.caibx"; chmod 0444 "$I.caibx"
touch "$T/kde-linux_$VA.erofs"; flag m "$T/kde-linux_$VA.erofs"; head -c 8M /dev/urandom >"$T/kde-linux_$VA.erofs"

# A home subvolume with snapper's layout: .snapshots a subvolume, in it
# read-only snapshots of the home.
H=$S/home/tester
sv "$H"; chown 1000:1000 "$H"; chmod 0700 "$H"
head -c 2M /dev/urandom >"$H/doc"; echo one >"$H/changed"; echo x >"$H/deleted"; chown 1000:1000 "$H"/*
try setfattr -n user.xdg.origin.url -v https://example.org/ "$H/doc"; setfacl -m u:1234:r "$H/doc" || skip setfacl
sv "$H/.snapshots"; chmod 0750 "$H/.snapshots"
for i in 1 2; do
    mkdir "$H/.snapshots/$i"; echo "<?xml version=\"1.0\"?><snapshot><num>$i</num></snapshot>" >"$H/.snapshots/$i/info.xml"
    sync; btrfs -q subvolume snapshot -r "$H" "$H/.snapshots/$i/snapshot" >/dev/null 2>&1 || skip "read-only snapshot $i"
    echo "after $i" >"$H/changed"; rm -f "$H/deleted"
done

# The general checklist, in @system/bko.
K=$S/bko; mkdir "$K"; mkdir -p "$K/real"
for f in /usr/bin/passwd /usr/bin/su /usr/bin/mount /usr/bin/newuidmap /etc/shadow /etc/hostname /etc/ssh/sshd_config; do
    try cp -a --preserve=all "$f" "$K/real/$(basename "$f")"
done
touch "$K/no-such-user"; chown 1234:5678 "$K/no-such-user"
install -m 0644 /dev/null "$K/setuid"; chown 1234:5678 "$K/setuid"; chmod 4755 "$K/setuid"
mkdir "$K/sticky-dir" "$K/setgid-dir"; chmod 1777 "$K/sticky-dir"; chmod 2775 "$K/setgid-dir"; chown 0:5678 "$K/setgid-dir"; chmod 2775 "$K/setgid-dir"
install -m 7777 /dev/null "$K/all-special"; chown 4294967294:4294967294 "$K/all-special"; chmod 7777 "$K/all-special"
echo x >"$K/mode-0"; chmod 0 "$K/mode-0"
touch "$K/acl-file"; try setfacl -m u:1234:rwx,g:5678:r,m::rwx "$K/acl-file"
mkdir "$K/acl-dir"; try setfacl -m u:1234:rx -m d:u:1234:rwx,d:o::- "$K/acl-dir"; echo inherited >"$K/acl-dir/file"
touch "$K/xattr-file"
try setfattr -n user.binary -v 0x00ff10fe7f00 "$K/xattr-file"; try setfattr -n user.empty -v "" "$K/xattr-file"
try setfattr -n trusted.backotter -v root-only "$K/xattr-file"; try setfattr -n security.bko -v sec "$K/xattr-file"
for i in $(seq 1 40); do try setfattr -n "user.many$i" -v "v$i" "$K/xattr-file"; done
touch "$K/xattr-huge"; try setfattr -n user.huge -v "$(head -c 15000 /dev/zero | tr '\0' y)" "$K/xattr-huge"
try setfattr -n trusted.overlay.opaque -v y "$K/acl-dir"
ln -s xattr-file "$K/xattr-symlink"; try setfattr -h -n trusted.link -v l "$K/xattr-symlink"
cp /usr/bin/true "$K/cap-binary"; try setcap cap_net_raw,cap_net_admin+ep "$K/cap-binary"
cp /usr/bin/true "$K/cap-v3"; try setcap -n 1234 cap_net_raw+ep "$K/cap-v3"
echo linked >"$K/hardlink-a"; mkdir "$K/sub"; ln "$K/hardlink-a" "$K/sub/hardlink-b"
ln -s /nonexistent/target "$K/symlink-dangling"
mknod "$K/chardev" c 1 3; mknod "$K/blockdev" b 7 0; mknod "$K/chardev-big" c 511 1048575; mkfifo "$K/fifo"
python3 -c 'import socket, sys; socket.socket(socket.AF_UNIX).bind(sys.argv[1])' "$K/socket"
truncate -s 1G "$K/sparse"; echo start | dd of="$K/sparse" conv=notrunc status=none
echo middle | dd of="$K/sparse" bs=1M seek=512 conv=notrunc status=none
truncate -s 64M "$K/sparse-allhole"; fallocate -l 16M "$K/preallocated" || skip fallocate
touch "$K/name with spaces" "$K/new"$'\n'"line" "$K/"$'\xff\xfe'"-not-utf8" "$K/$(printf 'n%.0s' {1..255})"
X="$K/deep$(printf '/level%s' {1..40})"; mkdir -p "$X"; touch "$X/bottom"; touch "$K/empty"; mkdir "$K/empty-dir"
echo project >"$K/projid-file"; try chattr -p 42 "$K/projid-file"
touch -d '1970-01-02 00:00:00.123456789' "$K/old"; touch -d '2100-01-01 12:00:00.987654321' "$K/future"
touch -h -d '1960-05-06 07:08:09.5' "$K/symlink-dangling"
echo atime >"$K/atime"; touch -m -d '2002-03-04 05:06:07.111111111' "$K/atime"; touch -a -d '2003-04-05 06:07:08.222222222' "$K/atime"
for c in zstd lzo zlib; do
    touch "$K/compress-$c"; try setfattr -n btrfs.compression -v $c "$K/compress-$c"; yes "compressible $c" | head -c 2M >"$K/compress-$c"
done
touch "$K/nocow"; flag C "$K/nocow"; head -c 1M /dev/urandom >"$K/nocow"
mkdir "$K/nocow-dir"; flag C "$K/nocow-dir"; echo inherited >"$K/nocow-dir/f"
;;
esp)
E=$T/@system/boot
cd "$E" || exit 1
# The guest's own loaders and loader configuration, with times and attributes.
mkdir -p EFI/Linux
for d in EFI/BOOT EFI/systemd loader; do cp -R --preserve=timestamps "/boot/$d" "$E/$(dirname "$d")/" || skip "copy of /boot/$d"; done
# UKI-sized files: blessed, not yet tried, tried once and not good; the
# addons' directory, counter-less and counted.
image "EFI/Linux/kde-linux_$VA.efi" 252820992
image "EFI/Linux/kde-linux_$VB+3.efi" 252825088
image "EFI/Linux/kde-linux_$VC+2-0.efi" 120000001
mkdir "EFI/Linux/kde-linux_$VA.efi.extra.d" "EFI/Linux/kde-linux_$VC+2-0.efi.extra.d"
echo addon >"EFI/Linux/kde-linux_$VA.efi.extra.d/bko.addon.efi"; echo counted >"EFI/Linux/kde-linux_$VC+2-0.efi.extra.d/bko.addon.efi"
touch -d '2026-01-02T02:54:00' "EFI/Linux/kde-linux_$VB+3.efi"
mkdir attrs; cd attrs || exit 1
echo h >hidden; fat hidden 0x22
echo s >system; fat system 0x24
echo n >archive-cleared; fat archive-cleared 0
echo r >readonly; fat readonly 0x21
mkdir hidden-dir; echo in >hidden-dir/f; fat hidden-dir 0x12
: >"name with spaces"; : >MixedCase.Txt; : >UPPER.TXT; : >"a+b,c;d=e[f]"; : >"$(printf '\303\251')-utf8"
touch -d 1980-01-01T00:00:00 fat-min; touch -d 2107-12-31T23:59:58 fat-max
echo atime >atime; touch -m -d 2002-03-04T05:06:08 atime; touch -a -d 2003-04-05T00:00:00 atime
;;
seal)
K=$T/@system/bko
echo append >"$K/append-only"; flag a "$K/append-only"
touch "$K/nodump"; flag d "$K/nodump"; touch "$K/noatime"; flag A "$K/noatime"
echo fixed >"$K/immutable"; flag i "$K/immutable"
mkdir "$K/immutable-dir"; echo in >"$K/immutable-dir/f"; flag i "$K/immutable-dir"
touch -d '2001-02-03 04:05:06' "$K"
U2=$(dirname "$T") U1=$(dirname "$(dirname "$T")")
chown 1234:5678 "$U1"; chmod 0710 "$U1"; try setfattr -n user.above -v up1 "$U1"
chmod 1755 "$U2"; try setfattr -n trusted.above -v up2 "$U2"
touch -d '1999-09-09 09:09:09.123' "$U2"; touch -d '1998-08-08 08:08:08.456' "$U1"
;;
esac
exit 0
