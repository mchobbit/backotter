#!/bin/sh
# inimage.sh's half inside the rescue image (as root, over SSH): one
# whole-machine restore by the image's own bko-holt load, measured.
#
#   inimage-inner.sh SRC_DISK SNAPSHOT_PATH [THROUGH [RUN_SIZE]]
#
# RUN_SIZE (tmpfs's size=, 1024M say) remounts /run that size first: the
# image's /run is 10 % of RAM, and load's list of every restored path
# (atimes.before.gz in /run/bko-holt; before 2026-12-15 atimes.before and
# atimes.after, uncompressed) outgrew it on a small machine with a big
# backup; a larger /run shows what memory alone allows.
#
# The repository disk (label BKOREPO: restmem.sh fetch's) is mounted
# read-only at /mnt/repo: its repo/, pw and layout.json, and bko-holt when
# inimage.sh --holt put one there: that one runs instead of the image's.
# The target is the disk with serial bkotgt0.  load runs as bs1-restore runs it (--map, --erase,
# --only-disk, --repo, --password-file, --snapshot latest:PATH), plus
# --no-nvram (the VM's firmware store isn't the machine's), through THROUGH
# (default close: every stage), in a systemd scope of its own
# (restmem-load.scope, MemoryAccounting, OOMPolicy=continue, no cap), so its
# cgroup is bko-holt's whole tree: bko-holt, the archiver and every tool a
# stage runs.  Every 0.5 s a line goes to /dev/shm/restmem/samples.tsv: the
# scope's anon, file, shmem and current; bko-holt's own VmRSS and VmHWM, the
# archiver's VmRSS, the tree's summed VmRSS and its commands; the system's
# MemAvailable, MemFree, Shmem and swap used; zram0's mm_stat (data stored,
# compressed, memory used).  Before it: /proc/meminfo, swapon, /cdrom's
# source and size (toram or not), the image's bko-holt version, load's plan.
# After it: load's exit status, the scope's memory.peak and memory.events,
# the kernel's OOM lines; df of /run, /tmp, / and /dev/shm before and
# after, and of /run in each sample (load keeps its list of every restored
# path, atimes.before.gz, in /run/bko-holt, a tmpfs).
# On a low-RAM boot (inimage.sh --lowmem's bko.lowmem, or --default's
# automatic mode under 3.0 GiB) load runs as bko-stick-restore
# runs it there: under the image's own lowmem_cap (bko-stick-lib, sourced by
# a bash wrapper that then execs load), which exports BKO_ARCHIVER_THREADS,
# GOMAXPROCS and RAYON_NUM_THREADS and pins the run to that many CPUs; what it
# applied is in lowmem.log.  Each sample also has the archiver's thread count
# (Threads in its status), and the first archiver seen leaves its
# Cpus_allowed_list and those three variables in archiver-env.txt.
# Everything is in /dev/shm/restmem (a tmpfs of its own, so that a full
# /run can't cut the records short; it costs well under a MiB of the RAM it
# measures), which inimage.sh copies out.
set -u
SRC=${1:?usage: inimage-inner.sh SRC_DISK SNAPSHOT_PATH [THROUGH]}
SNAP=${2:?usage: inimage-inner.sh SRC_DISK SNAPSHOT_PATH [THROUGH]}
THROUGH=${3:-close}
RUNSIZE=${4:-}
O=/dev/shm/restmem
R=/mnt/repo
mkdir -p "$O"
cat /proc/meminfo >"$O/meminfo.before"
free -m >"$O/free.before"
swapon --show >"$O/swapon.txt" 2>&1
cat /sys/block/zram0/disksize >"$O/zram-disksize" 2>/dev/null
findmnt -no SOURCE,FSTYPE,SIZE /cdrom >"$O/cdrom.txt" 2>&1
du -sm /cdrom >"$O/cdrom-du.txt" 2>/dev/null
cat /proc/cmdline >"$O/cmdline"
cat /run/backotter-lowmem >"$O/lowmem-mark" 2>/dev/null || true
if [ -n "$RUNSIZE" ]; then mount -o remount,size="$RUNSIZE" /run || { echo "can't remount /run size=$RUNSIZE" >"$O/error"; exit 2; }; fi
df -k /run /tmp / /dev/shm >"$O/df.before" 2>&1
if [ -x "$R/bko-holt" ]; then HOLT=$R/bko-holt
else HOLT=$(command -v bko-holt) || { echo "no bko-holt in the image" >"$O/error"; exit 2; }
fi
echo "$HOLT" >"$O/holt-path"
"$HOLT" --version >"$O/holt-version" 2>&1
command -v rustic-bko >"$O/archiver-path" 2>&1
rustic-bko --version >"$O/archiver-version" 2>&1
(umask 077; cp "$R/pw" "$O/pw")
T=$(readlink -f /dev/disk/by-id/virtio-bkotgt0) || { echo "no target disk bkotgt0" >"$O/error"; exit 2; }
TN=${T#/dev/}
echo "$T" >"$O/target"
set -- "$HOLT" load "$R/layout.json" --map "$SRC=$T" --erase "$T" --only-disk "$TN" \
    --repo "$R/repo" --password-file "$O/pw" --snapshot "latest:$SNAP" --no-nvram
"$@" >"$O/plan.txt" 2>&1
echo $? >"$O/plan.rc"
CG=/sys/fs/cgroup/system.slice/restmem-load.scope
sample() {
    while [ ! -d "$CG" ]; do sleep 0.05; done
    printf 'time\tanon\tfile\tshmem\tcurrent\tholt_rss_kib\tholt_hwm_kib\tarch_rss_kib\ttree_rss_kib\tmem_avail_kib\tmem_free_kib\tsys_shmem_kib\tswap_used_kib\tzram_orig\tzram_compr\tzram_used\tcomms\trun_used_kib\tarch_threads\n' >"$O/samples.tsv"
    while [ -d "$CG" ]; do
        st=$(awk '$1 == "anon" {a = $2} $1 == "file" {f = $2} $1 == "shmem" {s = $2} END {printf "%d\t%d\t%d", a, f, s}' "$CG/memory.stat" 2>/dev/null) || break
        cur=$(cat "$CG/memory.current" 2>/dev/null) || break
        hr=0 hh=0 ar=0 at=0 tr=0 comms=""
        for p in $(cat "$CG/cgroup.procs" 2>/dev/null); do
            [ -r "/proc/$p/status" ] || continue
            set -- $(awk '$1 == "Name:" {n = $2} $1 == "VmRSS:" {r = $2} $1 == "VmHWM:" {h = $2} $1 == "Threads:" {t = $2} END {print n, r + 0, h + 0, t + 0}' "/proc/$p/status" 2>/dev/null)
            [ $# -eq 4 ] || continue
            tr=$((tr + $2))
            case $1 in
                bko-holt) hr=$((hr + $2)); [ "$3" -gt "$hh" ] && hh=$3 ;;
                rustic-bko | restic-bko | bs1-rustic)
                    ar=$((ar + $2)) at=$((at + $4))
                    if [ ! -e "$O/archiver-env.txt" ]; then
                        { echo "pid $p $1"; grep '^Cpus_allowed_list:' "/proc/$p/status"
                          tr '\0' '\n' <"/proc/$p/environ" | grep -E '^(BKO_ARCHIVER_THREADS|GOMAXPROCS|RAYON_NUM_THREADS)='
                        } >"$O/archiver-env.txt" 2>/dev/null
                    fi ;;
            esac
            case ",$comms," in *",$1,"*) ;; *) comms=${comms:+$comms,}$1 ;; esac
        done
        sys=$(awk '$1 == "MemAvailable:" {a = $2} $1 == "MemFree:" {f = $2} $1 == "Shmem:" {s = $2} $1 == "SwapTotal:" {t = $2} $1 == "SwapFree:" {u = $2} END {printf "%d\t%d\t%d\t%d", a, f, s, t - u}' /proc/meminfo)
        z=$(awk '{printf "%d\t%d\t%d", $1, $2, $3}' /sys/block/zram0/mm_stat 2>/dev/null || printf '0\t0\t0')
        ru=$(df -k /run | awk 'NR == 2 {print $3}')
        printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$(date +%s.%N)" "$st" "$cur" "$hr" "$hh" "$ar" "$tr" "$sys" "$z" "${comms:--}" "$ru" "$at" >>"$O/samples.tsv"
        sleep 0.5
    done
}
# The low-RAM wrapper, on a low-RAM boot (bko.lowmem, or the initrd's mark of
# the automatic low-RAM mode, /run/backotter-lowmem: inimage.sh --default under
# 3.0 GiB; bko-stick-lib's lowmem_mode takes the same two): the image's
# lowmem_cap, then load.
set --
lowmem=" $(cat /proc/cmdline) "
[ ! -e /run/backotter-lowmem ] || lowmem=" bko.lowmem "
case $lowmem in
    *" bko.lowmem "*)
        cat >"$O/lowmem-run" <<'EOF'
