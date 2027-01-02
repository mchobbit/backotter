# ht1.sh's HT_LATE_CUT, in the rescuer: late-cut.sh N LOAD...: runs LOAD, load's
# snapshots stage, and while it fills its Nth snapshot resets the machine: like a
# power cut, nothing is synced or unmounted (sysrq b).  Ends only where that
# snapshot never came, and says so.
n=$1; shift
log=${LATE_LOG:-/run/bko-holt/log/load.log}
"$@" & load=$!
while kill -0 "$load" 2>/dev/null; do
    # (Each filling step is logged as it begins; one that is skipped has a line too.)
    if [ "$(sed -n '/^==== stage snapshots$/,$p' "$log" 2>/dev/null | grep -v '^skipped ' | grep -c ' btrfs-snapshot fill ')" -ge "$n" ]; then
        sleep 1
        echo b > "${LATE_SYSRQ:-/proc/sysrq-trigger}"
        exit 0
    fi
    sleep 0.2
done
wait "$load"
echo "late-cut: load ended, exit $?, before it filled its snapshot $n"
exit 1
