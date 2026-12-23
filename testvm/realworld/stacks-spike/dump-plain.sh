# stacks-spike.py --script: a plain guest (ext2/3/4, XFS, vfat, swap
# partitions) through bko-stick-backup's own steps: find the internal disks,
# the one installed system, mount it read-only by its fstab, and
# `bko-holt dump --only-disk` in a chroot of it; then the EXIT trap unbinds and
# unmounts.  A layer's script opens its layer between find_disks and
# find_roots (and replaces refuse_unhandled), the rest as here.
# shellcheck source=/dev/null
. "$SPIKE_LIB"

step "finding the disks"
find_stick
find_disks
[[ ${#INTERNAL[@]} -ge 1 ]] || die "found no internal disk"
refuse_unhandled

step "finding the installed system"
find_roots
[[ ${#ROOTS[@]} -eq 1 ]] || die "want one installed system, found ${#ROOTS[@]} (${ROOTS[*]})"
mount_installed "${ROOTS[0]}"
run findmnt -R "$SRC"
refuse_unmounted "the stick backs up only what the installed system mounts"

step "reading the layout"
spike_tools
chroot_dump "$RUN/layout.json" || die "$DUMP_WHY"
spike_dump_summary "$RUN/layout.json"
step "done"
