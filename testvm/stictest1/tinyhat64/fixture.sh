#!/bin/bash
# The fixture for tinyhat64 (Tiny Hat; docs/design/tinyhat.md, "Tests"): T is
# the tree as vm-mount's tinyhat mode lays it out, the scratch disk's three
# file systems mounted in it (run/tinyhat/esp, run/tinyhat/boot, persist).
# Four steps:
#   fixture.sh T esp     the ESP: the guest's own p1 files, FAT attributes
#   fixture.sh T boot    TINYHAT: the guest's own boot files (owned by the
#                        image builder's ids: 1014:984 in 1.0.8, 1001:1001
#                        in 1.0.9; mtime 2146, grub.cfg 0640), and tinyhat/root.sfs, one
#                        incompressible file filling it to the image's slack
#                        (25 MiB free of 716: SLACK_NUM/SLACK_DEN)
#   fixture.sh T data    THDATA: the guest's own /persist but its roots, an
#                        overlay upper root-<squashfs time>/{upper,work} that
#                        the guest's overlayfs writes, and the checklist in bko
#   fixture.sh T seal    what has to come last: immutable flags, the times of
#                        the directories above T
# REALBOOT: the guest's own TINYHAT, mounted read-only (boot); ROOTN: the
# upper's root directory's name (data); LOWER_DIR: the overlay's lower
# layer, made beside the tree, not in it (data).
# What can't be made is reported on stderr, "fixture: skipped: ..." (a
# FAIL), what overlayfs didn't make and the fixture set by hand,
# "fixture: by hand: ..." (judged apart).
set -u
T=$1 WHAT=$2
skip() { echo "fixture: skipped: $*" >&2; }
try() { "$@" 2>/dev/null || skip "$*"; }
flag() { chattr "+$1" "$2" 2>/dev/null && [[ $(lsattr -d "$2" | cut -d' ' -f1) == *"$1"* ]] || skip "chattr +$1 $2"; }
fat() {  # PATH ATTRS: FAT_IOCTL_SET_ATTRIBUTES
    python3 -c 'import fcntl,os,struct,sys; fd=os.open(sys.argv[1],os.O_RDONLY); fcntl.ioctl(fd,0x40047211,struct.pack("I",int(sys.argv[2],0))); os.close(fd)' "$1" "$2" ||
        skip "FAT attributes $2 on $1"
}
has_x() { getfattr -h --only-values -n "$2" "$1" >/dev/null 2>&1; }
hand() {  # PATH NAME VALUE: set an overlay mark overlayfs didn't make
    has_x "$1" "$2" && return 0
    echo "fixture: by hand: $2 on ${1#"$T"/}" >&2
    try setfattr -h -n "$2" -v "$3" "$1"
}

case $WHAT in
esp)
E=$T/run/tinyhat/esp
cp -r --preserve=timestamps /media/vda1/. "$E/" || skip "copy of the guest's p1 (/media/vda1)"
mkdir "$E/attrs"; cd "$E/attrs" || exit 1
echo h >hidden; fat hidden 0x22
echo s >system; fat system 0x24
echo n >archive-cleared; fat archive-cleared 0
echo r >readonly; fat readonly 0x21
mkdir hidden-dir; echo in >hidden-dir/f; fat hidden-dir 0x12
: >"name with spaces"; : >MixedCase.Txt; : >UPPER.TXT; : >"a+b,c;d=e[f]"; : >"$(printf '\303\251')-utf8"
touch -d 1980-01-01T00:00:00 fat-min; touch -d 2107-12-31T23:59:58 fat-max
echo atime >atime; touch -m -d 2002-03-04T05:06:08 atime; touch -a -d 2003-04-05T00:00:00 atime
;;
boot)
B=$T/run/tinyhat/boot R=${REALBOOT:?}
cp -a "$R/boot" "$B/" || skip "copy of the guest's TINYHAT boot/"
mkdir "$B/tinyhat"
# root.sfs: the real one's superblock (its mkfs_time names the upper's
# root), then random bytes, to leave the image's share of the room free.
sync -f "$B"
read -r bavail bsize blocks < <(stat -f -c '%a %S %b' "$B")
want=$(( blocks * bsize * ${SLACK_NUM:-25} / ${SLACK_DEN:-716} ))
n=$(( (bavail * bsize - want) / 4096 * 4096 ))
{ head -c 96 "$R/tinyhat/root.sfs"; head -c $((n - 96)) /dev/urandom; } >"$B/tinyhat/root.sfs" || skip "root.sfs ($n bytes)"
sync -f "$B"
for p in tinyhat/root.sfs tinyhat .; do
    chown --reference="$R/$p" "$B/$p"; chmod --reference="$R/$p" "$B/$p"; touch -r "$R/$p" "$B/$p"
done
;;
data)
D=$T/persist
# The guest's own THDATA (home, state, the bound directories), but its roots.
for e in /persist/* /persist/.[!.]*; do
    [[ -e $e ]] || continue
    case ${e##*/} in root-*) continue ;; esac
    cp -a "$e" "$D/" 2>>/tmp/bko-fixture-cp.err || skip "copy of $e: $(tail -1 /tmp/bko-fixture-cp.err)"
