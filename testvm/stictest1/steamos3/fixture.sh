#!/bin/bash
# The fixture for steamos3 (SteamOS 3; docs/design/steamos.md, "Tests", S6):
# T is the tree every BackOtter tool builds of a SteamOS disk, its eight fresh
# file systems mounted by the caller (the booted slot's rootfs at T, its var,
# efi, esp and home in it, the other slot's rootfs at var/mnt, with its var
# and efi).
#   fixture.sh T         fills it
# From the guest, mounted by the caller without what is mounted over them:
# G/root, G/var, G/efi, G/esp, G/home (the booted slot's) and G/oroot, G/ovar,
# G/oefi (the other's, read-only).  In the tree:
#   rootfs (both slots)  the top level's own entries as the guest's; its /etc
#                        (the overlay's lower), boot/ kernel, systemd, set-id
#                        binaries, atomupd's files; text that compresses and
#                        data that doesn't, for the sizes; etc/bko, the lower
#                        of what the overlay changes; the checklist in bko/
#   var (both slots)     the guest's own var; its /etc upper, changed through
#                        an overlay mounted as the slot's initrd mounts /etc
#                        (the booted slot as 3.9's, index=off; the other as
#                        3.8's, with the index, which marks the upper's root):
#                        copy-ups, a chmod (metacopy), whiteouts, opaque
#                        directories, a redirect; the checklist in lib/bko
#   home                 +F (casefold) directories as a Steam library's: a
#                        mixed-case tree, +F inherited, taken off again below,
#                        empty, next to directories without it that hold names
#                        differing in case only; .steamos/offload; a swap
#                        file; the checklist in bko/
#   esp, efi (both)      the guest's own files; names, attributes, times
# Last, the immutable flags, the directories above T, and the read-only
# property of both rootfs' top levels.  What can't be made is reported on
# stderr, as "fixture: skipped: ..." or by the command that failed (the judge
# fails on any line).
set -u
T=${1:?usage: fixture.sh TREE} G=${GUESTFS:?} HERE=$(cd "$(dirname "$0")" && pwd)
O=$T/var/mnt
skip() { echo "fixture: skipped: $*" >&2; }
try() { "$@" 2>/dev/null || skip "$*"; }
flag() { chattr "+$1" "$2" 2>/dev/null && [[ $(lsattr -d "$2" | cut -d' ' -f1) == *"$1"* ]] || skip "chattr +$1 $2"; }
like() { chmod --reference="$1" "$2" && chown -h --reference="$1" "$2" && touch -h -r "$1" "$2" || skip "mode, owner and times of $2 from $1"; }
fat() {  # PATH ATTRS: FAT_IOCTL_SET_ATTRIBUTES
    python3 -c 'import fcntl,os,struct,sys; fd=os.open(sys.argv[1],os.O_RDONLY); fcntl.ioctl(fd,0x40047211,struct.pack("I",int(sys.argv[2],0))); os.close(fd)' "$1" "$2" ||
        skip "FAT attributes $2 on $1"
}
copy() {  # SRC DST: the tree SRC at DST, every xattr, hard link and time kept (cp's libattr leaves some out)
    mkdir -p "$(dirname "$2")" && python3 "$HERE/nodecopy.py" "$1" "$2" >/dev/null 2>>"${FIXLOG:?}/nodecopy.err" || skip "copy of $1 ($(tail -1 "$FIXLOG/nodecopy.err"))"
}

