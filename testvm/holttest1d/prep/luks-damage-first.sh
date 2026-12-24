# HT_SOURCE_PREP for a guest with one LUKS2 container (ht1.sh's HT_KEEP_LUKS
# and HT_LOAD_ARGS; README "A LUKS2 header the dump can't read"): the JSON of
# the first copy of its header's metadata damaged while the container is open,
# so that bko-holt dump can't read it (json_error).
# Any cryptsetup command that reads the header as root repairs this copy from
# the second one (not dump's own, which run on a private copy of the header,
# holt/src/lukscopy.rs: the undo's "copy 1 still damaged" shows it): nothing
# here runs cryptsetup, and udisks, which may, is stopped.
# Damages nothing itself: it leaves /run/ht-luks-damage, which ht1.sh runs
# last before the dump (its own `cryptsetup status` before that repairs a
# damaged first copy), and /run/ht-luks-undo, with which ht1.sh puts the
# header back after it: the backup opens the container offline.  Says
# LUKS-UNREAD and the device, which ht1.sh holds the dump to.  Never rebooted: the container
# would be repaired as it opened.  Run as root in the guest's throwaway overlay.
set -eu
COPIES=1
# The LUKS2 mappings' devices, from sysfs.  (The pattern's "(": bash 3.2, the
# Mac's sh, where the unit tests run too, ends a $(...) at a lone ")".)
devs=$(for d in /sys/class/block/dm-*; do
    case $(cat "$d/dm/uuid" 2>/dev/null) in (CRYPT-LUKS2-*) ls "$d/slaves" ;; esac
done)
# shellcheck disable=SC2086  # (devs: one word each)
set -- $devs
[ $# -eq 1 ] || { echo "want one open LUKS2 container, found $#: $devs"; exit 1; }
dev=/dev/$1
# Read from the disk: what the page cache holds is dropped first.  (Not
# dd's iflag=direct, whose buffer's alignment is each dd's own affair.)
rd() { blockdev --flushbufs "$dev"; dd if="$dev" bs=4096 skip="$1" count="$2" status=none; }
magic() { rd "$1" 1 | od -An -tx1 -N6 | tr -d ' \n'; }
size=$(printf '%d' "0x$(rd 0 1 | od -An -tx1 -j8 -N8 | tr -d ' \n')")
[ $((size % 4096)) -eq 0 ] && [ "$size" -ge 16384 ] && [ "$size" -le 4194304 ] || { echo "$dev: a header of $size bytes"; exit 1; }
blk=$((size / 4096))
[ "$(magic 0)" = 4c554b53babe ] && [ "$(magic $blk)" = 534b554cbabe ] || { echo "$dev: not two LUKS2 header copies of $size bytes"; exit 1; }
systemctl mask --runtime --now udisks2.service >/dev/null 2>&1 || true
umask 077
rd 0 $((blk * 2)) > /run/ht-luks-header
[ "$(wc -c </run/ht-luks-header)" -eq $((size * 2)) ] || { echo "$dev: its header couldn't be saved"; exit 1; }
cat > /run/ht-luks-undo <<EOF
set -eu
if [ "\$(dd if=$dev bs=4096 skip=1 count=1 status=none | head -c 9)" = BKODAMAGE ]; then echo "$dev: copy 1 still damaged"; else echo "$dev: copy 1 was repaired since it was damaged"; fi
dd if=/run/ht-luks-header of=$dev bs=4096 conv=notrunc,fsync status=none
blockdev --flushbufs $dev
dd if=$dev bs=4096 count=$((blk * 2)) status=none | cmp - /run/ht-luks-header
systemctl unmask --runtime udisks2.service >/dev/null 2>&1 || true
echo "$dev: its header is back as it was"
EOF
# The JSON starts 4 KiB into each copy.  Read back from the disk.
cat > /run/ht-luks-damage <<EOF
set -eu
i=0
while [ \$i -lt $COPIES ]; do
    at=\$((i * $blk + 1))
    printf BKODAMAGE | dd of=$dev bs=4096 seek=\$at conv=notrunc,fsync status=none
    blockdev --flushbufs $dev
    [ "\$(dd if=$dev bs=4096 skip=\$at count=1 status=none | head -c 9)" = BKODAMAGE ] || { echo "$dev: the damage at \$((at * 4096)) didn't reach the disk"; exit 1; }
    i=\$((i + 1))
    echo "$dev: copy \$i's metadata damaged, read back from the disk"
done
EOF
[ "$(rd 1 1 | head -c 1)$(rd $((blk + 1)) 1 | head -c 1)" = "{{" ] || { echo "$dev: its two copies aren't whole"; exit 1; }
echo "LUKS-UNREAD $1"
