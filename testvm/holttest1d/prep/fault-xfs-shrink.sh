# HT_SOURCE_PREP for debian13-hostile in the fsmeta/judge comparisons
# (case XFS-SHRINK, ~/backotter-work/cmp-top20; the user's decision of
# 2026-12-23 in Bigfoot's og2-20261223/PLAN.md, og2/20261223 a2d4dc7c5 and
# aaa08c7e8): an XFS of one allocation group whose group is bigger than the
# filesystem, as a shrink in place leaves it.  BASE (the branch before
# a2d4dc7c5) refuses it at plan; FIX makes it with mkfs.xfs agsize= the
# filesystem's size, a note naming the source's group, and the restored
# XFS's ag_blocks the one expected difference.
#
# It makes, on the disk under /, in the free space after its last partition
# (vda7 on debian13-hostile, which has 1.1 GiB there):
#
#   - a GPT partition of XFS_SHRINK_PART_MIB (1024), named bko-xfs-shrink,
#     its PARTUUID fixed (PUUID below);
#   - on it an XFS of one allocation group, the whole partition: mkfs.xfs
#     -b size=4096 -d agcount=1 -l size=64m behind fstests' variables
#     (TEST_DIR, TEST_DEV, QA_CHECK_FS: mkfs.xfs 5.19 and newer refuses one
#     group without them, "Filesystem must have at least 2 superblocks for
#     redundancy!"), its UUID fixed (FUUID), label xfsshrink;
#   - mounted at /srv/xfs-shrink, a small tree of the kinds a restore must
#     keep: modes (setuid, setgid, sticky, 0000), owners (1234:5678, 65534),
#     user and trusted xattrs (text, binary, 3000 bytes, on a directory), a
#     file capability, POSIX ACLs (access, default, and one inherited from
#     it), hard links across directories, symlinks (relative, absolute,
#     dangling, to a directory; one owned 1234), a FIFO, char and block
#     devices, a sparse file, a preallocated one, names with spaces and
#     UTF-8, and mtimes and atimes of 1970, 2001 (nanoseconds) and 2100;
#   - then the XFS shrunk to XFS_SHRINK_MIB (768) in place.  First the
#     user's way: `xfs_growfs -D BLOCKS` on the mounted XFS (Linux 5.12 and
#     newer shrinks the last group in place).  Linux refuses it when fewer
#     than two groups would be left (fs/xfs/xfs_fsops.c, "delta < 0 &&
#     nagcount < 2": EINVAL), and no other tool makes the geometry (mkfs.xfs
#     refuses an agsize past the size), so its refusal is recorded and the
#     shrink is done the one way there is (a2d4dc7c5's realtools test's):
#     unmounted, the tail it cuts checked free (xfs_db freesp -d), xfs_db -x
#     writes the superblock's fdblocks and dblocks down by the cut, and the
#     AGF's and AGI's length to the new size; then `xfs_repair -o
#     force_geometry` (it refuses any one-group XFS without it) rebuilds the
#     free-space btrees and counters for that size, and `xfs_repair -n -o
#     force_geometry` must find nothing.  Should xfs_growfs shrink it, the
#     rest is skipped.  Either way the superblock must then say agcount 1,
#     agblocks the partition's blocks, dblocks XFS_SHRINK_MIB's;
#   - a line in /etc/fstab by UUID (defaults 0 2), and the XFS mounted from
#     it (`mount /srv/xfs-shrink`), its geometry checked by xfs_info.
#
# The tree is recorded (every path's type, mode, owner, size, link count,
# times, symlink target, device, xattrs and SHA-256) on a read-only noatime
# mount before the shrink and again after it: the two must be the same.
# Its last line is REBOOT: ht1.sh reboots the source, and the dump sees the
# XFS as its boot mounted it from fstab.  Only the guest's throwaway
# overlay is written.  Run as root (sh, dash) in the source; it refuses a
# disk without GPT, without the room, or a partition, mount point or fstab
# line of its own there already.  XFS_SHRINK_DISK names another disk than
# /'s.
set -eu
say() { echo "fault-xfs-shrink: $*"; }
die() { echo "fault-xfs-shrink: $*" >&2; exit 1; }
PART_MIB=${XFS_SHRINK_PART_MIB:-1024}
FS_MIB=${XFS_SHRINK_MIB:-768}
MP=/srv/xfs-shrink
LABEL=xfsshrink
PNAME=bko-xfs-shrink
FUUID=bc0000f5-0000-4000-8000-000000000001
PUUID=bc0000f5-0000-4000-8000-000000000002
LINUX_FS=0FC63DAF-8483-4772-8E79-3D69D8477DE4
W=/run/bko-xfs-shrink
BS=4096
XFS_TEST_ENV="TEST_DIR=1 TEST_DEV=1 QA_CHECK_FS=xfs"

