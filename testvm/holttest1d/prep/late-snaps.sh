# HT_SOURCE_PREP for ht1.sh's HT_LACKS, HT_LATE_DAMAGE and HT_LATE_CUT, on a
# source with snapper on / (tumbleweed): four snapshots that the system needn't
# have to start, each with a file of its own of MIB MiB that nothing else has.
# (prep/late-big.sh is this file with a bigger one.)  Run as root in the guest's
# throwaway overlay.  A line for each: LATE, its path in the btrfs, its file.
set -eu
MIB=128
d=/usr/share/bko-late
mkdir -p "$d"
df -h /
for i in 1 2 3 4; do
    head -c $((MIB << 20)) /dev/urandom > "$d/only.bin"
    echo "$i" > "$d/number"
    n=$(snapper create --print-number -d "bko-late $i" --cleanup-algorithm number)
    rm "$d/only.bin"
    p=/.snapshots/$n/snapshot
    echo "LATE $(btrfs subvolume show "$p" | head -n 1) $p$d/only.bin"
done
sync
df -h /
