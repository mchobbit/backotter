#!/usr/bin/env bash
# What a test job wrote to the host's disks, for the wear log.
#
# Usage (on a KVM test host):
#   [WEAR_TAG=TAG] iolog.sh WHAT -- CMD ...
#       runs CMD, then appends one line to WEAR_LOG for this process's cgroup;
#   [WEAR_TAG=TAG] iolog.sh --cgroup DIR WHAT
#       appends the line for another cgroup (compare.py's qemu-nbd scopes);
#   MARK=$("$WEAR_IOLOG" --keep-mark); ...; "$WEAR_IOLOG" --keep-since "$MARK"
#       from inside a job: what the job's cgroup wrote between the two (each
#       syncs first), added to its line's keep= (below).  For a failed run's
#       state moved out of RAM to keep it (ht1-lib.sh's R to K, t2-host tool
#       guest failed-state's overlay): Test2's write stop rule leaves those
#       bytes out, the wear figures keep them.  With no WEAR_KEEP (no iolog.sh
#       above the job, or WEAR_LOG=off) --keep-since adds nothing.
#
# cmp-run.sh runs every job this way, in a systemd scope of its own (with
# MemoryAccounting, MemoryHigh and MemoryMax: cmp-run.sh's mem_limits) and
# IOAccounting=yes: cgroup v2 then counts the writes of everything in the
# scope, the guest's QEMU and the page cache's writeback for it included.
# io.stat names whole disks, and also the zram, nbd, loop, md, dm and zd (ZFS
# volume) devices the job wrote to.  They are all logged, and wear-report.py
# counts only the physical disks: writes to tmpfs (/mnt/bko-ram) and zram
# reach no disk, so they don't count, which is the point.  Before reading,
# the line syncs, so that what the job left dirty is written (and charged to
# it) first.
#
# WEAR_LOG (default /bkoscratch/wear/jobs.log), tab-separated:
#   END_UTC HOST SCOPE RC SECONDS DISK=BYTES[,DISK=BYTES...] WHAT [KEY=VALUE...]
# e.g. 2026-11-07T05:10:02Z cinqcent bko-st1-5-1762490000.scope 0 812 nvme0n1=4318765056 st1 debian13 tag=cmp:st1:debian13 ...
# WHAT's tabs, CRs and newlines become spaces, and it is cut at 400
# characters.  The KEY=VALUE fields after it are newer than the rest (older
# lines have none).  A reader skips a key it doesn't know, and a missing key
# means unknown:
#   tag=TAG           WEAR_TAG, FAMILY:RUN[:CELL] (ht1:r4all:pop24), with
#                     characters other than A-Za-z0-9._:+@- made _, cut at 160
#   scratch=ram|ssd   WEAR_SCRATCH: where the job's scratch was, the RAM disk or
#                     the host's SSD (cmp-run.sh: a --reserve of some RAM disk,
#                     a --reserve-ssd); none: not known (a job from before
#                     2026-11-23, one with no scratch)
#   serial=DISK:SERIAL,...  the physical disks' serials (Chopin's NVMe names
#                     swap between boots)
#   swpeak=BYTES      the most swap, zram and disk, the cgroup held at once
#   mpeak=BYTES       the cgroup's memory peak, tmpfs pages and page cache included
#   host_dswap=BYTES  what the host wrote to its disk swap while the job ran,
#   host_zram=BYTES   and to zram: everyone's, not the job's (the kernel counts
#                     neither per cgroup); not with --cgroup
#   keep=DISK=BYTES,...  the part of DISK=BYTES a failed run's kept state
#                     wrote (--keep-since); every total still counts it
#   res=D,M[,S]       the job's reservation, GiB (WEAR_RES, from cmp-run.sh):
#                     D of the RAM disk, M of memory, and S of the SSD for a
#                     --reserve-ssd (its D is 0); none: not known (a job from
#                     before 2026-11-30, or not started by cmp-run.sh)
#   mhigh=BYTES       the scope's memory.high and memory.max at the end, as
#   mmax=BYTES        cmp-run.sh set them (none: no limit, "max")
#   upeak=BYTES       the most anon + shmem + swap the cgroup held in one
#                     sample: the memory it can't just drop (page cache it can,
#                     and mpeak counts that too), so the figure to size a
#                     reservation's D + M by
#   rdpeak=BYTES      the most shmem (tmpfs pages charged to it) in one sample:
#                     the job's RAM disk use, /mnt/bko-ram's mostly, its /tmp
#                     and /dev/shm too (resident only: what went to swap is in
#                     upeak and swpeak, not here)
#   mev=HIGH,MAX,OOMKILL  memory.events' high, max and oom_kill counts at the
#                     end: how often it was over memory.high (throttled and
#                     reclaimed), hit memory.max, and was OOM-killed
#   The sampler behind upeak and rdpeak reads memory.stat and
#   memory.swap.current every WEAR_SAMPLE_S (default 5) seconds, a final
#   sample at the end too, so a spike shorter than that can be missed;
#   upeak and rdpeak need a sample (a job of under WEAR_SAMPLE_S has the
#   final one only).  WEAR_SAMPLE_S=0: no sampler, no upeak or rdpeak.
# The job gets WEAR_KEEP (the file --keep-since appends DISK=BYTES lines to,
# read and removed by the line) and WEAR_IOLOG (this script).
# A qemu-nbd scope's line has SCOPE its own and WHAT "nbd for JOB_SCOPE";
# wear-report.py adds it to its job's.  WEAR_LOG=off logs nothing.
set -u
tag=${WEAR_TAG:-}; tag=${tag//[!A-Za-z0-9._:+@-]/_}; tag=${tag:0:160}; s0="" keepf="" keepd="" samp="" peakf=""
# This job's alone: CMD and what it starts (a --reserve of its own) don't inherit it.
scratch=${WEAR_SCRATCH:-}; unset WEAR_SCRATCH
res=${WEAR_RES:-}; unset WEAR_RES
[[ $res =~ ^[0-9]+([.][0-9]+)?(,[0-9]+([.][0-9]+)?){1,2}$ ]] || res=""

sample() {  # CGROUP_DIR: SU, anon + shmem + swap, and SSH, shmem, bytes now (no fork)
    local k v an=0 sh=0 sw=0
    while read -r k v; do
        case $k in anon) an=$v ;; shmem) sh=$v ;; esac
    done 2>/dev/null <"$1/memory.stat"
    read -r sw 2>/dev/null <"$1/memory.swap.current"
    [[ $an =~ ^[0-9]+$ ]] || an=0; [[ $sh =~ ^[0-9]+$ ]] || sh=0; [[ $sw =~ ^[0-9]+$ ]] || sw=0
    SU=$((an + sh + sw)) SSH=$sh
}
sampler() {  # CGROUP_DIR FILE SECS: the running maxima "UPEAK RDPEAK" in FILE, until TERM
    # (or until this script is gone), with a last sample on TERM.  It sleeps in the
    # background and waits, so that a TERM is taken at once.  (bash 5.2.37 can
    # drop a trapped TERM, ht1-lib.sh's ht_sampler says when: not seen with this
    # loop, which forks no substitution, but stop() bounds the stop.)
    local cg=$1 f=$2 secs=$3 up=0 rp=0 sl="" top=$$
    peak() {
        sample "$cg"
        ((SU > up || SSH > rp)) || return 0
        ((SU > up)) && up=$SU; ((SSH > rp)) && rp=$SSH
        printf '%s %s\n' "$up" "$rp" >"$f"
    }
    trap '[ -z "$sl" ] || kill "$sl" 2>/dev/null; peak; exit 0' TERM
    while kill -0 "$top" 2>/dev/null; do
        peak
        sleep "$secs" & sl=$!
        wait "$sl"; sl=""
    done
}
# PID: the sampler's stop: TERM, again each second (one can be lost), a KILL
# with a note on stderr if it is still there after 15 s (its last sample
# lost, the maxima so far kept); then reaped.  A lone TERM and a wait with no
# end can hang the job's end for good (ht1-lib.sh's ht_end did, cage 2026-11-30).
stop() {
    local p=$1 i
    kill -TERM "$p" 2>/dev/null
    for ((i = 1; i <= 150; i++)); do
        live "$p" || break
        sleep 0.1
        ((i % 10)) || kill -TERM "$p" 2>/dev/null
    done
    if live "$p"; then
        echo "${0##*/}: note: the sampler (pid $p) didn't end within 15 s of TERM: KILLed" >&2
        kill -KILL "$p" 2>/dev/null
    fi
    wait "$p" 2>/dev/null
    return 0
}
live() {  # PID: there, and not a zombie
    local l=""
    read -r l 2>/dev/null <"/proc/$1/stat" || return 1
    l=${l##*) }
    [ "${l%% *}" != Z ]
}

wbytes() {  # CGROUP_DIR -> DISK=BYTES,...: what the cgroup has written, every device io.stat names
    local mm rest w dev out=""
    [ -r "$1/io.stat" ] || return 0
    while read -r mm rest; do
        w=$(sed -n 's/.*wbytes=\([0-9]*\).*/\1/p' <<<"$rest")
        [ -n "$w" ] && [ "$w" -gt 0 ] || continue
        dev=$(readlink -f "/sys/dev/block/$mm")
        out+="${out:+,}${dev##*/}=$w"
    done <"$1/io.stat"
    printf '%s\n' "$out"
}

swapw() {  # -> "DISK ZRAM": bytes the host has written to its swap devices (/proc/swaps)
    awk 'FNR == NR { if (FNR > 1) { n = $1; sub(/.*\//, "", n); sw[n] = 1 } next }
         ($3 in sw) { if ($3 ~ /^zram/) z += $10 * 512; else d += $10 * 512 }
         END { printf "%.0f %.0f\n", d, z }' /proc/swaps /proc/diskstats 2>/dev/null
}

line() {  # CGROUP_DIR RC SECONDS WHAT
    local cg=$1 rc=$2 secs=$3 what=$4 log=${WEAR_LOG:-/bkoscratch/wear/jobs.log} out="" ser="" x="" \
        mm rest w name dev pu="" pr=""
    # The sampler's maxima, once it has taken its last sample (first, whatever
    # is logged: it is never left running).
    if [ -n "$samp" ]; then
        stop "$samp"; samp=""
        read -r pu pr 2>/dev/null <"$peakf"
    fi
    [ "$log" = off ] && return 0
    [ -r "$cg/io.stat" ] || return 0
    sync
    while read -r mm rest; do
        w=$(sed -n 's/.*wbytes=\([0-9]*\).*/\1/p' <<<"$rest")
        [ -n "$w" ] && [ "$w" -gt 0 ] || continue
        dev=$(readlink -f "/sys/dev/block/$mm") name=${dev##*/}
        out+="${out:+,}$name=$w"
        case $dev in /sys/devices/virtual/block/*) continue ;; esac   # zram, nbd, loop, md, dm, zd
        w=$(cat "/sys/block/$name/device/serial" 2>/dev/null || lsblk -dno SERIAL "/dev/$name" 2>/dev/null)
        w=${w//[!A-Za-z0-9._-]/}
        [ -n "$w" ] && ser+="${ser:+,}$name:$w"
    done <"$cg/io.stat"
    [ -n "$tag" ] && x+=$'\t'"tag=$tag"
    case $scratch in ram|ssd) x+=$'\t'"scratch=$scratch" ;; esac
    [ -n "$ser" ] && x+=$'\t'"serial=$ser"
    if [ -n "$keepf" ] && [ -s "$keepf" ]; then
        w=$(awk -F= 'NF == 2 && $1 ~ /^[A-Za-z0-9._-]+$/ && $2 ~ /^[0-9]+$/ { s[$1] += $2 }
                     END { for (d in s) printf "%s%s=%.0f", (n++ ? "," : ""), d, s[d] }' "$keepf")
        [ -n "$w" ] && x+=$'\t'"keep=$w"
    fi
    w=$(cat "$cg/memory.swap.peak" 2>/dev/null); [[ $w =~ ^[0-9]+$ ]] && x+=$'\t'"swpeak=$w"
    w=$(cat "$cg/memory.peak" 2>/dev/null); [[ $w =~ ^[0-9]+$ ]] && x+=$'\t'"mpeak=$w"
    [[ $pu =~ ^[0-9]+$ && $pr =~ ^[0-9]+$ ]] && x+=$'\t'"upeak=$pu"$'\t'"rdpeak=$pr"
    [ -n "$res" ] && x+=$'\t'"res=$res"
    w=$(cat "$cg/memory.high" 2>/dev/null); [[ $w =~ ^[0-9]+$ ]] && x+=$'\t'"mhigh=$w"
    w=$(cat "$cg/memory.max" 2>/dev/null); [[ $w =~ ^[0-9]+$ ]] && x+=$'\t'"mmax=$w"
    w=$(awk '$1 == "high" { h = $2 } $1 == "max" { m = $2 } $1 == "oom_kill" { k = $2 }
             END { if (h != "") printf "%d,%d,%d", h, m, k }' "$cg/memory.events" 2>/dev/null)
    [ -n "$w" ] && x+=$'\t'"mev=$w"
    # The host's swap writes since the start (s0; a --cgroup line has none).
    if [ -n "$s0" ] && [[ "$s0 $(swapw)" =~ ^([0-9]+)\ ([0-9]+)\ ([0-9]+)\ ([0-9]+)$ ]]; then
        w=$((10#${BASH_REMATCH[3]} - 10#${BASH_REMATCH[1]})); [ "$w" -ge 0 ] && x+=$'\t'"host_dswap=$w"
        w=$((10#${BASH_REMATCH[4]} - 10#${BASH_REMATCH[2]})); [ "$w" -ge 0 ] && x+=$'\t'"host_zram=$w"
    fi
    what=${what//[$'\t\r\n']/ }; [ ${#what} -le 400 ] || what="${what:0:400}..."
    # A new log is made 666, as wear-setup.sh makes jobs.log: root (a queue's
    # jobs) and m (a --reserve's) both append to it.
    [ -e "$log" ] || { mkdir -p "$(dirname "$log")" && : >>"$log" && chmod 666 "$log"; } 2>/dev/null
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s%s\n' "$(date -u +%FT%TZ)" "$(hostname -s)" "$(basename "$cg")" \
        "$rc" "$secs" "${out:--}" "$what" "$x" >>"$log" 2>/dev/null || true
}

reap() {  # -> rc, CMD's exit status, once CMD is gone (a signal ends a wait early)
    local r
    wait "$child"; r=$?
    while kill -0 "$child" 2>/dev/null; do wait "$child"; r=$?; done
    rc=$r
}

if [ "${1:-}" = --cgroup ]; then
    line "$2" - - "$3"
    exit 0
fi
cg=/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)
if [ "${1:-}" = --keep-mark ]; then   # @DISK=BYTES,... (@ alone: nothing written yet)
    sync; printf '@%s\n' "$(wbytes "$cg")"; exit 0
fi
if [ "${1:-}" = --keep-since ]; then   # MARK: the deltas on stdout, and into WEAR_KEEP
    [ $# -eq 2 ] || { echo "usage: $0 --keep-since MARK" >&2; exit 2; }
    sync
    d=$(awk -v mark="${2#@}" -v cur="$(wbytes "$cg")" 'BEGIN {
            n = split(mark, a, ","); for (i = 1; i <= n; i++) if (split(a[i], kv, "=") == 2) m[kv[1]] = kv[2]
            n = split(cur, a, ","); for (i = 1; i <= n; i++) if (split(a[i], kv, "=") == 2 && kv[2] - m[kv[1]] > 0)
                printf "%s=%.0f\n", kv[1], kv[2] - m[kv[1]] }')
    [ -n "$d" ] || exit 0
    printf '%s\n' "$d"
    [ -n "${WEAR_KEEP:-}" ] && [ -f "$WEAR_KEEP" ] && printf '%s\n' "$d" >>"$WEAR_KEEP"
    exit 0
fi
[ $# -ge 3 ] && [ "$2" = -- ] || { echo "usage: $0 WHAT -- CMD ... | $0 --cgroup DIR WHAT | $0 --keep-mark | $0 --keep-since MARK" >&2; exit 2; }
what=$1; shift 2
t0=$(date +%s) s0=$(swapw)
# The job's WEAR_KEEP: 666, since a job may run as another user than this
# script (cmp-run.sh's --reserve runs it as m, its CMD often under sudo), in
# a folder of its own (fs.protected_regular refuses even root an append to
# another user's file in sticky /tmp).
keepd=""
if [ "${WEAR_LOG:-}" != off ] && keepd=$(mktemp -d /tmp/iolog-keep.XXXXXX 2>/dev/null) &&
        chmod 755 "$keepd" && : >"$keepd/keep" && chmod 666 "$keepd/keep"; then
    keepf=$keepd/keep
    export WEAR_KEEP=$keepf
else
    keepf=""; unset WEAR_KEEP
fi
WEAR_IOLOG=$(readlink -f "$0" 2>/dev/null || echo "$0"); export WEAR_IOLOG
# The memory sampler (upeak, rdpeak): in the job's cgroup, as this script is,
# its maxima in keepd.  Not without keepd (WEAR_LOG=off logs nothing anyway).
ss=${WEAR_SAMPLE_S:-5}; [[ $ss =~ ^[0-9]+$ ]] || ss=5
if [ -n "$keepf" ] && [ "$ss" -gt 0 ] && [ -r "$cg/memory.stat" ] && peakf=$keepd/peak && : >"$peakf"; then
    sampler "$cg" "$peakf" "$ss" </dev/null >/dev/null 2>&1 &
    samp=$!
else
    peakf=""
fi
# In the background, so that a TERM (a reservation ended with kill) still
# gets its line: passed on to CMD, then logged with CMD's own status (143
# when the TERM ended it) once CMD has ended, and not before: else the end
# of the reservation could come while CMD runs.  A signal once CMD has ended
# (during line()) logs CMD's status as it is.
# (<&0: a background command's stdin would be /dev/null otherwise.)
"$@" <&0 &
child=$! rc=""
trap '[ -n "$rc" ] || { kill -TERM "$child" 2>/dev/null; reap; }
      line "$cg" "$rc" "$(($(date +%s) - t0))" "$what"; [ -z "$keepd" ] || rm -rf "$keepd"; exit "$rc"' TERM INT HUP
reap
line "$cg" "$rc" "$(($(date +%s) - t0))" "$what"
[ -z "$keepd" ] || rm -rf "$keepd"
exit "$rc"
