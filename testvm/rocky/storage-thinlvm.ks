# make-rocky.sh --thinlvm: one disk, BIOS, laid out as the installer does
# by itself for LVM thin provisioning (autopart --type=thinp): GPT with a
# BIOS boot partition, /boot (XFS) as a partition, and the rest the PV of
# volume group rl_ plus the host name, holding the thin pool (pool00) with
# the thin LV root (XFS, /) in it and a plain LV swap beside it.  The disk
# (16 GiB) is too small for autopart's /home.  make-rocky.sh adds
# device-mapper-persistent-data (thin_check and friends) to %packages.
zerombr
clearpart --all --initlabel --drives=vda
autopart --type=thinp

# Fail the install unless / is a thin LV and every kernel's initramfs has
# thin_check: lvm activates a thin pool only after thin_check passes, so
# without it the first boot stops in dracut.  dracut's lvm module adds the
# thin tools (host-only) when it sees a thin LV; build them all again now
# that the pool exists and the package is in.
%post --erroronfail --interpreter=/bin/bash
set -eux
root=$(findmnt -no SOURCE /)
dmsetup table -j "$((0x$(stat -Lc %t "$root")))" -m "$((0x$(stat -Lc %T "$root")))" | grep -q ' thin '
rpm -q device-mapper-persistent-data
dracut -f --regenerate-all
n=0
for m in /lib/modules/*/; do
    k=$(basename "$m")
    [[ -e /boot/vmlinuz-$k ]] || continue
    lsinitrd "/boot/initramfs-$k.img" | grep -q 'sbin/thin_check'
    n=$((n + 1))
done
[[ $n -gt 0 ]]
%end
