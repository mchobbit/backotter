#!/bin/bash
# The fixture for gnomeos51 (GNOME OS 51; docs/design/gnome-os.md, "Tests",
# GN6): T is a fresh btrfs's top level, as the guest mounts its root at /
# (subvol=/).  Three steps, the caller mounting the ESP at T/boot after the
# first:
#   fixture.sh T tree    the top level as the guest's physical root has it:
#                        /etc's upper and the confext's workdir, the
#                        subvolumes, /var, /root, the swap file, a home, and
#                        the general checklist in bko/
#   fixture.sh T esp     the ESP's files at T/boot
#   fixture.sh T seal    what has to come last: immutable flags, the top
#                        level's mode and times, the directories above T
# PHYS: the guest's physical root (a non-recursive bind of /, so its etc/ is
# the overlay's upper, not the composed /etc).  LOWER_DIR: where the composed
# view's lower layer is made (tree), outside the tree.
# What can't be made is reported on stderr, as "fixture: skipped: ..." or by
# the command that failed (the judge fails on any line but chattr -p's skip,
# which btrfs refuses).  Notes on how the swap file's header was made go to
# stdout.
set -u
T=$1 WHAT=$2 G=${PHYS:?}
VN=51.1-70     # a version sysupdate would put next to the guest's two
SWAPSIZE=33255370752   # /swap/default-swap on the 8 GiB guest (GN1, GN2)
skip() { echo "fixture: skipped: $*" >&2; }
try() { "$@" 2>/dev/null || skip "$*"; }
flag() { chattr "+$1" "$2" 2>/dev/null && [[ $(lsattr -d "$2" | cut -d' ' -f1) == *"$1"* ]] || skip "chattr +$1 $2"; }
fat() {  # PATH ATTRS: FAT_IOCTL_SET_ATTRIBUTES
    python3 -c 'import fcntl,os,struct,sys; fd=os.open(sys.argv[1],os.O_RDONLY); fcntl.ioctl(fd,0x40047211,struct.pack("I",int(sys.argv[2],0))); os.close(fd)' "$1" "$2" ||
        skip "FAT attributes $2 on $1"
}
sv() { btrfs -q subvolume create "$1" >/dev/null 2>&1 || skip "btrfs subvolume create $1"; }
like() { chmod --reference="$1" "$2" && chown -h --reference="$1" "$2" || skip "mode and owner of $2 from $1"; }
image() {  # FILE BYTES: BYTES of data that compresses 16:1 at most (64 KiB random, repeated through each MiB)
    python3 -c 'import os,sys
n=int(sys.argv[2])
with open(sys.argv[1],"wb") as f:
    while n>0:
        b=(os.urandom(65536)*16)[:n]; f.write(b); n-=len(b)' "$1" "$2"
}

case $WHAT in
tree)
# The top level's own entries: the mount points (empty directories) and the
# merged-usr symlinks, as the guest has them.
for e in "$G"/* "$G"/.[!.]*; do
    [[ -e $e || -L $e ]] || continue
    n=${e##*/}
    case $n in etc|var|root|home|srv|swap|.systemd-etc-workdir) continue ;; esac
    if [[ -L $e ]]; then ln -s "$(readlink "$e")" "$T/$n" && touch -h -r "$e" "$T/$n" || skip "symlink $n"
    elif [[ -d $e ]]; then mkdir "$T/$n" && like "$e" "$T/$n" && touch -r "$e" "$T/$n" || skip "directory $n"
    else skip "top-level $n (neither a directory nor a symlink)"; fi
done
# The confext's workdir: overlayfs's work/ in it (mode 0).
W=$T/.systemd-etc-workdir
mkdir -m 0700 "$W" && mkdir "$W/work" && chmod 0 "$W/work" || skip "the workdir"
# The subvolumes load's format makes at the top level, as the guest has them.
mkdir -p "$T/var/lib"
for s in home srv var/lib/portables var/lib/machines var/tmp; do sv "$T/$s"; [[ -d $G/$s ]] && like "$G/$s" "$T/$s"; done
# /var and /root: the guest's own (our files in root/bk left out).
cp -a --preserve=all "$G/var/." "$T/var/" || skip "copy of the guest's /var"
cp -a --preserve=all "$G/root" "$T/root" && rm -rf "$T/root/bk" || skip "copy of the guest's /root"
like "$G/var" "$T/var"
# /etc's upper: the guest's own, with its marks (trusted.overlay.*: origin,
# impure, uuid, opaque; the builder's whiteout etc/issue.net), and the
# restore marker etc/machine-id (0444).
cp -a --preserve=all "$G/etc" "$T/etc" || skip "copy of the guest's /etc upper"
E=$T/etc
[[ -c $E/issue.net && -f $E/machine-id ]] || skip "the guest's upper lacks issue.net's whiteout or machine-id"
# More marks: whiteouts (char 0:0) of a file, of a directory, with an owner,
# deep; opaque directories, one of them empty; a merged one; the other marks
# overlayfs leaves (origin, nlink, redirect), binary values among them.
mknod "$E/whited-file" c 0 0; mknod "$E/whited-dir" c 0 0
mknod "$E/whited-owned" c 0 0; chown 1234:5678 "$E/whited-owned"; chmod 0600 "$E/whited-owned"
mkdir -p "$E/merged/deep"; mknod "$E/merged/deep/whited" c 0 0
touch -d '2011-01-01 01:01:01.123456789' "$E/whited-file"
mkdir "$E/opaque" "$E/opaque-empty"; echo upper >"$E/opaque/upper-file"
for d in opaque opaque-empty; do try setfattr -n trusted.overlay.opaque -v y "$E/$d"; done
try setfattr -n trusted.overlay.impure -v y "$E/merged"
try setfattr -n trusted.overlay.origin -v 0x00fb21008100112233445566778899aabbccddeeff00fe "$E/merged"
echo upper >"$E/copied-up"
try setfattr -n trusted.overlay.origin -v 0x00fb1d008100ff00fe01fd02fc03fb04fa05f906f8 "$E/copied-up"
try setfattr -n trusted.overlay.nlink -v U+1 "$E/copied-up"
echo redirected >"$E/other-marks"; try setfattr -n trusted.overlay.redirect -v /some/where "$E/other-marks"
try setfattr -n trusted.not-overlay -v kept "$E/other-marks"
# The lower layer of the composed view (beside the tree, not in it): what the
# whiteouts and opaque directories hide, the guest's own among them.
mkdir -p "${LOWER_DIR:?}"/{whited-dir,opaque,opaque-empty,merged/deep,lower-dir,pam.d,colord,ssh}
for f in issue.net whited-file whited-owned whited-dir/f opaque/lower-file opaque-empty/lower-file merged/lower-file merged/deep/whited \
         merged/deep/seen lower-dir/f copied-up lower-only pam.d/lower-file colord/lower-file ssh/lower-file; do echo "lower $f" >"$LOWER_DIR/$f"; done
