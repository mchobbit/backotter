#!/usr/bin/env bash
# stick-stacks S3 (docs/design/stick-stacks.md): the running guest's own dump,
# for comparison with the stick's offline one (stacks-spike.py --bus virtio
# --script stacks-spike/source.sh, then stacks-dumpdiff.py).
#
#   stacks-running.sh --guest G --holt BKO_HOLT --out DIR [--port P]
#
# Boots a throwaway copy of the guest (vm-lib.sh's vm_boot: its
# vm-run-options, --snapshot, its writes in TMPDIR, /mnt/bko-ram under a
# reservation) with its disks given the serials the stick run gives them
# (--disk-serials BKOS1D0,BKOS1D1,...: the same virtio-blk devices in the same
# PCI slots, now with serials), so that both dumps name the same disks.  The
# disk passphrase is typed on the console where it asks for one
# (console-passphrase, else zfs-passphrase); a luks-keyfile guest unlocks
# itself.  Then BKO_HOLT (the stick run's build) goes to /root/bko-holt-s3
# and
#   bko-holt-s3 dump --only-disk vda [--only-disk vdb ...]
# runs as root, the disks being those whose serial is BKOS1D<N>, in N's
# order.  DIR gets running.json (the dump), running.err, env.txt (what the
# booted system says of itself: kernel, command line, hostname, firmware,
# NVRAM, swaps, block devices), serial.log and vm-run.log.  The binary is
# removed and the guest powered off (vm_halt: only our own QEMU).
#
# Run it on a farm host as m, under a reservation, from a copy of this
# checkout (never sync-hosts.sh):
#   ssh H "cd ~/backotter-work && WEAR_TAG=stickstacks:s3:G ./cmp-run.sh --reserve 2 3 \
#     stickstacks-wt/testvm/realworld/stacks-running.sh --guest G --holt B --out ~/backotter-work/stickstacks/s3/G"
# Exit 0 with a dump, 1 otherwise, 2 on bad usage.
set -uo pipefail
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
WORK=${WORK:-$HOME/backotter-work}
GUEST="" HOLT="" OUT="" PORT=""
usage() { sed -n '/^#   stacks-running.sh /p' "$0" | sed 's/^# *//' >&2; exit 2; }
while [[ $# -gt 0 ]]; do
    [[ $# -ge 2 ]] || usage
    case $1 in
        --guest) GUEST=$2 ;;
        --holt) HOLT=$2 ;;
        --out) OUT=$2 ;;
        --port) PORT=$2 ;;
        *) usage ;;
    esac
    shift 2
done
[[ -n $GUEST && -n $HOLT && -n $OUT ]] || usage
[[ -x $HOLT ]] || { echo "stacks-running: no bko-holt at $HOLT" >&2; exit 2; }
dir=$WORK/vms/$GUEST
[[ -d $dir ]] || { echo "stacks-running: no guest $dir" >&2; exit 2; }
# shellcheck source=../vm-lib.sh
. "$HERE/../vm-lib.sh"
mkdir -p "$OUT"
[[ -n $PORT ]] || PORT=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')

# The disks: the first, then vm-run-options' --disk ones (stacks-spike.py's order).
n=1
if [[ -f $dir/vm-run-options ]]; then
    read -ra o <"$dir/vm-run-options" || true
    for w in "${o[@]}"; do [[ $w == --disk ]] && n=$((n + 1)); done
fi
serials=()
for ((i = 0; i < n; i++)); do serials+=("BKOS1D$i"); done
ser=$(IFS=,; echo "${serials[*]}")

if [[ ! -f $dir/console-passphrase && -f $dir/zfs-passphrase ]]; then
    export VM_CONSOLE_KEY=$dir/zfs-passphrase
fi
trap 'vm_halt' EXIT
trap 'exit 1' TERM INT HUP
echo "stacks-running: $GUEST, $n disk(s), port $PORT" >&2
vm_boot "$GUEST" "$PORT" "$OUT" --snapshot --disk-serials "$ser" || exit 1
T=120 vm_put "$HOLT" /root/bko-holt-s3 755 || { echo "stacks-running: can't copy bko-holt in" >&2; exit 1; }
# Disks by serial, in N's order (the dump's own order is the stick's: lsblk's).
# (From /sys: Alpine has no lsblk.)
mapfile -t disks < <(T=60 vm_ssh 'for d in /sys/block/*; do [ -r $d/serial ] && echo "${d##*/} $(cat $d/serial)"; done' | awk '$2 ~ /^BKOS1D[0-9]+$/ { sub("BKOS1D", "", $2); print $2, $1 }' | sort -n | awk '{ print $2 }')
[[ ${#disks[@]} -eq $n ]] || { echo "stacks-running: found ${#disks[@]} of $n BKOS1D disks: ${disks[*]}" >&2; exit 1; }
args=""
for d in "${disks[@]}"; do args+=" --only-disk $d"; done
echo "stacks-running: bko-holt dump$args" >&2
T=600 vm_ssh "/root/bko-holt-s3 dump$args" >"$OUT/running.json" 2>"$OUT/running.err"
rc=$?
T=120 vm_sh '
echo "# uname -r"; uname -r
echo "# /proc/cmdline"; cat /proc/cmdline
echo "# hostname"; cat /proc/sys/kernel/hostname; cat /etc/hostname 2>/dev/null
echo "# /etc/localtime"; ls -l /etc/localtime
echo "# firmware"; [ -d /sys/firmware/efi ] && echo uefi || echo bios
echo "# efibootmgr"; efibootmgr -v 2>&1 | head -n 20
echo "# swaps"; cat /proc/swaps
echo "# lsblk"; lsblk -o NAME,TYPE,FSTYPE,SIZE,RO,SERIAL,MOUNTPOINTS 2>/dev/null || cat /proc/partitions
echo "# mounts"; grep -Ev " /(proc|sys|dev|run)[/ ]" /proc/mounts
' >"$OUT/env.txt" 2>&1
T=30 vm_ssh 'rm -f /root/bko-holt-s3' || true
vm_halt
trap - EXIT
echo "stacks-running: dump exit $rc, $(wc -c <"$OUT/running.json") bytes" >&2
[[ $rc -eq 0 ]] && python3 -c 'import json, sys; json.load(open(sys.argv[1]))' "$OUT/running.json"