checklist() {  # DIR btrfs|ext4: the usual metadata, as the other checks'
    local K=$1 fs=$2 i n=40 big=3000 X c
    # (var, an ext4 of 1 KiB blocks: one such block for all of a file's xattrs.)
    [[ $(stat -f -c %S "$(dirname "$K")") == 1024 ]] && n=10 big=600
    mkdir -p "$K/sub"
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
    for i in $(seq 1 $n); do try setfattr -n "user.many$i" -v "v$i" "$K/xattr-file"; done
    touch "$K/xattr-large"; try setfattr -n user.large -v "$(head -c $big /dev/zero | tr '\0' y)" "$K/xattr-large"
    ln -s xattr-file "$K/xattr-symlink"; try setfattr -h -n trusted.link -v l "$K/xattr-symlink"
    cp /usr/bin/true "$K/cap-binary"; try setcap cap_net_raw,cap_net_admin+ep "$K/cap-binary"
    cp /usr/bin/true "$K/cap-v3"; try setcap -n 1234 cap_net_raw+ep "$K/cap-v3"
    echo linked >"$K/hardlink-a"; ln "$K/hardlink-a" "$K/sub/hardlink-b"
    ln -s /nonexistent/target "$K/symlink-dangling"
    mknod "$K/chardev" c 1 3; mknod "$K/blockdev" b 7 0; mknod "$K/chardev-big" c 511 1048575; mknod "$K/chardev-rdev0" c 0 0; mkfifo "$K/fifo"
    python3 -c 'import os, socket, sys; os.chdir(sys.argv[1]); socket.socket(socket.AF_UNIX).bind("socket")' "$K" || skip "a socket in $K"
    truncate -s 64M "$K/sparse"; echo start | dd of="$K/sparse" conv=notrunc status=none
    echo middle | dd of="$K/sparse" bs=1M seek=32 conv=notrunc status=none
    truncate -s 16M "$K/sparse-allhole"; fallocate -l 4M "$K/preallocated" || skip "fallocate in $K"
    touch "$K/name with spaces" "$K/new"$'\n'"line" "$K/"$'\xff\xfe'"-not-utf8" "$K/$(printf 'n%.0s' {1..255})"
    X="$K/deep$(printf '/level%s' {1..40})"; mkdir -p "$X"; touch "$X/bottom"; touch "$K/empty"; mkdir "$K/empty-dir"
    touch -d '1970-01-02 00:00:00.123456789' "$K/old"; touch -d '2100-01-01 12:00:00.987654321' "$K/future"
    touch -h -d '1960-05-06 07:08:09.5' "$K/symlink-dangling"
    echo atime >"$K/atime"; touch -m -d '2002-03-04 05:06:07.111111111' "$K/atime"; touch -a -d '2003-04-05 06:07:08.222222222' "$K/atime"
    if [[ $fs == btrfs ]]; then
        # Not compressed where the top level's property is inherited: the c
        # flag taken off, and m.
        for c in c-off m; do touch "$K/$c"; try chattr -c "$K/$c"; done
        flag m "$K/m"; for c in c-off m; do yes "compressible $c" | head -c 1M >"$K/$c"; done
    else
        mkdir "$K/dirsync-dir" "$K/topdir"; flag D "$K/dirsync-dir"; flag T "$K/topdir"
        echo j >"$K/journal-data"; flag j "$K/journal-data"; touch "$K/sync"; flag S "$K/sync"
    fi
}

seal() {  # DIR: the flags that stop any later change of a checklist
    local K=$1
    echo append >"$K/append-only"; flag a "$K/append-only"
    touch "$K/nodump"; flag d "$K/nodump"; touch "$K/noatime"; flag A "$K/noatime"
    echo fixed >"$K/immutable"; flag i "$K/immutable"
    mkdir "$K/immutable-dir"; echo in >"$K/immutable-dir/f"; flag i "$K/immutable-dir"
    touch -d '2001-02-03 04:05:06' "$K"
}

mklower() {  # DIR: in a rootfs' /etc, what the overlay changes
    local E=$1 f
    mkdir -p "$E/replaced.d" "$E/olddir/y" "$E/sub" "$E/merged.d"
    for f in keep modified chmod deleted keep-xattr merged.d/lower; do echo "$f from the image" >"$E/$f.conf"; done
    echo a >"$E/replaced.d/a.conf"; echo b >"$E/replaced.d/b.conf"
    echo x >"$E/olddir/x.conf"; echo z >"$E/olddir/y/z.conf"
    echo deep >"$E/sub/deep.conf"; echo gone >"$E/sub/gone.conf"; echo stay >"$E/sub/stay.conf"
    ln -s keep.conf "$E/alias"
    try setfattr -n user.lower -v image "$E/keep-xattr.conf"
    find "$E" -exec touch -h -d '2026-07-07 10:00:00.123456789' {} +
}

