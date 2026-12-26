#!/usr/bin/env bash
# Make a private guest whose disk has two filesystems that the running system
# mounts where no line of its fstab mounts them, from a farm guest, which is
# only read: for HoltTest1 (holttest1d/ht1.sh) of bko-holt load's mount
# stage (holt/src/load/unlisted.rs).  Found on the A100 (2026-12-15,
# docs/design/sparky.md "On the A100"): an ext4 mounted by hand at
# /mnt/debian came back empty, its files in the root's /mnt/debian.
#
# Usage: ./make-unlisted-mount.sh [--fat-opts OPTS] NAME BASE_DIR WORK_DIR
#   e.g. ./make-unlisted-mount.sh ubuntu24-unlisted \
#            ~/backotter-work/vms/ubuntu24-uefi /bkoscratch/nfm-wt/vms/ubuntu24-unlisted
#
# NAME is the new guest: ubuntu..., as ht1.sh picks its checks by the name.
# BASE_DIR is the guest to derive it from, BASE_DIR/<its last part>.qcow2:
# one GPT disk of 512-byte sectors, not encrypted, systemd, its root on a
# partition of that disk (ubuntu24-uefi, ubuntu26-uefi).  WORK_DIR must not
# exist; it is made whole at the end, by a rename.
#
# The copy's disk is 1 GiB bigger, and the new space holds two partitions:
#   bko-data   (Linux filesystem) an ext4, mounted at /mnt/data by
#              /etc/systemd/system/mnt-data.mount, with files of every kind
#              of metadata: owners with and without a user, modes with the
#              setuid, setgid and sticky bits, user xattrs, ACLs (and a
#              default one), a symlink and a dangling one, a hard link, a
#              sparse file, an empty file and directory, names with spaces
#              and UTF-8, nanosecond times
#   bko-fat    (Microsoft basic data) a FAT32, mounted at /media/data by
#              media-data.mount with OPTS, by default fmask=0133,dmask=0022
#              (udisks's masks), with files and directories
# Both units are enabled (local-fs.target.wants).  The root's /mnt/data and
# /media/data are empty directories.
#
# Why /etc/fstab names them all the same: ht1.sh's backup and fsmeta.py's
# records are made offline, from vm-mount's tree, which mounts what fstab
# names and nothing else; a bko-holt backup (BackShot1, the stick) mounts
# what the running system had mounted (the dump's backup_sources).  So the
# on-disk fstab ends with a block that names both, between the lines
# "# bko-unlisted begin" and "# bko-unlisted end", for vm-mount and fsmeta
# only, and bko-unlisted-fstab.service (sysinit.target, after
# local-fs.target) binds a copy of fstab without that block, in /run
# (tmpfs: bko-holt dump leaves it out), over /etc/fstab at every boot.  The
# running system, and bko-holt dump in it, see an fstab without them and
# both filesystems mounted, by their units (an /etc/systemd/system unit
# replaces the one fstab's generator makes): what the A100 had.  The
# backup holds their files at /mnt/data and /media/data, as BackShot1's
# would; load knows of them only from the dump; and fsmeta and judge.py fs
# see each mounted on both sides, so a restore that put their files into
# the root's directories is a FAIL of the file check (the restored
# filesystems are empty).  The restored fstab is the backup's, the block
# and all.
#
# The FAT's owner: vm-mount mounts what fstab names with no options but a
# btrfs subvolume's, so ht1.sh's backup reads the FAT as root's (uid 0,
# gid 0, modes 0755: vfat's defaults) whatever OPTS say.  Its masks don't
# matter (vfat takes a chmod to 0755 under fmask=0133 as one to 0644), but
# its owner does: vfat refuses a chown to another uid or gid than the
# mount's, and rustic-bko as root counts that refusal as an error (exit 1).
# So the default has no uid= or gid=: under --fat-opts
# uid=1000,gid=1000,fmask=0133,dmask=0022 (udisks's whole set) the
# restore that puts the files on the FAT, mounted with the source's
# options, is refused every chown to the backup's root, a limit of this
# harness (a live backup, BackShot1's, reads them as uid 1000), not of the
# restore.  OPTS go into the unit, fstab's block, data.json and the
# FAT's mount here.
#
# holttest1d/check-unlisted-mount.sh checks a run's restored disk
# by itself (data.json's files on each filesystem, the root's directories
# empty) and that the source's dump saw no fstab line for either.
#
# Results, in WORK_DIR: NAME.qcow2 (a standalone copy, compressed),
# id_ed25519 and .pub, root-password (when the base has one), vm-run-options
# (the base's), data.json (each filesystem: mount point, type, UUID,
# PARTUUID, unit, and every file under it: type, path, SHA-256 or link
# target), made.txt (what it was made from).  It is not a farm guest: not
# published, not registered, not updated.  ht1.sh finds it by a link
# ~/backotter-work/vms/NAME, to be removed after the runs.
#
# Runs as an ordinary user, with sudo -n for vm-mount, vm-umount, mkfs,
# mount and the files written as root.  It boots nothing.  Room: the base's
# disk twice over and a raw copy's data (about 8 GB for ubuntu24-uefi) in
# WORK_DIR's parent.  Needs: qemu-img, sudo, sfdisk, findmnt, blkid,
# python3, mkfs.ext4, mkfs.fat, setfattr, setfacl.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

