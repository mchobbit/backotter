#!/usr/bin/env bash
# stick-stacks D11 (vfat in `source open`: fstab's options and the kernel's
# FAT defaults), the running side: a backup of the guest's vfat mounts made
# by the running guest itself, for stacks-d11-compare.py to hold against the
# stick's backup of the same guest.
#
#   stacks-d11-running.sh --guest G --rustic RUSTIC_BKO --out DIR [--port P]
#
# Boots a throwaway copy of the guest as stacks-running.sh does (vm-lib.sh's
# vm_boot, --snapshot: its writes go nowhere; the disk passphrase typed on the
# console where it asks; disk serials BKOS1D<N>).  RUSTIC_BKO (a static
# linux rustic-bko: ~/backotter-work/bko-bin/linux/rustic-bko) goes to
# /root/rustic-bko-d11, and a password made here (DIR/running-pw, mode 600)
# to /run/d11-pw (a test password for this repository only; put DIR in the
# RAM disk, /mnt/bko-ram, under the reservation).  Then, as root, every vfat filesystem the running system
# has mounted (/proc/mounts) is backed up by
#   rustic-bko backup --set-atime yes MOUNT...      (the stick's flags)
# into /root/d11-repo, which comes out to DIR/running-repo (tar over ssh).
# DIR also gets mounts.txt (the vfat lines of /proc/mounts: their options),
# backup.log, serial.log and vm-run.log.  The guest is powered off (vm_halt:
# only our own QEMU).  Exit 0 with a repository, 1 otherwise, 2 on bad usage.
#
# Run it on a farm host as m, under a reservation, from a copy of this
# checkout (never sync-hosts.sh); then the stick's side and the compare:
# stacks-d11-compare.py says how.
set -uo pipefail
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
WORK=${WORK:-$HOME/backotter-work}
GUEST="" RUSTIC="" OUT="" PORT=""
usage() { sed -n '/^#   stacks-d11-running.sh /p' "$0" | sed 's/^# *//' >&2; exit 2; }
while [[ $# -gt 0 ]]; do
    [[ $# -ge 2 ]] || usage
    case $1 in
        --guest) GUEST=$2 ;;
        --rustic) RUSTIC=$2 ;;
        --out) OUT=$2 ;;
        --port) PORT=$2 ;;
        *) usage ;;
    esac
    shift 2
done
[[ -n $GUEST && -n $RUSTIC && -n $OUT ]] || usage
[[ -x $RUSTIC ]] || { echo "stacks-d11-running: no rustic-bko at $RUSTIC" >&2; exit 2; }
dir=$WORK/vms/$GUEST
[[ -d $dir ]] || { echo "stacks-d11-running: no guest $dir" >&2; exit 2; }
# shellcheck source=../vm-lib.sh
. "$HERE/../vm-lib.sh"
mkdir -p "$OUT"
[[ ! -e $OUT/running-repo ]] || { echo "stacks-d11-running: $OUT/running-repo is there already" >&2; exit 2; }
[[ -n $PORT ]] || PORT=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
# The disks' serials, as stacks-running.sh and the stick give them.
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
# The repository's password: a test one, made here, never on a command line.
(umask 077 && head -c 24 /dev/urandom | base64 | tr -d '\n' >"$OUT/running-pw") || exit 1
trap 'vm_halt' EXIT
trap 'exit 1' TERM INT HUP
echo "stacks-d11-running: $GUEST, $n disk(s), port $PORT" >&2
vm_boot "$GUEST" "$PORT" "$OUT" --snapshot --disk-serials "$ser" || exit 1
T=120 vm_put "$RUSTIC" /root/rustic-bko-d11 755 || { echo "stacks-d11-running: can't copy rustic-bko in" >&2; exit 1; }
T=60 vm_put "$OUT/running-pw" /run/d11-pw 600 || exit 1
T=60 vm_ssh "awk '\$3 == \"vfat\"' /proc/mounts" >"$OUT/mounts.txt" || exit 1
mapfile -t mps < <(awk '{ print $2 }' "$OUT/mounts.txt")
[[ ${#mps[@]} -gt 0 ]] || { echo "stacks-d11-running: the running $GUEST mounts no vfat" >&2; exit 1; }
echo "stacks-d11-running: vfat mounts: ${mps[*]}" >&2
q=""
for m in "${mps[@]}"; do
    [[ $m =~ ^/[A-Za-z0-9/._-]*$ ]] || { echo "stacks-d11-running: a mount point this doesn't quote: $m" >&2; exit 1; }
    q+=" $m"
done
R="/root/rustic-bko-d11 -r /root/d11-repo --password-file /run/d11-pw --no-cache --no-progress"
T=1800 vm_ssh "$R init && $R backup --set-atime yes$q && $R snapshots" >"$OUT/backup.log" 2>&1
rc=$?
if [[ $rc -eq 0 ]]; then
    mkdir -p "$OUT/running-repo"
    T=1800 vm_ssh 'tar -C /root/d11-repo -cf - .' | tar -x -C "$OUT/running-repo" || rc=1
fi
T=30 vm_ssh 'rm -rf /root/rustic-bko-d11 /root/d11-repo /run/d11-pw' || true
vm_halt
trap - EXIT
echo "stacks-d11-running: backup exit $rc; repository in $OUT/running-repo" >&2
[[ $rc -eq 0 ]]