done
chown --reference=/persist "$D"; chmod --reference=/persist "$D"

# The lower layer (the squashfs's place): some of the guest's own files and
# directories for the upper to whiteout, make opaque, redirect and copy up.
L=${LOWER_DIR:?}
mkdir -p "$L"/usr/share/licenses "$L"/usr/bin "$L"/etc/sub "$L"/olddir/y "$L"/var/lib/pacman/local/tree-2.2.1-1 "$L"/lower-dir
# (The guest's own dropbear/LICENSE is whited out and its zlib opaque: their
# places get the guest's os-release.)
for d in dropbear zlib curl; do mkdir -p "$L/usr/share/licenses/$d"; cp /etc/os-release "$L/usr/share/licenses/$d/LICENSE"; done
cp -a /usr/bin/true "$L/usr/bin/cap-me"
for f in a b c; do echo "lower $f.conf" >"$L/etc/$f.conf"; done
echo gone >"$L/etc/sub/gone"; echo stay >"$L/etc/sub/stay"; echo "lower link" >"$L/etc/linked.conf"
echo x >"$L/olddir/x"; echo z >"$L/olddir/y/z"
echo desc >"$L/var/lib/pacman/local/tree-2.2.1-1/desc"; echo files >"$L/var/lib/pacman/local/tree-2.2.1-1/files"
echo only >"$L/lower-dir/only-lower"; echo lone >"$L/lower-only"
chmod 0555 "$L"

# The upper, as Tiny Hat's initramfs makes it (0755 directories), written by
# overlayfs through the merged view: whiteouts (linked to work/work's own),
# opaque directories, a redirect (redirect_dir=on: the guest's default is
# off, and a restore must keep one all the same), copied-up files with their
# origin, impure directories, the upper root's uuid.
R=$D/${ROOTN:?}; U=$R/upper W=$R/work M=/run/bko-merged
install -d -m 755 "$R" "$U" "$W" "$M"
if mount -t overlay overlay -o "lowerdir=$L,upperdir=$U,workdir=$W,redirect_dir=on" "$M"; then
    rm "$M/usr/share/licenses/dropbear/LICENSE" "$M/etc/b.conf" "$M/etc/sub/gone"
    rm -r "$M/usr/share/licenses/zlib"; mkdir -m 755 "$M/usr/share/licenses/zlib"; echo "bko opaque" >"$M/usr/share/licenses/zlib/bko-opaque"
    rm -r "$M/var/lib/pacman/local"; mkdir -m 755 "$M/var/lib/pacman/local"
    mv "$M/olddir" "$M/newdir"
    echo "upper line" >>"$M/etc/a.conf"
    chmod 0600 "$M/etc/c.conf"; chown 1234:5678 "$M/etc/c.conf"
    setcap cap_net_raw+ep "$M/usr/bin/cap-me" 2>/dev/null || skip "setcap through the overlay"
    setfacl -m u:1234:r "$M/etc/a.conf" 2>/dev/null || skip "setfacl through the overlay"
    setfattr -n user.bko -v merged "$M/etc/a.conf" 2>/dev/null || skip "user xattr through the overlay"
    ln "$M/etc/linked.conf" "$M/etc/linked-2.conf"
    echo mark >"$M/etc/bko-mark"; ln "$M/etc/bko-mark" "$M/etc/bko-mark-link"
    mkdir -p "$M/home-like/tester"; echo home >"$M/home-like/tester/file"; chown -R 1000:1000 "$M/home-like/tester"
    sync; umount "$M" || skip "umount of the overlay"
else
    skip "the overlay mount"
fi
chmod 0555 "$U"
# What overlayfs makes depends on the kernel: what it didn't, by hand.
hand "$U" trusted.overlay.uuid 0x4ed65bbd2ee841e398348fd103df5e11
hand "$U" trusted.overlay.impure y
hand "$U/etc" trusted.overlay.impure y
hand "$U/etc/a.conf" trusted.overlay.origin 0x00fb1d0001000000000000000000000000000000000400000000000000
hand "$U/usr/share/licenses/zlib" trusted.overlay.opaque y
hand "$U/var/lib/pacman/local" trusted.overlay.opaque y
hand "$U/newdir" trusted.overlay.redirect /olddir
[[ -c $U/usr/share/licenses/dropbear/LICENSE ]] || skip "the whiteout of usr/share/licenses/dropbear/LICENSE"
[[ $(stat -c %h "$U/usr/share/licenses/dropbear/LICENSE" 2>/dev/null) -ge 2 ]] ||
    echo "fixture: by hand: no whiteout linked to work/work's ($(ls -A "$W/work" 2>&1))" >&2

