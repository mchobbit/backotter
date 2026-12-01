#!/usr/bin/env bash
# vm-mount's one mount at a time of a volume group LVM activates under the
# guest's own name (a thin pool's: Vanilla OS's vos-root), on disks made here:
# copies of one small raw image whose group (bkovgtPID) has a thin pool and a
# thin root.  Bug V1-vg (bs2all-20261128-101037): two vanilla3 cases at once
# on one host, the second's vm-mount died "a volume group named vos-root is
# already active on this host".  Checks that
#   1. a second mount waits for the first's vm-umount, then mounts (--ro too);
#   2. two waiters: one mounts when the first goes, the other waits for it;
#   3. a wait that runs out (VM_MOUNT_VG_WAIT) fails, leaving nothing set up;
#   4. a group of that name active other than by a vm-mount is refused at
#      once, not waited for.
# Usage: sudo testvm/vm-mount-vg-wait-test.sh WORKDIR   (WORKDIR: made, emptied of
# what this made at the end).  Prints a FAIL line for each check that goes
# wrong and a summary; exit 1 if any.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
[[ $EUID -eq 0 && $# -eq 1 ]] || { echo "usage: sudo $0 WORKDIR" >&2; exit 2; }
w=$(mkdir -p "$1" && realpath "$1")
vg=bkovgt$$
n=0 bad=0
fail() { echo "FAIL $*"; bad=$((bad + 1)); }
check() { n=$((n + 1)); }   # counts a check; fail() records it wrong
lvmx() { "$@" --devicesfile "" --devices "$dev"; }
loops=() mps=() pids=()
cleanup() {
    local p m l
    for p in "${pids[@]}"; do kill "$p" 2>/dev/null; wait "$p" 2>/dev/null; done
    for m in "${mps[@]}"; do "$here/vm-umount" "$m" >/dev/null 2>&1; rmdir "$m" 2>/dev/null; done
    vgchange --devicesfile "" -a n "$vg" >/dev/null 2>&1
    for l in "${loops[@]}"; do losetup -d "$l" 2>/dev/null; done
    rm -f "$w"/img? "$w"/log?
}
trap cleanup EXIT

# The image: GPT, one LVM partition, a thin pool with an ext4 thin root
# holding etc/fstab and a marker.
truncate -s 1G "$w/imga"
printf 'label: gpt\n,,E6D6D379-F507-44C2-A23C-238F2A3DF928\n' | sfdisk -q "$w/imga" || exit 2
l=$(losetup -fP --show "$w/imga") || exit 2
loops+=("$l"); dev=${l}p1
udevadm settle
lvmx pvcreate -q "$dev" >/dev/null && lvmx vgcreate -q "$vg" "$dev" >/dev/null &&
    lvmx lvcreate -q -L 600M -T "$vg/pool" >/dev/null && lvmx lvcreate -q -V 400M -T "$vg/pool" -n root >/dev/null || exit 2
mkfs.ext4 -q "/dev/$vg/root" || exit 2
mkdir -p "$w/m0"; mount "/dev/$vg/root" "$w/m0" || exit 2
mkdir "$w/m0/etc"; echo "/dev/$vg/root / ext4 defaults 0 1" >"$w/m0/etc/fstab"; echo vgt >"$w/m0/marker"
umount "$w/m0"; rmdir "$w/m0"
lvmx vgchange -q -a n "$vg" >/dev/null || exit 2
losetup -d "$l"; loops=()
for x in b c; do cp --sparse=always "$w/imga" "$w/img$x"; done
for x in a b c; do mkdir -p "$w/mp$x"; mps+=("$w/mp$x"); done

mounted() { [[ -f $1/marker ]] && mountpoint -q "$1"; }
# bg X [OPTS]: vm-mount imgX at mpX in the background, its log logX.
bg() { local x=$1; shift; "$here/vm-mount" "$@" "$w/img$x" "$w/mp$x" >"$w/log$x" 2>&1 & pids+=($!); eval "pid_$x=$!"; }
alive() { kill -0 "$1" 2>/dev/null; }
umnt() { "$here/vm-umount" "$w/mp$1" >/dev/null 2>&1 || fail "vm-umount mp$1"; }

# 1. A mounted; B (--ro) waits, then mounts once A is gone.
check; "$here/vm-mount" "$w/imga" "$w/mpa" >/dev/null 2>&1 && mounted "$w/mpa" || fail "1: A did not mount"
check; VM_MOUNT_VG_WAIT=120 bg b --ro; sleep 12
if alive "$pid_b"; then
    grep -q "waiting for vm-umount of $w/mpa" "$w/logb" || fail "1: B waits without saying so: $(cat "$w/logb")"
    umnt a
    wait "$pid_b"; rc=$?
    check; [[ $rc == 0 ]] && mounted "$w/mpb" || fail "1: B after A's vm-umount: exit $rc: $(cat "$w/logb")"
    umnt b
else
    wait "$pid_b"; fail "1: B did not wait for A (exit $?): $(cat "$w/logb")"; umnt a
fi

# 2. A mounted; B and C wait; A goes: one mounts, the other waits on.
check; "$here/vm-mount" "$w/imga" "$w/mpa" >/dev/null 2>&1 && mounted "$w/mpa" || fail "2: A did not mount"
VM_MOUNT_VG_WAIT=180 bg b; VM_MOUNT_VG_WAIT=180 bg c; sleep 12
check; alive "$pid_b" && alive "$pid_c" || fail "2: B and C did not both wait"
umnt a
first="" second=""
for _ in $(seq 60); do
    ! alive "$pid_b" && { first=b second=c; break; }
    ! alive "$pid_c" && { first=c second=b; break; }
    sleep 1
done
if [[ -n $first ]]; then
    eval "wait \$pid_$first"; rc=$?
    check; [[ $rc == 0 ]] && mounted "$w/mp$first" || fail "2: $first after A: exit $rc: $(cat "$w/log$first")"
    sleep 8
    check; eval "alive \$pid_$second" || fail "2: $second did not wait for $first: $(cat "$w/log$second")"
    umnt "$first"
    eval "wait \$pid_$second"; rc=$?
    check; [[ $rc == 0 ]] && mounted "$w/mp$second" || fail "2: $second after $first: exit $rc: $(cat "$w/log$second")"
    umnt "$second"
else
    fail "2: neither B nor C mounted within 60 s of A's vm-umount"
fi

# 3. A wait that runs out: fails, and leaves no state or nbd device behind.
check; "$here/vm-mount" "$w/imga" "$w/mpa" >/dev/null 2>&1 || fail "3: A did not mount"
t0=$SECONDS
VM_MOUNT_VG_WAIT=6 "$here/vm-mount" "$w/imgb" "$w/mpb" >"$w/logb" 2>&1; rc=$?
check; [[ $rc != 0 && $((SECONDS - t0)) -ge 5 ]] && grep -q "still after" "$w/logb" ||
    fail "3: B with VM_MOUNT_VG_WAIT=6: exit $rc after $((SECONDS - t0)) s: $(cat "$w/logb")"
check; [[ ! -e /run/vm-mount/$(systemd-escape --path "$w/mpb") ]] && ! mountpoint -q "$w/mpb" ||
    fail "3: B's failed mount left its state behind"
check; ! grep -qlF "$w/imgb" /sys/block/nbd*/backend 2>/dev/null &&
    ! pgrep -f "qemu-nbd.*$w/imgb" >/dev/null || fail "3: B's failed mount left imgb attached"
umnt a

# 4. The group active by hand (no vm-mount's): refused at once.
l=$(losetup -fP --show "$w/imga"); loops+=("$l"); dev=${l}p1; udevadm settle
lvmx vgchange -q -a y "$vg" >/dev/null 2>&1 || fail "4: could not activate $vg by hand"
t0=$SECONDS
VM_MOUNT_VG_WAIT=120 "$here/vm-mount" --ro "$w/imgb" "$w/mpb" >"$w/logb" 2>&1; rc=$?
check; [[ $rc != 0 && $((SECONDS - t0)) -lt 30 ]] && grep -q "not a vm-mount's" "$w/logb" ||
    fail "4: B beside a hand-activated $vg: exit $rc after $((SECONDS - t0)) s: $(cat "$w/logb")"
lvmx vgchange -q -a n "$vg" >/dev/null 2>&1

echo "vm-mount-vg-wait-test: $n checks, $bad failed"
[[ $bad == 0 ]]