for t in sfdisk partx lsblk findmnt blkid udevadm mkfs.xfs xfs_db xfs_repair xfs_growfs xfs_info python3 setcap mkfifo mknod fallocate truncate touch; do
    command -v "$t" >/dev/null 2>&1 || die "no $t"
done
[ "$FS_MIB" -lt "$PART_MIB" ] && [ "$FS_MIB" -ge 300 ] || die "XFS_SHRINK_MIB $FS_MIB: from 300 to under XFS_SHRINK_PART_MIB $PART_MIB"
! findmnt -n "$MP" >/dev/null 2>&1 || die "$MP is mounted already (a prep of before?)"
[ ! -e "$MP" ] || die "$MP exists already (a prep of before?)"
! grep -q "[[:space:]]$MP[[:space:]]" /etc/fstab || die "/etc/fstab has a line for $MP already"
[ -z "$(blkid -t PARTUUID="$PUUID" -o device 2>/dev/null)" ] || die "a partition $PUUID exists already"
rm -rf "$W"; mkdir -p "$W"

# The disk: /'s (under its dm and md layers), or XFS_SHRINK_DISK.
DISK=${XFS_SHRINK_DISK:-}
if [ -z "$DISK" ]; then
    DISK=$(lsblk -nsro NAME,TYPE "$(findmnt -no SOURCE /)" | awk '$2 == "disk" { print $1; exit }')