# The checklist, on THDATA itself (XFS: parent pointers, reflink, nrext64).
K=$D/bko; mkdir "$K"
touch "$K/no-such-user"; chown 1234:5678 "$K/no-such-user"
install -m 0644 /dev/null "$K/setuid"; chown 1234:5678 "$K/setuid"; chmod 4755 "$K/setuid"
mkdir "$K/sticky-dir" "$K/setgid-dir"; chmod 1777 "$K/sticky-dir"; chown 0:5678 "$K/setgid-dir"; chmod 2775 "$K/setgid-dir"
install -m 7777 /dev/null "$K/all-special"; chown 4294967294:4294967294 "$K/all-special"; chmod 7777 "$K/all-special"
echo x >"$K/mode-0"; chmod 0 "$K/mode-0"
echo grub >"$K/like-grub.cfg"; chown 1014:984 "$K/like-grub.cfg"; chmod 0640 "$K/like-grub.cfg"
touch "$K/acl-file"; try setfacl -m u:1234:rwx,g:5678:r,m::rwx "$K/acl-file"
mkdir "$K/acl-dir"; try setfacl -m u:1234:rx -m d:u:1234:rwx,d:o::- "$K/acl-dir"; echo inherited >"$K/acl-dir/file"
touch "$K/xattr-file"
try setfattr -n user.binary -v 0x00ff10fe7f00 "$K/xattr-file"; try setfattr -n user.empty -v "" "$K/xattr-file"
try setfattr -n trusted.backotter -v root-only "$K/xattr-file"; try setfattr -n security.bko -v sec "$K/xattr-file"
for i in $(seq 1 40); do try setfattr -n "user.many$i" -v "v$i" "$K/xattr-file"; done
touch "$K/xattr-huge"; try setfattr -n user.huge -v "$(head -c 60000 /dev/zero | tr '\0' y)" "$K/xattr-huge"
ln -s xattr-file "$K/xattr-symlink"; try setfattr -h -n trusted.link -v l "$K/xattr-symlink"
cp /usr/bin/true "$K/cap-binary"; try setcap cap_net_raw,cap_net_admin+ep "$K/cap-binary"
cp /usr/bin/true "$K/cap-v3"; try setcap -n 1234 cap_net_raw+ep "$K/cap-v3"
echo linked >"$K/hardlink-a"; mkdir "$K/sub"; ln "$K/hardlink-a" "$K/sub/hardlink-b"; ln "$K/hardlink-a" "$K/hardlink-c"
ln -s /nonexistent/target "$K/symlink-dangling"
mknod "$K/chardev" c 1 3; mknod "$K/blockdev" b 7 0; mknod "$K/chardev-rdev0" c 0 0; mknod "$K/chardev-big" c 511 262143; mkfifo "$K/fifo"
python3 -c 'import socket, sys; socket.socket(socket.AF_UNIX).bind(sys.argv[1])' "$K/socket"
# (XFS keeps a device number of major 511 and minor 262143 at most.)
# Hard links of special files, as overlayfs makes them of whiteouts: a
# device, a whiteout-like char 0:0, a block device, a FIFO, a symlink.
mkdir "$K/links"; cd "$K/links" || exit 1
mknod chardev c 1 3 && ln chardev chardev-2
mknod whiteout c 0 0 && ln whiteout whiteout-2 && ln whiteout whiteout-3
mknod blockdev b 7 0 && ln blockdev blockdev-2
mkfifo fifo && ln fifo fifo-2
ln -s target symlink && ln -P symlink symlink-2
cd / || exit 1
truncate -s 1G "$K/sparse"; echo start | dd of="$K/sparse" conv=notrunc status=none
echo middle | dd of="$K/sparse" bs=1M seek=512 conv=notrunc status=none
truncate -s 64M "$K/sparse-allhole"; fallocate -l 16M "$K/preallocated" || skip fallocate
touch "$K/name with spaces" "$K/new"$'\n'"line" "$K/"$'\xff\xfe'"-not-utf8" "$K/$(printf 'n%.0s' {1..255})"
X="$K/deep$(printf '/level%s' {1..40})"; mkdir -p "$X"; touch "$X/bottom"; touch "$K/empty"; mkdir "$K/empty-dir"
echo project >"$K/projid-file"; try chattr -p 42 "$K/projid-file"
mkdir "$K/projid-dir"; try chattr +P -p 43 "$K/projid-dir"; echo in >"$K/projid-dir/file"
touch -d '1970-01-02 00:00:00.123456789' "$K/old"; touch -d '2146-05-04 19:22:49.171959808' "$K/far-future"
touch -d '2100-01-01 12:00:00.987654321' "$K/future"; touch -h -d '1960-05-06 07:08:09.5' "$K/symlink-dangling"
echo atime >"$K/atime"; touch -m -d '2002-03-04 05:06:07.111111111' "$K/atime"; touch -a -d '2003-04-05 06:07:08.222222222' "$K/atime"
touch "$K/sync"; flag S "$K/sync"; touch "$K/noatime"; flag A "$K/noatime"
;;
seal)
K=$T/persist/bko
echo append >"$K/append-only"; flag a "$K/append-only"
touch "$K/nodump"; flag d "$K/nodump"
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