rootfs() {  # GUEST_ROOT DIR: a slot's rootfs
    local g=$1 d=$2 e n f
    # As Valve's: the property on the top level, which everything made in it inherits.
    try setfattr -n btrfs.compression -v zstd "$d"
    for e in "$g"/* "$g"/.[!.]*; do
        [[ -e $e || -L $e ]] || continue
        n=${e##*/}
        if [[ -L $e ]]; then ln -s "$(readlink "$e")" "$d/$n" && touch -h -r "$e" "$d/$n" || skip "symlink $n"
        elif [[ -d $e ]]; then mkdir -p "$d/$n"; mountpoint -q "$d/$n" || like "$e" "$d/$n"; fi
    done
    copy "$g/etc" "$d/etc"
    for f in usr/lib/systemd usr/lib/steamos-atomupd; do [[ -e $g/$f ]] && copy "$g/$f" "$d/$f"; done
    for f in "$g"/boot/vmlinuz-* "$g"/usr/lib/os-release "$g"/usr/bin/{passwd,su,mount,newuidmap}; do
        [[ -e $f ]] || continue
        mkdir -p "$(dirname "$d${f#"$g"}")" && try cp -a --preserve=all "$f" "$d${f#"$g"}"
    done
    mkdir -p "$d/usr/share/bko"
    python3 - "$d/usr/share/bko" <<'PY' || skip "the data for the sizes"
import os, random, sys
r = random.Random(3)
words = ["".join(r.choice("etaoinshrdlu") for _ in range(r.randint(2, 9))) for _ in range(4000)]
for i in range(4):
    with open(f"{sys.argv[1]}/text{i}", "w") as f:
        for _ in range(64): f.write(" ".join(r.choices(words, k=45000)) + "\n")
with open(f"{sys.argv[1]}/random", "wb") as f:
    for _ in range(16): f.write(os.urandom(1 << 20))
PY
    mklower "$d/etc/bko"
    checklist "$d/bko" btrfs
    like "$g" "$d"
}

upper() {  # ROOTFS VAR OPTIONS COMMANDS: COMMANDS run in etc/bko of the slot's /etc, mounted as its initrd mounts it
    local u=${2:?}/lib/overlays/etc m=/run/bko-ovl rc=0
    mkdir -p "$u/upper" "$u/work" "$m"
    mount -t overlay overlay -o "lowerdir=$1/etc,upperdir=$u/upper,workdir=$u/work,redirect_dir=on,metacopy=on,$3" "$m" 2>>"$FIXLOG/overlay.err" ||
        { skip "the overlay on $1/etc ($(tail -1 "$FIXLOG/overlay.err"))"; return 1; }
    ( cd "$m/bko" && exec bash -e -c "$4" ) 2>>"$FIXLOG/overlay.err" || { rc=1; skip "changes through the overlay ($(tail -1 "$FIXLOG/overlay.err"))"; }
    umount "$m"
    return $rc
}