#!/bin/bash
LOG=/dev/shm/restmem/lowmem.log
. /usr/local/bin/bko-stick-lib || exit 2
lowmem_cap >/dev/null
exec "$@"
EOF
        chmod 755 "$O/lowmem-run"
        set -- "$O/lowmem-run" ;;
esac
sample &
SPID=$!
date +%s >"$O/start"
# shellcheck disable=SC2016  # the wrapper's own variables
systemd-run --scope --quiet --unit=restmem-load -p MemoryAccounting=yes -p OOMPolicy=continue -- \
    sh -c 'o=$1; shift; cg=/sys/fs/cgroup$(sed -n "s/^0:://p" /proc/self/cgroup)
           "$@" --commit >"$o/load.log" 2>&1; rc=$?
           cat "$cg/memory.peak" >"$o/memory.peak"; cat "$cg/memory.events" >"$o/memory.events"
           echo "$rc" >"$o/rc"; exit "$rc"' \
    sh "$O" "$@" "$HOLT" load "$R/layout.json" --map "$SRC=$T" --erase "$T" --only-disk "$TN" \
    --repo "$R/repo" --password-file "$O/pw" --snapshot "latest:$SNAP" --no-nvram --through "$THROUGH"
date +%s >"$O/end"
wait "$SPID"
rm -f "$O/pw"
cat /proc/meminfo >"$O/meminfo.after"
df -k /run /tmp / /dev/shm >"$O/df.after" 2>&1
ls -la /run/bko-holt >"$O/run-bko-holt.txt" 2>&1
dmesg | grep -iE 'out of memory|oom-kill|oom_reaper|invoked oom' >"$O/oom.txt" 2>/dev/null
cat "$O/rc" 2>/dev/null
