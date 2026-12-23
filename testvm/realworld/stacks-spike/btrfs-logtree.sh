# stacks-spike.py --script: D3's btrfs check shown on a btrfs of the script's
# own, a file in the stick's RAM (any guest; its disks are only looked at):
# a log tree (an fsync not yet committed) makes the superblock's log_root
# non-zero, which `btrfs inspect-internal dump-super` reads without writing;
# a ro,rescue=nologreplay mount leaves it as it is; a plain ro mount replays
# it (writes), which is why the stick never mounts btrfs without it.
# shellcheck source=/dev/null
. "$SPIKE_LIB"

W=$RUN/logtree
mkdir -p "$W/mnt"
mount -t tmpfs -o size=1200M tmpfs "$W" && mkdir -p "$W/mnt" || die "no tmpfs"
SPIKE_CLOSE+=("umount $W")
truncate -s 1G "$W/fs.img"
must mkfs.btrfs -q -L logtree "$W/fs.img"
L=$(losetup --find --show "$W/fs.img") || die "no loop device"
SPIKE_CLOSE+=("! losetup $L >/dev/null 2>&1 || losetup -d $L")
log_root() { btrfs inspect-internal dump-super "$1" | awk '$1 == "log_root" { print $2 }'; }

step "a clean btrfs"
say "log_root: $(log_root "$L")"

step "an fsync with the commit held off (commit=300)"
dmesg -C
must mount -o commit=300 "$L" "$W/mnt"
dmesg | grep -i btrfs | tail -n 6
must btrfs subvolume create "$W/mnt/sv"
sync
must dd if=/dev/urandom of="$W/mnt/sv/f" bs=64K count=4 conv=fsync status=none
# The superblock as an unclean shutdown leaves it: a copy taken now, before
# the transaction commits (the loop device's backing file, read whole).
must cp --sparse=always "$W/fs.img" "$W/dirty.img"
must umount "$W/mnt"
# One device per fsid: the original goes before its copy (same fsid) is looked at.
losetup -d "$L"
btrfs device scan --forget
say "the copy's log_root: $(log_root "$W/dirty.img")"

step "detecting it read-only, and nologreplay keeping it"
before=$(sha256sum <"$W/dirty.img" | cut -d' ' -f1)
D=$(losetup --find --show "$W/dirty.img") || die "no loop device"
SPIKE_CLOSE+=("! losetup $D >/dev/null 2>&1 || losetup -d $D")
lr=$(log_root "$D")
say "dump-super: log_root $lr$([[ $lr != 0 ]] && echo ' -> D3 stops the run here')"
dmesg -C
must mount -t btrfs -o ro,rescue=nologreplay "$D" "$W/mnt"
say "mounted ro,rescue=nologreplay: $(findmnt -no OPTIONS "$W/mnt"); f is $(stat -c %s "$W/mnt/sv/f" 2>/dev/null || echo missing) bytes"
must umount "$W/mnt"
dmesg | grep -i btrfs | tail -n 8
after=$(sha256sum <"$W/dirty.img" | cut -d' ' -f1)
say "ro,rescue=nologreplay: image $([[ $before == "$after" ]] && echo unchanged || echo CHANGED), log_root now $(log_root "$D")"

step "a plain ro mount, for contrast"
dmesg -C
must mount -t btrfs -o ro "$D" "$W/mnt"
say "mounted ro: f is $(stat -c %s "$W/mnt/sv/f" 2>/dev/null || echo missing) bytes"
must umount "$W/mnt"
dmesg | grep -i btrfs | tail -n 8
after2=$(sha256sum <"$W/dirty.img" | cut -d' ' -f1)
say "plain ro: image $([[ $before == "$after2" ]] && echo unchanged || echo CHANGED), log_root now $(log_root "$D")"
step "a clean btrfs mounted ro,rescue=nologreplay (the state letters)"
must mkfs.btrfs -q -f -L clean "$W/fs.img"
C=$(losetup --find --show "$W/fs.img") || die "no loop device"
SPIKE_CLOSE+=("! losetup $C >/dev/null 2>&1 || losetup -d $C")
dmesg -C
must mount -t btrfs -o ro,rescue=nologreplay "$C" "$W/mnt"
must umount "$W/mnt"
dmesg | grep -i btrfs | tail -n 4
dmesg -C
must mount -t btrfs -o ro "$C" "$W/mnt"
must umount "$W/mnt"
dmesg | grep -i btrfs | tail -n 4
step "done"