here=$(dirname "$(realpath "$0")")
die() { echo "make-unlisted-mount: $*" >&2; exit 1; }
usage() { die "usage: $0 [--fat-opts OPTS] NAME BASE_DIR WORK_DIR"; }

GROW_MIB=1024 EXT4_MIB=512
FAT_OPTS=fmask=0133,dmask=0022
LINUX_FS=0FC63DAF-8483-4772-8E79-3D69D8477DE4 MS_DATA=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7

while [[ ${1:-} == --* ]]; do
    [[ $# -ge 2 ]] || usage
    case $1 in
        --fat-opts) FAT_OPTS=$2 ;;
        *) usage ;;
    esac
    shift 2
done
[[ ${1:-} != -* ]] || usage
[[ $# -eq 3 ]] || usage
[[ $FAT_OPTS =~ ^[a-z0-9_]+(=[A-Za-z0-9_.-]+)?(,[a-z0-9_]+(=[A-Za-z0-9_.-]+)?)*$ ]] || die "--fat-opts: vfat mount options, comma-separated, not '$FAT_OPTS'"
name=$1
[[ $name =~ ^ubuntu[a-z0-9-]*[a-z0-9]$ && $name != *-arm64 ]] || die "NAME is ubuntu..., lower case, digits and dashes, not -arm64: not '$name'"
[[ -d $2 ]] || die "no such guest directory: $2"
base=$(basename "$2") basedir=$(realpath "$2")
[[ $name != "$base" ]] || die "NAME is the base guest's"
[[ -f $basedir/$base.qcow2 ]] || die "no $2/$base.qcow2"
for f in id_ed25519 id_ed25519.pub vm-run-options; do [[ -f $basedir/$f ]] || die "no $2/$f"; done
[[ ! -e $3 && ! -L $3 ]] || die "$3 already exists; move it away to make it again"
mkdir -p "$(dirname "$3")"
out=$(realpath "$(dirname "$3")")/$(basename "$3")
[[ $out/ != "$basedir"/* ]] || die "WORK_DIR is inside the base guest's directory"
read -ra opts <"$basedir/vm-run-options" || [[ ${#opts[@]} -gt 0 ]] || die "$2/vm-run-options is empty"
for o in "${opts[@]}"; do
    case $o in
        --disk|--mok|--uefi-vars|--guest-vars|--guest-tpm) die "$base has $o in its vm-run-options: not a base for this" ;;
    esac
done
[[ ! -e $basedir/console-passphrase ]] || die "$base is encrypted: not a base for this"
for t in qemu-img sudo sfdisk findmnt blkid python3 mkfs.ext4 mkfs.fat setfattr setfacl; do
    command -v "$t" >/dev/null || die "needs $t"
done
sudo -n true || die "needs sudo -n (vm-mount, mkfs, mount)"

part=$(mktemp -d "$out.part.XXXXXX")
mp=$part/mnt dm=$part/ext4 fm=$part/fat
cleanup() {
    local rc=$? m
    for m in "$dm" "$fm"; do
        if mountpoint -q "$m" 2>/dev/null; then sudo -n umount "$m" >/dev/null 2>&1 || :; fi
    done
    if mountpoint -q "$mp" 2>/dev/null; then sudo -n "$here/vm-umount" "$mp" >/dev/null 2>&1 || :; fi
    # Never an rm -rf over a filesystem still mounted.
    for m in "$dm" "$fm" "$mp"; do
        if mountpoint -q "$m" 2>/dev/null; then
            echo "make-unlisted-mount: $m is still mounted: unmount it (sudo $here/vm-umount $mp for the guest), then remove $part" >&2
            exit "$rc"
        fi
    done
    rm -rf --one-file-system "$part"
    exit "$rc"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

raw=$part/disk.raw
echo "Copying $base's disk, $GROW_MIB MiB bigger"
qemu-img convert -f qcow2 -O raw "$basedir/$base.qcow2" "$raw"
truncate -s "+${GROW_MIB}M" "$raw"
sfdisk -q --relocate gpt-bak-std "$raw" || die "sfdisk can't move the GPT's backup header to the new end"

# The two partitions, in the new space after the last one: START SIZE
# (sectors) each, the ext4's EXT4_MIB, the FAT's the rest, both aligned
# to 1 MiB.
layout() { sfdisk -J "$raw" 2>/dev/null; }
read -r s3 n3 s4 n4 < <(layout | python3 -I -c '
import json, sys
t = json.load(sys.stdin)["partitiontable"]
if t.get("label") != "gpt" or t.get("sectorsize", 512) != 512:
    sys.exit("not a GPT disk of 512-byte sectors")
end = max((p["start"] + p["size"] for p in t["partitions"]), default=2048)
mib = 2048
s3 = -(-end // mib) * mib
n3 = int(sys.argv[1]) * mib
s4 = s3 + n3
n4 = (t["lastlba"] + 1 - s4) // mib * mib
if n4 < 64 * mib:
    sys.exit(f"no room for the two partitions after sector {end}")
print(s3, n3, s4, n4)' "$EXT4_MIB") || die "no room made for the partitions (sfdisk -J: $(layout | head -c 300))"
printf 'start=%s, size=%s, type=%s, name=bko-data\nstart=%s, size=%s, type=%s, name=bko-fat\n' \
    "$s3" "$n3" "$LINUX_FS" "$s4" "$n4" "$MS_DATA" | sfdisk -q --append "$raw" >/dev/null || die "sfdisk --append failed"
# Each new partition's number and PARTUUID.
read -r p3 u3 p4 u4 < <(layout | python3 -I -c '
import json, sys
t = json.load(sys.stdin)["partitiontable"]
by = {p["start"]: p for p in t["partitions"]}
out = []
for s in sys.argv[1:]:
    p = by[int(s)]
    out += [p["node"][len(t["device"]):].lstrip("p"), p["uuid"].lower()]
print(*out)' "$s3" "$s4") || die "the new partitions aren't in the table (sfdisk -J)"
[[ $p3 =~ ^[0-9]+$ && $p4 =~ ^[0-9]+$ ]] || die "the new partitions' numbers: '$p3' '$p4'"

ext4_uuid=$(python3 -I -c 'import uuid; print(uuid.uuid4())')
fat_id=$(python3 -I -c 'import secrets; print(secrets.token_hex(4).upper())')
fat_uuid=${fat_id:0:4}-${fat_id:4:4}

mkdir "$mp" "$dm" "$fm"
sudo -n "$here/vm-mount" "$raw" "$mp" || die "vm-mount of the copy failed"
[[ -f $mp/etc/fstab && -d $mp/etc/systemd/system ]] || die "$base has no /etc/fstab or no /etc/systemd/system"
for d in /mnt/data /media/data; do
    if grep -qE "^[^#]*[[:space:]]$d/?[[:space:]]" "$mp/etc/fstab"; then die "$base's fstab already names $d"; fi
    [[ ! -e $mp$d ]] || [[ -d $mp$d && -z $(sudo -n ls -A "$mp$d") ]] || die "$base has a $d that isn't an empty directory"
done
! grep -q '^# bko-unlisted' "$mp/etc/fstab" || die "$base's fstab has a bko-unlisted block already"
rootdev=$(findmnt -nro SOURCE --mountpoint "$mp") || die "nothing mounted at the copy's /"
[[ $rootdev =~ ^(/dev/nbd[0-9]+)p[0-9]+$ ]] || die "$base's / isn't on a partition of its disk ($rootdev)"
disk=${BASH_REMATCH[1]}
dev3=${disk}p$p3 dev4=${disk}p$p4
for pair in "$dev3=$u3" "$dev4=$u4"; do
    d=${pair%%=*}
    got=$(sudo -n blkid -p -s PART_ENTRY_UUID -o value "$d" 2>/dev/null | tr 'A-F' 'a-f') || :
    [[ $got == "${pair#*=}" ]] || die "$d isn't the new partition ${pair#*=} (blkid: '${got:-nothing}')"
done

echo "The ext4 ($dev3, UUID $ext4_uuid) and the FAT32 ($dev4, $fat_uuid)"
sudo -n mkfs.ext4 -q -F -U "$ext4_uuid" -L bko-data "$dev3" || die "mkfs.ext4 failed"
sudo -n mkfs.fat -F 32 -i "$fat_id" -n BKODATA "$dev4" >/dev/null || die "mkfs.fat failed"
sudo -n mount -t ext4 "$dev3" "$dm" || die "can't mount the new ext4"
sudo -n mount -t vfat -o "$FAT_OPTS" "$dev4" "$fm" || die "can't mount the new FAT"

# The ext4's files, made as root.
sudo -n bash -s -- "$dm" <<'EXT4' || die "filling the ext4 failed"
set -euo pipefail
cd "$1"
umask 022
mkdir docs private shared group odd empty-dir deep deep/a deep/a/b 'dir with spaces ü'
printf 'restored onto its own filesystem\n' >docs/readme.txt
setfattr -n user.bko.note -v 'kept with the file' docs/readme.txt
setfattr -n user.bko.empty docs/readme.txt
ln docs/readme.txt docs/readme.hardlink
ln -s readme.txt docs/readme.symlink
ln -s /nonexistent/bko-target dangling.symlink
printf 'acl\n' >docs/acl.txt
setfacl -m u:1000:rw,g:100:r docs/acl.txt
setfacl -d -m u:1000:rwx,g:100:rx shared
printf 'secret\n' >private/key
chmod 0600 private/key
chown -R 1000:1000 private
chmod 0700 private
chmod 1777 shared
printf 'anyone\n' >shared/anyone
chmod 0666 shared/anyone
chown 0:100 group
chmod 2775 group
printf 'grouped\n' >group/file
chown 0:100 group/file
printf '#!/bin/sh\necho tool\n' >tool
chmod 4755 tool
printf 'nobody owns this\n' >odd/file
chown -R 4242:4243 odd
chmod 0640 odd/file
chmod 0750 odd
: >empty.file
head -c 65536 /dev/urandom >random.bin
truncate -s 16M sparse.img
printf 'middle' | dd of=sparse.img bs=1 seek=8388608 conv=notrunc status=none
printf 'deep\n' >deep/a/b/leaf.txt
printf 'spaces\n' >'dir with spaces ü/file ü.txt'
find . -mindepth 1 -path ./lost+found -prune -o -exec touch -h -d '2024-02-29 12:34:56.123456789 UTC' {} +
touch -d '2019-07-01 08:00:00.5 UTC' docs/readme.txt
touch -h -d '2020-01-02 03:04:05.000000006 UTC' docs/readme.symlink
EXT4

# The FAT's files: their owners and modes are the mount's (FAT_OPTS).
sudo -n bash -s -- "$fm" <<'FAT' || die "filling the FAT failed"
set -euo pipefail
cd "$1"
mkdir Photos 'Long Folder Name' Empty
printf 'notes on the FAT\n' >notes.txt
head -c 32768 /dev/urandom >Photos/IMG_0001.JPG
printf 'mixed case\n' >'Long Folder Name/Mixed Case File Name.txt'
# (FAT keeps the time to 2 seconds.)
find . -mindepth 1 -exec touch -d '2024-02-29 12:34:56 UTC' {} +
FAT

echo "Recording their files (data.json)"
# shellcheck disable=SC2024   # (data.json is ours: only the reading is root's)
sudo -n python3 -I - "$dm" "$fm" "$ext4_uuid" "$u3" "$fat_uuid" "$u4" "$FAT_OPTS" >"$part/data.json" <<'PY' || die "recording the files failed"
import hashlib, json, os, stat, sys
dm, fm, eu, epu, fu, fpu, fopts = sys.argv[1:]

def entries(top):
    out = []
    for d, dirs, files in os.walk(top):
        rel = os.path.relpath(d, top)
        if rel == ".":
            dirs[:] = [x for x in dirs if x != "lost+found"]
        dirs.sort()
        for n in sorted(dirs + files):
            p = os.path.join(d, n)
            r = os.path.normpath(os.path.join(rel, n))
            st = os.lstat(p)
            if stat.S_ISLNK(st.st_mode):
                out.append(["l", r, os.readlink(p)])
            elif stat.S_ISDIR(st.st_mode):
                out.append(["d", r, ""])
            elif stat.S_ISREG(st.st_mode):
                h = hashlib.sha256()
                with open(p, "rb") as f:
                    for b in iter(lambda: f.read(1 << 20), b""):
                        h.update(b)
                out.append(["f", r, h.hexdigest()])
            else:
                sys.exit(f"{p}: not a file, directory or symlink")
    return sorted(out, key=lambda e: e[1])

json.dump({"mounts": [
    {"path": "/mnt/data", "fstype": "ext4", "uuid": eu, "partuuid": epu, "unit": "mnt-data.mount", "options": "defaults",
     "entries": entries(dm)},
    {"path": "/media/data", "fstype": "vfat", "uuid": fu, "partuuid": fpu, "unit": "media-data.mount", "options": fopts,
     "entries": entries(fm)},
]}, sys.stdout, indent=1)
print()
PY
sudo -n umount "$dm" || die "umount of the ext4 failed"
sudo -n umount "$fm" || die "umount of the FAT failed"

echo "The units, the root's empty directories, and fstab's block for the host's tools"
put() { sudo -n tee "$mp$1" >/dev/null; }
# (mkdir -p: the base's /mnt and /media, and the .wants directories, keep their modes.)
sudo -n mkdir -p -m 0755 "$mp/mnt/data" "$mp/media/data"
put /etc/systemd/system/mnt-data.mount <<EOF
# make-unlisted-mount.sh: an ext4 that no line of the running system's
# fstab mounts (bko-unlisted-fstab.service).
[Unit]
Description=BackOtter test data (ext4, not in fstab)

[Mount]
What=/dev/disk/by-uuid/$ext4_uuid
Where=/mnt/data
Type=ext4
Options=defaults

[Install]
WantedBy=local-fs.target
EOF
put /etc/systemd/system/media-data.mount <<EOF
# make-unlisted-mount.sh: a FAT32 mounted as udisks would, which no line of
# the running system's fstab mounts (bko-unlisted-fstab.service).
[Unit]
Description=BackOtter test data (FAT32, not in fstab)

[Mount]
What=/dev/disk/by-uuid/$fat_uuid
Where=/media/data
Type=vfat
Options=$FAT_OPTS

[Install]
WantedBy=local-fs.target
EOF
put /etc/systemd/system/bko-unlisted-fstab.service <<'EOF'
# make-unlisted-mount.sh: the running system's /etc/fstab is a copy without
# the "bko-unlisted" block, which names /mnt/data and /media/data for the
# host's offline tools only (vm-mount, fsmeta.py).  The copy is in /run, a
# tmpfs, which bko-holt dump leaves out of the layout.
[Unit]
Description=Hide fstab's bko-unlisted block from the running system
DefaultDependencies=no
After=local-fs.target
Before=sysinit.target shutdown.target
Conflicts=shutdown.target
ConditionPathExists=/etc/fstab

[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/bin/sh -c 'install -d -m 0755 /run/bko-unlisted && sed "/^# bko-unlisted begin/,/^# bko-unlisted end/d" /etc/fstab >/run/bko-unlisted/fstab && chmod 0644 /run/bko-unlisted/fstab && mount --bind /run/bko-unlisted/fstab /etc/fstab'

[Install]
WantedBy=sysinit.target
EOF
sudo -n mkdir -p "$mp/etc/systemd/system/local-fs.target.wants" "$mp/etc/systemd/system/sysinit.target.wants"
for u in local-fs.target.wants/mnt-data.mount local-fs.target.wants/media-data.mount sysinit.target.wants/bko-unlisted-fstab.service; do
    sudo -n ln -sfn "/etc/systemd/system/${u#*/}" "$mp/etc/systemd/system/$u"
done
sudo -n tee -a "$mp/etc/fstab" >/dev/null <<EOF
# bko-unlisted begin: for the host's offline tools only (vm-mount, fsmeta.py).
# The running system never sees these lines: bko-unlisted-fstab.service binds
# a copy of this file without them over /etc/fstab at boot, and
# mnt-data.mount and media-data.mount mount the two (make-unlisted-mount.sh).
UUID=$ext4_uuid /mnt/data ext4 defaults 0 0
UUID=$fat_uuid /media/data vfat $FAT_OPTS 0 0
# bko-unlisted end
EOF
# What the test rests on: the running system's copy names neither.
if sed '/^# bko-unlisted begin/,/^# bko-unlisted end/d' "$mp/etc/fstab" | grep -qE '/mnt/data|/media/data'; then
    die "the running system's fstab would still name /mnt/data or /media/data"
fi
uid1000=$(awk -F: '$3 == 1000 { print $1; exit }' "$mp/etc/passwd")

sudo -n "$here/vm-umount" "$mp" >/dev/null || die "vm-umount of the copy failed"
rmdir "$mp" "$dm" "$fm"
echo "Compressing the copy"
qemu-img convert -c -f raw -O qcow2 "$raw" "$part/$name.qcow2"
rm "$raw"
qemu-img check -q "$part/$name.qcow2" || die "the copy's qcow2 isn't clean"
install -m 600 "$basedir/id_ed25519" "$part/id_ed25519"
install -m 644 "$basedir/id_ed25519.pub" "$part/id_ed25519.pub"
[[ ! -f $basedir/root-password ]] || install -m 600 "$basedir/root-password" "$part/root-password"
install -m 644 "$basedir/vm-run-options" "$part/vm-run-options"
{
    echo "$name: $(date -u +%FT%TZ), by make-unlisted-mount.sh"
    echo "base: $basedir/$base.qcow2"
    echo "partition $p3 (bko-data, PARTUUID $u3): ext4 UUID $ext4_uuid at /mnt/data (mnt-data.mount); sectors $s3 +$n3"
    echo "partition $p4 (bko-fat, PARTUUID $u4): FAT32 UUID $fat_uuid at /media/data (media-data.mount, $FAT_OPTS); sectors $s4 +$n4"
    echo "uid 1000: ${uid1000:-no user}"
} >"$part/made.txt"
chmod 755 "$part"
[[ ! -e $out ]] || die "$out was made meanwhile"
mv "$part" "$out"
cat "$out/made.txt"
echo "Done: $out (vm-run-options: $(cat "$out/vm-run-options"))"
