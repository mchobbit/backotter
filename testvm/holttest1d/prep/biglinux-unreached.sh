# HT_SOURCE_PREP for biglinux (ht1.sh), with HT_TOP_ROW=1 and HT_NOT_MOUNTED=/data:
# what no mount of the system shows, of every kind that load treats in its own way
# (docs/design/unreached-subvolumes.md, rules R2 to R6):
#   - a Timeshift date with @home, so of two parts, beside the guest's own of one;
#   - @old, an old root: a writable snapshot of @, changed since;
#   - @vol, related to no mounted one, with a subvolume in it, and a read-only
#     snapshot of that;
#   - @data, which fstab mounts at /data without noauto or nofail, not mounted now,
#     with a snapshot in it, as Snapper makes them;
#   - a snapshot and a volume with odd names;
#   - files in the top level itself, with unusual metadata.
# Offline.  Run as root in the guest's throwaway overlay; the source isn't rebooted
# after it.  A line for each file that only one snapshot has, for HT_LACKS and
# HT_LATE_DAMAGE: LATE, the snapshot's path in the btrfs, the file's in the top level.
set -eu
PART_MIB=128   # of each part of the date, for itself
VOL_MIB=256    # of @vol
# (As prep/biglinux-timeshift.sh: a check by cron would change the dates.)
for u in cronie.service crond.service cron.service; do
    if systemctl is-active -q "$u"; then systemctl stop "$u"; echo "stopped $u for this boot"; fi
done
rnd() { head -c "$(($2 << 20))" /dev/urandom > "$1"; }
cfg=/etc/timeshift/timeshift.json
grep -q '"btrfs_mode" *: *"true"' "$cfg" || { echo "Timeshift isn't in btrfs mode ($cfg)"; exit 1; }
sed -i 's/\("include_btrfs_home_for_backup" *: *\)"false"/\1"true"/' "$cfg"
grep -q '"include_btrfs_home_for_backup" *: *"true"' "$cfg" || { echo "Timeshift has no setting to take @home too ($cfg)"; exit 1; }

dev=$(findmnt -no SOURCE / | sed 's/\[.*//')
uuid=$(findmnt -no UUID /)
top=$(mktemp -d)
mount -t btrfs -o noatime,subvolid=5 "$dev" "$top"

# The old root.  (Without most of its files: fsmeta records every one.)
btrfs subvolume snapshot "$top/@" "$top/@old"
rm -rf "$top/@old/usr/share"
echo "an old root" > "$top/@old/etc/bko-old"
rnd "$top/@old/var/old.bin" 16

btrfs subvolume create "$top/@vol"
chown 1234:2345 "$top/@vol"
chmod 2770 "$top/@vol"
rnd "$top/@vol/big.bin" "$VOL_MIB"
cp --reflink=always "$top/@vol/big.bin" "$top/@vol/same.bin"
btrfs subvolume create "$top/@vol/in it"
echo nested > "$top/@vol/in it/file"
btrfs subvolume snapshot -r "$top/@vol/in it" "$top/@vol-snap"
echo later >> "$top/@vol/in it/file"

btrfs subvolume create "$top/@data"
rnd "$top/@data/data.bin" 32
echo one > "$top/@data/number"
btrfs subvolume create "$top/@data/.snapshots"
mkdir "$top/@data/.snapshots/1"
btrfs subvolume snapshot -r "$top/@data" "$top/@data/.snapshots/1/snapshot"
echo two > "$top/@data/number"
mkdir /data
echo "UUID=$uuid /data btrfs subvol=/@data,noatime 0 0" >> /etc/fstab

tab=$(printf '\t')
odd="$top/@home [a-c]* \\ copy "
btrfs subvolume snapshot "$top/@home" "$odd"
echo odd > "$odd/only here"
odd="$top/-vol${tab}#1 {é}!"
btrfs subvolume create "$odd"
echo odd > "$odd/ file "

t="$top/top files"
mkdir "$t"
echo "kept for long" > "$t/file"
ln "$t/file" "$top/hard link"
ln -s "top files/nowhere" "$top/symlink"
mkfifo -m 604 "$t/fifo"
truncate -s 64M "$t/hole"
echo end >> "$t/hole"
echo "two lines" > "$t/line
break"
echo immutable > "$t/immutable"
echo secret > "$top/secret"
chown 4321:65534 "$top/secret"
setfacl -m u:1234:r,g:2345:rw,m::rwx "$top/secret"
setfattr -n user.bko -v "a value" "$top/secret"
chmod 4750 "$top/secret"
setfacl -d -m u:1234:rx "$t"
chmod 1711 "$t"
touch -d '1999-12-31 23:59:58.123456789 UTC' "$top/secret" "$t/file"
touch -h -d '2001-02-03 04:05:06 UTC' "$top/symlink"
chattr +i "$t/immutable"
touch -d '2002-02-02 02:02:02 UTC' "$t"

# The date, last: grub-btrfsd makes its menu anew after it.
d=usr/share/bko-snap
mkdir -p "/$d"
for i in $(seq 1 300); do echo "file $i" > "/$d/s$i"; done
rnd "/$d/only.bin" "$PART_MIB"
rnd /home/only.bin "$PART_MIB"
sync
timeshift --create --scripted --tags O --comments "bko-ht1 with home"
rm "/$d/only.bin" /home/only.bin
echo changed >> "/$d/s10"
sync
timeshift --list --scripted
found=0
for x in "$top"/timeshift-btrfs/snapshots/*/@home; do
    [ -f "$x/only.bin" ] || continue
    x=${x#"$top/"}
    x=${x%/@home}
    [ -f "$top/$x/@/$d/only.bin" ] || { echo "the date $x has no $d/only.bin in @"; exit 1; }
    echo "LATE $x/@ $x/@/$d/only.bin"
    echo "LATE $x/@home $x/@home/only.bin"
    found=$((found + 1))
done
[ "$found" = 1 ] || { echo "$found Timeshift dates have the new files of @home, not 1"; exit 1; }
btrfs subvolume list -a -p -u -q "$top"
umount "$top"
rmdir "$top"
n=$(btrfs subvolume list -a / | grep -c 'timeshift-btrfs/snapshots/[^/]*/@$' || true)
named() { grep -o 'timeshift-btrfs/snapshots/[^/]*/@' /boot/grub/grub-btrfs.cfg 2>/dev/null | sort -u | wc -l; }
for _ in $(seq 30); do
    [ "$(named)" -ge "$n" ] && break
    sleep 2
done
echo "grub-btrfs.cfg names $(named) of $n Timeshift snapshots of @"
if findmnt /data; then echo "/data is mounted"; exit 1; fi
sync