rootfs "$G/root" "$T"
copy "$G/var" "$T/var"          # (its mnt, the other rootfs' mount point, too: before that rootfs)
rootfs "$G/oroot" "$O"
# The other var but for its /etc upper, which is made from nothing: the
# guest's upper names its own rootfs' /etc, and an overlay with the index
# refuses it.
copy "$G/ovar" "$O/var"
[[ ! -e $O/var/lib/overlays/etc ]] || mv "$O/var/lib/overlays/etc" "$O/var/lib/bko-guest-etc"
upper "$T" "$T/var" index=off '
    echo "changed by the user" >>modified.conf
    chmod 0600 chmod.conf
    setfattr -n user.local -v changed keep-xattr.conf
    rm deleted.conf
    rm replaced.d/*; rmdir replaced.d; mkdir replaced.d; echo new >replaced.d/new.conf
    mv olddir newdir
    echo added >added.conf; echo m >merged.d/upper.conf
    rm sub/gone.conf; echo "deep, changed" >sub/deep.conf
    ln -sfn added.conf alias
    mkdir -p new.d/inner; echo n >new.d/inner/n.conf'
upper "$O" "$O/var" index=on '
    echo "changed in the other slot" >>modified.conf
    chmod 0640 chmod.conf
    rm deleted.conf
    rm replaced.d/*; rmdir replaced.d; mkdir replaced.d; echo newo >replaced.d/o-new.conf
    mv olddir newdir'
# A whiteout with an owner and a time of its own (overlayfs's are root's).
U=$T/var/lib/overlays/etc/upper/bko
mknod "$U/whited-owned" c 0 0; chown 1234:5678 "$U/whited-owned"; chmod 0600 "$U/whited-owned"; touch -d '2011-01-01 01:01:01.123456789' "$U/whited-owned"
checklist "$T/var/lib/bko" ext4; checklist "$O/var/lib/bko" ext4

# home: a Steam library with a Proton prefix under +F.
H=$T/home
for d in opt srv nix; do [[ -d $G/home/.steamos/offload/$d ]] && copy "$G/home/.steamos/offload/$d" "$H/.steamos/offload/$d"; done
mkdir -p "$H/.steamos/offload/var/log" "$H/.steamos/offload/root"; chmod 0750 "$H/.steamos/offload/root"
fallocate -l 16M "$H/swapfile" && chmod 600 "$H/swapfile" && try mkswap -q "$H/swapfile"
C=$H/deck/.local/share/Steam/steamapps
mkdir -p "$C/common" "$C/compatdata/220"
flag F "$C/common"; mkdir -p "$C/common/Half-Life 2/bin" "$C/common/Half-Life 2/HL2/Materials"      # (each inherits +F)
echo exe >"$C/common/Half-Life 2/hl2.exe"; echo dll >"$C/common/Half-Life 2/bin/Engine.DLL"
echo vpk >"$C/common/Half-Life 2/HL2/Materials/Brick_01.VMT"
F=$C/compatdata/220/pfx
mkdir "$F"; flag F "$F"; mkdir -p "$F/drive_c/windows/System32/Drivers" "$F/drive_c/Program Files (x86)" "$F/drive_c/users/steamuser/My Documents"
head -c 300K /dev/urandom >"$F/drive_c/windows/System32/Kernel32.dll"; echo reg >"$F/user.Reg"
ln "$F/user.Reg" "$F/drive_c/windows/Linked.reg"; ln -s "../DRIVE_C" "$F/drive_c/C-Drive"
printf 'x' >"$F/drive_c/users/"$'Stra\xc3\x9fe-\xc3\x84\xc3\x96\xc3\x9c'; printf 'x' >"$F/drive_c/users/"$'not-\xff\xfe-UTF8'
mkdir "$F/drive_c/Empty"; chmod 0700 "$F/drive_c/Empty"                                             # +F, with nothing in it
mkdir "$F/drive_c/Plain"; try chattr -F "$F/drive_c/Plain"; echo 1 >"$F/drive_c/Plain/Name"; echo 2 >"$F/drive_c/Plain/NAME"
[[ $(lsattr -d "$F/drive_c/Plain" | cut -d' ' -f1) != *F* ]] || skip "a directory without +F below one with it"
mkdir "$F/drive_c/Marked"; try setfattr -n user.DOSATTRIB -v 0x10 "$F/drive_c/Marked"; flag d "$F/drive_c/Marked"; echo m >"$F/drive_c/Marked/File.Txt"
try setfacl -m u:1234:rwx "$F/drive_c/Marked"
mkdir "$H/deck/case"; for n in readme README ReadMe; do echo "$n" >"$H/deck/case/$n"; done            # no +F: three files
chown -hR 1000:1000 "$H/deck"; chmod 0700 "$H/deck"
checklist "$H/bko" ext4

vfat() {  # GUEST_DIR DIR BIG_MIB
    ( cd "$2" || exit 1
    cp -R --preserve=timestamps "$1/." . || exit 1
    mkdir -p bko/attrs; cd bko/attrs || exit 1
    echo h >hidden; fat hidden 0x22; echo s >system; fat system 0x24; echo n >archive-cleared; fat archive-cleared 0
    echo r >readonly; fat readonly 0x21; mkdir hidden-dir; echo in >hidden-dir/f; fat hidden-dir 0x12
    cd .. || exit 1
    : >"name with spaces"; : >MixedCase.Txt; : >UPPER.TXT; : >"a+b,c;d=e[f]"; : >"$(head -c 200 /dev/zero | tr '\0' n)"
    head -c "${3}M" /dev/urandom >big; mkdir empty-dir
    touch -d 1980-01-01T00:00:00 fat-min; touch -d 2107-12-31T23:59:58 fat-max
    echo atime >atime; touch -m -d 2002-03-04T05:06:08 atime; touch -a -d 2003-04-05T00:00:00 atime ) || skip "the files of $2"
}
vfat "$G/esp" "$T/esp" 16; vfat "$G/efi" "$T/efi" 4; vfat "$G/oefi" "$O/efi" 4

for d in "$T/bko" "$T/var/lib/bko" "$O/bko" "$O/var/lib/bko" "$H/bko"; do seal "$d"; done
like "$G/home" "$H"
U2=$(dirname "$T") U1=$(dirname "$(dirname "$T")")
chown 1234:5678 "$U1"; chmod 0710 "$U1"; try setfattr -n user.above -v up1 "$U1"
chmod 1755 "$U2"; try setfattr -n trusted.above -v up2 "$U2"
touch -d '1999-09-09 09:09:09.123' "$U2"; touch -d '1998-08-08 08:08:08.456' "$U1"
touch -r "$G/root" "$T"; touch -r "$G/oroot" "$O"
for d in "$O" "$T"; do btrfs property set -ts "$d" ro true || skip "ro on $d's top level"; done
exit 0