# The swap file as the guest makes it at boot: /swap a plain directory,
# default-swap nocow (C), 0600, sparse, only its header page written (the
# live one's, read from the active swap file; mkswap's if that can't be read).
mkdir "$T/swap" && like "$G/swap" "$T/swap"
X=$T/swap/default-swap
touch "$X"; chmod 0600 "$X"; flag C "$X"
if dd if="$G/swap/default-swap" of="$X" bs=4096 count=1 conv=notrunc status=none 2>/dev/null && [[ $(stat -c %s "$X") == 4096 ]] &&
   grep -q SWAPSPACE2 <(tail -c 10 "$X"); then echo "swap header: the live file's"
else truncate -s 0 "$X"; truncate -s "$SWAPSIZE" "$X"; mkswap -q "$X" >/dev/null 2>&1 || skip "mkswap $X"; echo "swap header: mkswap's"; fi
truncate -s "$SWAPSIZE" "$X"
touch -r "$G/swap/default-swap" "$X"
# A home (homed isn't used: a plain directory in the home subvolume).
H=$T/home/tester
mkdir "$H"; chown 1000:1000 "$H"; chmod 0700 "$H"
head -c 2M /dev/urandom >"$H/doc"; echo one >"$H/changed"; chown 1000:1000 "$H"/*
try setfattr -n user.xdg.origin.url -v https://example.org/ "$H/doc"; setfacl -m u:1234:r "$H/doc" || skip setfacl
mkdir -p "$T/srv/www"; echo served >"$T/srv/www/index.html"

# The general checklist, in bko/.
K=$T/bko; mkdir "$K"; mkdir -p "$K/real"
for f in /usr/bin/passwd /usr/bin/su /usr/bin/mount /usr/bin/newuidmap /usr/bin/newgidmap /etc/shadow /etc/hostname /etc/ssh/sshd_config; do
    [[ -e $f ]] && try cp -a --preserve=all "$f" "$K/real/$(basename "$f")"
done
touch "$K/no-such-user"; chown 1234:5678 "$K/no-such-user"
install -m 0644 /dev/null "$K/setuid"; chown 1234:5678 "$K/setuid"; chmod 4755 "$K/setuid"
mkdir "$K/sticky-dir" "$K/setgid-dir"; chmod 1777 "$K/sticky-dir"; chown 0:5678 "$K/setgid-dir"; chmod 2775 "$K/setgid-dir"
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
touch "$K/nocompress"; flag m "$K/nocompress"; head -c 1M /dev/urandom >"$K/nocompress"
;;
esp)
E=$T/boot
cd "$E" || exit 1
# The guest's own ESP: shim (EFI/org.gnome.os, EFI/BOOT with its fallback),
# systemd-boot, the two UKIs, loader/ (keys, random-seed, the mixin, entries.srel).
cp -R --preserve=timestamps /boot/EFI /boot/loader "$E/" || skip "copy of the guest's ESP"
# A UKI as sysupdate writes it (TriesLeft=3: +3), with an addon directory; the
# credentials -tpm's ESP has.
image "EFI/Linux/gnomeos_$VN+3.efi" 120000001
mkdir "EFI/Linux/gnomeos_$VN+3.efi.extra.d"; echo addon >"EFI/Linux/gnomeos_$VN+3.efi.extra.d/bko.addon.efi"
touch -d '2026-12-01T02:54:00' "EFI/Linux/gnomeos_$VN+3.efi"
mkdir -p loader/credentials; head -c 1300 /dev/urandom >"loader/credentials/pcrlock.$(cat /etc/machine-id).cred"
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
K=$T/bko
echo append >"$K/append-only"; flag a "$K/append-only"
touch "$K/nodump"; flag d "$K/nodump"; touch "$K/noatime"; flag A "$K/noatime"
echo fixed >"$K/immutable"; flag i "$K/immutable"
mkdir "$K/immutable-dir"; echo in >"$K/immutable-dir/f"; flag i "$K/immutable-dir"
touch -d '2001-02-03 04:05:06' "$K"
# The top level: the guest's mode (0555), owner and times.
like "$G" "$T"; touch -r "$G" "$T"
U2=$(dirname "$T") U1=$(dirname "$(dirname "$T")")
chown 1234:5678 "$U1"; chmod 0710 "$U1"; try setfattr -n user.above -v up1 "$U1"
chmod 1755 "$U2"; try setfattr -n trusted.above -v up2 "$U2"
touch -d '1999-09-09 09:09:09.123' "$U2"; touch -d '1998-08-08 08:08:08.456' "$U1"
;;
esac
exit 0