fi
DISK=/dev/${DISK#/dev/}
[ -b "$DISK" ] || die "no disk $DISK"

# Where the partition goes: past the last one, at a MiB, within the GPT's
# last usable LBA.
sfdisk -J "$DISK" > "$W/table.json" || die "sfdisk -J $DISK"
where=$(python3 -I - "$W/table.json" "$PART_MIB" <<'PY'
import json, sys
t = json.load(open(sys.argv[1]))["partitiontable"]
mib = int(sys.argv[2])
if t.get("label") != "gpt":
    sys.exit("not a GPT disk: %s" % t.get("label"))
ss = int(t.get("sectorsize", 512))
step = (1 << 20) // ss
end = max([p["start"] + p["size"] for p in t.get("partitions", [])] + [int(t["firstlba"])])
start = -(-end // step) * step
sectors = (mib << 20) // ss
last = int(t["lastlba"])
if start + sectors - 1 > last:
    sys.exit("no room for %d MiB past the last partition: sectors %d-%d free" % (mib, end, last))
print(start, sectors, ss, len(t.get("partitions", [])))
PY
) || die "where the partition goes on $DISK (above)"
set -- $where
START=$1 SECTORS=$2 SS=$3 NPARTS=$4
say "disk $DISK: a partition of $PART_MIB MiB at sector $START ($SECTORS sectors of $SS bytes), after its $NPARTS"

# The partition: sfdisk --append writes the table (--no-reread: the disk is
# in use), partx tells the kernel of the new one, by its number.
echo "start=$START, size=$SECTORS, type=$LINUX_FS, uuid=$PUUID, name=\"$PNAME\"" |
    sfdisk -q --append --no-reread --no-tell-kernel "$DISK" > "$W/sfdisk.txt" 2>&1 ||
    { cat "$W/sfdisk.txt" >&2; die "sfdisk --append $DISK"; }
sfdisk -J "$DISK" > "$W/table-after.json" || die "sfdisk -J $DISK, after"
DEV=$(python3 -I - "$W/table-after.json" "$PUUID" "$START" <<'PY'
import json, sys
t = json.load(open(sys.argv[1]))["partitiontable"]
p = [p for p in t.get("partitions", []) if p.get("uuid", "").lower() == sys.argv[2]]
if len(p) != 1 or p[0]["start"] != int(sys.argv[3]):
    sys.exit("the table sfdisk wrote has no one partition %s at sector %s: %s" % (sys.argv[2], sys.argv[3], p))
print(p[0]["node"])
PY
) || die "the new partition in $DISK's table (above)"
NR=${DEV##*[!0-9]}
partx -a -n "$NR" "$DISK" > "$W/partx.txt" 2>&1 || { cat "$W/partx.txt" >&2; die "partx -a -n $NR $DISK"; }
udevadm settle || true
for i in 1 2 3 4 5 6 7 8 9 10; do [ -b "$DEV" ] && break; sleep 1; done
[ -b "$DEV" ] || die "no $DEV after partx -a -n $NR $DISK"
got=$(( $(cat "/sys/class/block/${DEV#/dev/}/size") * 512 ))
[ "$got" = $((PART_MIB << 20)) ] || die "$DEV is $got bytes, not $PART_MIB MiB"
say "partition $DEV ($PNAME, PARTUUID $PUUID)"

# The XFS: one allocation group, the whole partition.
env $XFS_TEST_ENV mkfs.xfs -q -f -b size=$BS -d agcount=1 -l size=64m -L "$LABEL" -m uuid="$FUUID" "$DEV" > "$W/mkfs.txt" 2>&1 ||
    { cat "$W/mkfs.txt" >&2; die "mkfs.xfs (one group, fstests' variables) on $DEV"; }
# (xfs_db's complaints of the AGF between the two writes below go to W/db.err.)
sb() { xfs_db -r -c 'sb 0' -c "p $1" "$DEV" 2>> "$W/db.err" | sed -n "s/^$1 = //p"; }
AGB=$(sb agblocks) D0=$(sb dblocks)
[ "$(sb agcount)" = 1 ] && [ "$AGB" = "$D0" ] && [ "$D0" = $(((PART_MIB << 20) / BS)) ] ||
    die "mkfs.xfs made agcount $(sb agcount), agblocks $AGB, dblocks $D0 on $DEV, not one group of $(((PART_MIB << 20) / BS)) blocks"
N=$(((FS_MIB << 20) / BS))
say "XFS $FUUID on $DEV: one group of $AGB blocks ($PART_MIB MiB)"

# The tree.
mkdir -m 0755 "$MP"
mount -t xfs "$DEV" "$MP"
python3 -I - "$MP" <<'PY'
import os, struct, sys
top = sys.argv[1]
def p(*a): return os.path.join(top, *a)
def acl(entries):
    # A POSIX ACL xattr (version 2): (tag, perm, id) entries in tag, id order.
    u = 0xFFFFFFFF
    return struct.pack("<I", 2) + b"".join(struct.pack("<HHI", t, m, u if i is None else i) for t, m, i in sorted(entries, key=lambda e: (e[0], -1 if e[2] is None else e[2])))
USER_OBJ, USER, GROUP_OBJ, GROUP, MASK, OTHER = 1, 2, 4, 8, 0x10, 0x20
def write(path, data, mode):
    with open(path, "wb") as f:
        f.write(data)
    os.chmod(path, mode)
rnd = lambda n, seed: bytes((i * 131 + seed * 7 + (i >> 8) * 17) & 0xFF for i in range(n))
for d, m in (("docs", 0o755), ("private", 0o700), ("shared", 0o2775), ("tmp", 0o1777),
             ("acl-dir", 0o750), ("deep", 0o755), ("deep/a", 0o751), ("deep/a/b", 0o755),
             ("dir with spaces", 0o755), ("caf\u00e9", 0o755), ("links", 0o755)):
    os.mkdir(p(d)); os.chmod(p(d), m)
write(p("docs", "readme.txt"), b"XFS-SHRINK: one allocation group bigger than its filesystem\n", 0o644)
write(p("docs", "data-128k.bin"), rnd(128 << 10, 1), 0o640)
write(p("docs", "data-1m.bin"), os.urandom(1 << 20), 0o644)
write(p("docs", "tail-4097.bin"), rnd(4097, 2), 0o600)
write(p("docs", "empty"), b"", 0o644)
write(p("private", "secret"), b"s3cret\n", 0o600)
write(p("private", "nothing-allowed"), b"zero mode\n", 0o000)
write(p("shared", "setuid-tool"), b"#!/bin/sh\necho setuid\n", 0o4755)
write(p("shared", "setgid-tool"), b"#!/bin/sh\necho setgid\n", 0o2711)
write(p("tmp", "sticky-child"), b"in a sticky dir\n", 0o666)
write(p("dir with spaces", "file with spaces.txt"), b"spaces\n", 0o644)
write(p("caf\u00e9", "cr\u00e8me br\u00fbl\u00e9e.txt"), "\u00e9t\u00e9\n".encode(), 0o644)
write(p("deep", "a", "b", "leaf"), b"deep leaf\n", 0o644)
write(p("deep", "a", "b", "n" * 200), b"a long name\n", 0o644)
# Owners.
os.chown(p("private"), 1234, 5678)
os.chown(p("private", "secret"), 1234, 5678)
os.chown(p("docs", "data-128k.bin"), 65534, 65534)
os.chown(p("shared"), 0, 5678)
# Hard links: three names of one file, across directories.
write(p("links", "original"), b"one inode, three names\n", 0o644)
os.link(p("links", "original"), p("docs", "hardlink-1"))
os.link(p("links", "original"), p("deep", "a", "hardlink-2"))
# Symlinks.
os.symlink("original", p("links", "relative"))
os.symlink("/srv/xfs-shrink/docs/readme.txt", p("links", "absolute"))
os.symlink("../nowhere/at/all", p("links", "dangling"))
os.symlink("../deep/a", p("links", "to-dir"))
os.symlink("original", p("links", "owned-1234"))
os.lchown(p("links", "owned-1234"), 1234, 5678)
# Special files.
os.mkfifo(p("links", "fifo")); os.chmod(p("links", "fifo"), 0o620)
os.mknod(p("links", "char-null"), 0o20600, os.makedev(1, 3)); os.chmod(p("links", "char-null"), 0o666)
os.mknod(p("links", "block-loop"), 0o60600, os.makedev(7, 200)); os.chmod(p("links", "block-loop"), 0o640)
# Sparse and preallocated.
with open(p("docs", "sparse-64m"), "wb") as f:
    f.truncate(64 << 20)
    f.seek(32 << 20)
    f.write(rnd(4096, 3))
os.chmod(p("docs", "sparse-64m"), 0o644)
with open(p("docs", "prealloc-4m"), "wb") as f:
    os.posix_fallocate(f.fileno(), 0, 4 << 20)
    f.write(b"head")
# xattrs.
os.setxattr(p("docs", "readme.txt"), "user.comment", b"a plain text value")
os.setxattr(p("docs", "readme.txt"), "user.binary", bytes(range(256)))
os.setxattr(p("docs", "data-1m.bin"), "user.big", rnd(3000, 4))
os.setxattr(p("docs", "data-1m.bin"), "trusted.bko", b"trusted value")
os.setxattr(p("deep"), "user.on-a-dir", b"directory xattr")
os.setxattr(top, "user.top", b"the XFS's root")
# POSIX ACLs: an access ACL, a default one, and one inherited from it.
os.setxattr(p("docs", "data-128k.bin"), "system.posix_acl_access",
            acl([(USER_OBJ, 6, None), (USER, 6, 1234), (GROUP_OBJ, 4, None), (GROUP, 4, 5678), (MASK, 6, None), (OTHER, 0, None)]))
os.setxattr(p("acl-dir"), "system.posix_acl_access",
            acl([(USER_OBJ, 7, None), (USER, 7, 1234), (GROUP_OBJ, 5, None), (MASK, 7, None), (OTHER, 0, None)]))
os.setxattr(p("acl-dir"), "system.posix_acl_default",
            acl([(USER_OBJ, 7, None), (USER, 7, 1234), (GROUP_OBJ, 5, None), (GROUP, 5, 5678), (MASK, 7, None), (OTHER, 5, None)]))
fd = os.open(p("acl-dir", "inherits"), os.O_CREAT | os.O_WRONLY, 0o664)
os.write(fd, b"inherits acl-dir's default ACL\n"); os.close(fd)
os.mkdir(p("acl-dir", "subdir-inherits"), 0o775)
if not os.getxattr(p("acl-dir", "inherits"), "system.posix_acl_access"):
    sys.exit("acl-dir/inherits has no ACL")
PY
setcap cap_net_raw,cap_net_bind_service+ep "$MP/shared/setgid-tool" || die "setcap"
# Times last, deepest first, symlinks' own (-h); a directory's after its children.
stamp() { touch -h -m -d "$1" "$3" && touch -h -a -d "$2" "$3"; }
stamp '1970-01-02 03:04:05.123456789 UTC' '1970-01-03 00:00:00 UTC' "$MP/docs/readme.txt"
stamp '2001-02-03 04:05:06.987654321 UTC' '2010-01-01 12:00:00.5 UTC' "$MP/docs/data-1m.bin"
stamp '2100-01-01 00:00:00 UTC' '2099-12-31 23:59:59.999999999 UTC' "$MP/docs/tail-4097.bin"
stamp '2001-09-09 01:46:40 UTC' '2001-09-09 01:46:41 UTC' "$MP/links/relative"
stamp '1999-12-31 23:59:59.000000001 UTC' '2000-01-01 00:00:00 UTC' "$MP/links/fifo"
stamp '2012-12-12 12:12:12.121212121 UTC' '2013-01-01 00:00:00 UTC' "$MP/deep/a/b/leaf"
for d in deep/a/b deep/a deep acl-dir links docs private shared tmp "dir with spaces" "café" .; do
    stamp '2020-02-20 20:20:20.202020202 UTC' '2021-01-01 00:00:00 UTC' "$MP/$d"
done
sync
umount "$MP"

# The record of the tree, on a read-only noatime mount (reading changes no
# atime there).
record() {
    mount -t xfs -o ro,noatime "$DEV" "$MP"
    python3 -I - "$MP" > "$1" <<'PY'
import hashlib, os, stat, sys
top = sys.argv[1]
out = []
for d, dirs, files in os.walk(top):
    dirs.sort()
    for n in sorted(dirs + files) + ([""] if d == top else []):
        path = os.path.join(d, n) if n else d
        st = os.lstat(path)
        rel = os.path.relpath(path, top)
        x = []
        for k in sorted(os.listxattr(path, follow_symlinks=False)):
            x.append(k + "=" + os.getxattr(path, k, follow_symlinks=False).hex())
        sha = ""
        if stat.S_ISREG(st.st_mode):
            h = hashlib.sha256()
            with open(path, "rb") as f:
                for b in iter(lambda: f.read(1 << 20), b""):
                    h.update(b)
            sha = h.hexdigest()
        tgt = os.readlink(path) if stat.S_ISLNK(st.st_mode) else ""
        dev = "%d,%d" % (os.major(st.st_rdev), os.minor(st.st_rdev)) if stat.S_ISCHR(st.st_mode) or stat.S_ISBLK(st.st_mode) else ""
        out.append("\t".join(map(str, (rel, oct(st.st_mode), st.st_uid, st.st_gid, st.st_size, st.st_nlink, st.st_ino, st.st_mtime_ns, st.st_atime_ns, tgt, dev, sha, " ".join(x)))))
print("\n".join(sorted(out)))
PY
    umount "$MP"
}
record "$W/tree-before.tsv"
say "tree: $(wc -l < "$W/tree-before.tsv" | tr -d ' ') paths"

# The shrink in place, the user's way first.
mount -t xfs "$DEV" "$MP"
if xfs_growfs -D "$N" "$MP" > "$W/growfs.txt" 2>&1; then grc=0; else grc=$?; fi
umount "$MP"
# (Its own lines, not the geometry it prints first.)
grep -v -e '^meta-data=' -e '^ *=' -e '^data  *=' -e '^naming  *=' -e '^log  *=' -e '^realtime  *=' "$W/growfs.txt" | sed 's/^/  xfs_growfs: /'
if [ "$(sb dblocks)" = "$N" ]; then
    say "xfs_growfs -D $N shrank the XFS in place (exit $grc)"
else
    say "xfs_growfs -D $N didn't shrink it (exit $grc; Linux $(uname -r) refuses a shrink that leaves fewer than two groups): written by xfs_db -x and xfs_repair instead"
    # The tail past N must be free: one free extent from at or before N to
    # the group's end.
    xfs_db -r -c 'freesp -d' "$DEV" > "$W/freesp.txt" || die "xfs_db freesp -d"
    awk -v n="$N" -v end="$AGB" 'NF == 3 && $1 == "0" && $2 ~ /^[0-9]+$/ && $3 ~ /^[0-9]+$/ && $2 + 0 <= n + 0 && $2 + $3 == end + 0 { ok = 1 } END { exit !ok }' "$W/freesp.txt" ||
        { tail -n 12 "$W/freesp.txt" >&2; die "blocks $N-$AGB of $DEV aren't one free extent: the tree reaches past the shrink"; }
    F0=$(sb fdblocks)
    cut=$((D0 - N))
    [ "$F0" -gt "$cut" ] || die "fdblocks $F0 isn't more than the cut $cut"
    # (fdblocks first: the superblock's write verifier holds it to dblocks.)
    xfs_db -x -c 'sb 0' -c "write fdblocks $((F0 - cut))" -c "write dblocks $N" "$DEV" > "$W/db-sb.txt" 2>&1 ||
        { cat "$W/db-sb.txt" >&2; die "xfs_db -x write dblocks $N"; }
    [ "$(sb dblocks)" = "$N" ] || { cat "$W/db-sb.txt" >&2; die "xfs_db didn't write dblocks $N"; }
    # (-d: past the verifiers, which hold the AGF's free counts to the old
    # length, with a good CRC; xfs_repair rebuilds the rest.)
    xfs_db -x -c 'agf 0' -c "write -d length $N" -c 'agi 0' -c "write -d length $N" "$DEV" > "$W/db-ag.txt" 2>&1 ||
        { cat "$W/db-ag.txt" >&2; die "xfs_db -x write the AGF's and AGI's length $N"; }
    xfs_repair -o force_geometry "$DEV" > "$W/repair.txt" 2>&1 || { tail -n 20 "$W/repair.txt" >&2; die "xfs_repair -o force_geometry $DEV"; }
    grep -v -e '^Phase' -e '^ *- ' -e '^done$' "$W/repair.txt" | sed 's/^/  xfs_repair: /'
fi
xfs_repair -n -o force_geometry "$DEV" > "$W/repair-n.txt" 2>&1 || { tail -n 20 "$W/repair-n.txt" >&2; die "xfs_repair -n -o force_geometry $DEV finds problems"; }
! grep -q -i -e '^would' -e 'bad ' -e 'invalid' -e 'corrupt' "$W/repair-n.txt" || { cat "$W/repair-n.txt" >&2; die "xfs_repair -n -o force_geometry $DEV would change something"; }
[ "$(sb agcount)" = 1 ] && [ "$(sb agblocks)" = "$AGB" ] && [ "$(sb dblocks)" = "$N" ] ||
    die "after the shrink: agcount $(sb agcount), agblocks $(sb agblocks), dblocks $(sb dblocks), not 1, $AGB, $N"
[ "$(xfs_db -r -c 'agf 0' -c 'p length' "$DEV" 2>> "$W/db.err" | sed -n 's/^length = //p')" = "$N" ] || die "the AGF's length isn't $N"
say "XFS shrunk to $FS_MIB MiB: agcount 1, agblocks $AGB, dblocks $N (xfs_repair -n -o force_geometry: clean)"
record "$W/tree-after.tsv"
cmp -s "$W/tree-before.tsv" "$W/tree-after.tsv" || { diff "$W/tree-before.tsv" "$W/tree-after.tsv" | head -n 20 >&2; die "the tree changed in the shrink"; }
say "the tree is as it was before the shrink ($(wc -l < "$W/tree-after.tsv" | tr -d ' ') paths: types, modes, owners, sizes, links, inodes, times, targets, devices, xattrs, SHA-256)"

# fstab, and the mount from it.
printf '# XFS-SHRINK (testvm/holttest1d/prep/fault-xfs-shrink.sh): one allocation group past its filesystem\nUUID=%s %s xfs defaults 0 2\n' "$FUUID" "$MP" >> /etc/fstab
systemctl daemon-reload 2>/dev/null || true
mount "$MP" || die "mount $MP (from /etc/fstab)"
[ "$(findmnt -no SOURCE "$MP")" = "$DEV" ] || die "$MP isn't $DEV: $(findmnt -no SOURCE "$MP")"
xfs_info "$MP" > "$W/xfs_info.txt"
grep -q "agcount=1, agsize=$AGB blks" "$W/xfs_info.txt" && grep -q "bsize=$BS *blocks=$N," "$W/xfs_info.txt" ||
    { cat "$W/xfs_info.txt" >&2; die "xfs_info $MP doesn't say agcount=1, agsize=$AGB, blocks=$N"; }
say "$MP mounted from /etc/fstab: $(sed -n 's/^meta-data=[^ ]* *//p' "$W/xfs_info.txt" | tr -s ' '); $(sed -n 's/^data *= *//p' "$W/xfs_info.txt" | head -n 1 | tr -s ' ')"
echo REBOOT
