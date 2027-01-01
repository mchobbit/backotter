#!/usr/bin/env bash
# ht1-queue.sh RUN BASEPORT MAXJOBS [QHOST]
# Runs ht1.sh (the one beside this script) for the lines of QHOST's
# /bkoscratch/holttest1d/queue/RUN/todo (default: this host's), taken from the
# top; at most MAXJOBS at once on this host.  Run it as m, on each host that
# takes a share, every one with the same QHOST.
#   ht1-queue.sh --order GUEST[+VARIANT]...   the guests biggest first: the
#                                             order to write todo in
# A todo line is GUEST[+VARIANT][=D][%M], one per line; # starts a comment,
# and a bad line is moved to todo.bad.  Each job works in RAM under its own
# `cmp-run.sh --reserve D M`, D and M from ram-size.sh unless the line gives
# them (HT_RAM=0 here: it reserves no RAM disk and works on /bkoscratch).
# DISK_OVER=1 (the host table's holt_disk_mode: HoltTest2 sets it; default
# 0): with HT_RAM=1, a line whose D is over this host's ceiling (cmp-run.sh
# --ceiling) but whose M fits works on /bkoscratch as with HT_RAM=0 (HT_RAM=0
# and --reserve 0 M for that job alone, NVMe wear under its WEAR_TAG); the
# others stay in RAM, and so does a +img line (ht1.sh runs +img only in RAM:
# one over the ceiling is left for another host).  A +rescue line, whose
# rescuer is the image too, is one wherever +img is said below.
# RAM first, the SSD for overflow (the host table's scratch_mode for this host,
# read from the hosts.json of this script's copy; SCRATCH_MODE in the
# environment instead).
# With HT_RAM=1, each line's place is picked as it is launched (place):
#   ram       every line in the RAM disk, waiting for its room there, as before
#             2026-11-23 (DISK_OVER as given);
#   overflow  DISK_OVER=1, and slots: this host has RAM slots and SSD slots
#             (the table's holt_ram_slots and holt_ssd_slots; HOLT_RAM_SLOTS
#             and HOLT_SSD_SLOTS in the environment instead; MAXJOBS stays the
#             total), a running or waiting job of ours holding one of the kind
#             its scratch is.  A line takes a RAM slot when one is free and
#             its D fits the RAM disk right now, whatever its size, and its
#             D + M the memory (cmp-run.sh --free's "after" figures, whose
#             memory is for both since 2026-11-24); else an SSD slot when one
#             is free and /bkoscratch has room for its D (a line whose D is
#             over this host's RAM-disk ceiling never fits the RAM disk: an
#             SSD slot only; a +img line: a RAM slot only); else it is not
#             started now: it stays in the todo, for the other hosts or for
#             later here, and the next line that can start now is taken
#             instead (the pop skips the others).  A line whose slot is free
#             and whose memory alone is short starts and waits in cmp-run.sh's
#             line, as ever; so does, with no job of ours on this host, a line
#             with room nowhere now (the queue keeps a place in that line).
#             No size alone sends a line to the SSD (a cutoff of 12 GiB did
#             until 2026-11-23: on the big hosts every line of 13 to 29 GiB
#             went to the SSD beside an empty RAM disk), and the slots stand
#             in for the big guests' turns (below).  With 0 SSD slots the mode
#             is ram, with 0 RAM slots ssd;
#   ssd       DISK_OVER=1, and every line works on /bkoscratch (no slots:
#             MAXJOBS alone, as in mode ram).
# Never a +img line.  A line that works on /bkoscratch in a mode other than ram
# runs under `cmp-run.sh --reserve-ssd D M` (its D held against the SSD's free
# space above the host's ssd_floor_gib, the wear log's scratch=ssd; one in the
# RAM disk has scratch=ram), and only when cmp-run.sh --ssd-free has room for
# its D now: with none (a host short of free SSD), the overflow leaves it in
# the RAM disk as in mode ram, and a line over the ceiling goes back to the
# todo for the other hosts.  With a cmp-run.sh that has no
# --reserve-ssd (a host not synced yet) the mode is ram, DISK_OVER=1 kept.
# Big guests (D of BIG_GIB or more, default 13) take turns: one HoltTest run
# per host, running or waiting, ours or not; so do a guest and its variants.
# Not the big ones in mode overflow: there a line starts in the RAM disk only
# when its D fits it right now, by the ledger's own figures (every job's
# reservation, ours or not, and what the tmpfs holds), so two big ones never
# wait on each other and the RAM disk is never promised twice; the RAM slots
# say how many work there at once.
# Nothing new starts while a job of ours waits for its room, so ours wait in
# cmp-run.sh's line one at a time (every 30 min of it is logged, with the
# ledger).  In mode overflow one that has waited LINEWAIT_MIN minutes (default
# 30) there for the RAM disk has its place worked out again, once a minute
# (move_waiting): with an SSD slot and room for it on the SSD by now, and still
# none in the RAM disk, it leaves the line and goes back on top of the todo, no
# failure and with no done row, to be started on the SSD; else it keeps its
# place in line (a +img line always does).  Until 2027-01-01 a place was for
# good: clementi's ubuntu24-luks (D 9, its ceiling) waited 8 h, and the whole
# run with it, for a RAM disk that 9 MB of leftovers kept at 8.9, beside a free
# SSD slot.  BASEPORT is 2600: a job's port is a free one in 2600-2689
# (2690-2699 are for runs by hand).
# Nothing new starts while the CPU (k10temp Tctl, or coretemp's) is at 90 C or more, or less
# than MINFREE_GB (default 80; a failed run is moved there) is free on
# /bkoscratch (a runner with no job of its own that waits so, or on max 0,
# heat or no port, still ends on an empty todo, or one left for other hosts,
# without taking a line: idle_done); above 95 C every running job (its ht1 tree and its QEMU) is
# stopped (SIGSTOP) until it's back under 85 C, or until the runner ends
# (any way but kill -9: README "Stop and abort"), or its last job ends.  A
# runner with no job of its own whose pops have failed for 10 minutes in a
# row ends: "stopped: the queue host can't be read".  Runs that died in RAM are
# swept to /bkoscratch (ht1-lib.sh --sweep) at the start and every loop.
# Guests in ONLY_ELSEWHERE (space-separated), and redox on a host without
# ~/backotter-work/tools/redox, are skipped here and left queued.  So is,
# read again before each take, every line this host can never run: a guest
# of another architecture (*-arm64 on an amd64 host, any other on an aarch64
# one: hosts.py's guest_arch and uname -m); its D or
# M over this host's ceiling (cmp-run.sh --ceiling; with DISK_OVER=1 its M
# only, a D over it working on /bkoscratch, but not +img's); its guest's image
# missing here (~/backotter-work/vms/GUEST/*.qcow2, as the drivers take it:
# a small host's LRU cache holds some guests only); a guest of NEEDS_ZFS
# (space-separated; default Test2's classes.json holt.needs_host_zfs, the
# Linux guests with a ZFS pool, which ht1.sh's backup and verify mount here)
# on a host without OpenZFS's zpool (vm-mount's need; the module alone isn't
# enough), every variant, as Test2's placement keeps them off it; a guest
# whose vm-run-options enroll a MOK (--mok: anduinos2, solus49), every
# variant, on a host without sbverify (sbsigntool), with which ht1.sh's
# verify checks the restored GRUB's signature; a
# Linux line (ht1.sh's, not +img) without the rescuer (HT_RESCUER_IMG's, else
# /bkoscratch/holttest1d/rescuer/rescuer.qcow2) or bin/'s f2fs-tools and
# jfsutils debs, pclinuxos-bios's (not +img) without the UEFI rescuer too
# (ht1.sh's RKERN), a Redox or Sculpt one without the rescuer (a Qubes OS one
# without the UEFI rescuer, or on a host without nested KVM), and a BSD,
# illumos or Haiku guest whose rescuer guest (ht1-bsd.sh's RG: freebsd15-ufs,
# netbsd11, ...) has no image here.  A line taken
# that turns out so anyway (the todo changed, or cmp-run.sh refused its
# --reserve as one that can never fit here) goes back on top of the todo
# (--putback) instead of running, and never counts as a failed job; one that
# can't go back (no answer from the queue host, @STOPPED) stays in todo.taken
# with a done row (rc 1, run_s -), as a job's would.
# On this host: touch queue/RUN/stop to start nothing more (its first line,
# if any, says why in the log: Test2 writes one), queue/RUN/abort
# to also end the running jobs (each keeps its state, as a FAIL does);
# queue/RUN/max-HOST holds a new MAXJOBS for HOST.  queue/RUN/done gets a row
# per job (end_utc host gv rc d_gib m_gib port wait_s run_s),
# queue/RUN/runner-HOST.log what the runner did, /bkoscratch/holttest1d/
# RUN-GV.log each job's output.  HT_HOLT, HT_HOLT_BIN, HT_BKO_BIN, HT_ROUND,
# HT_RUSTIC and HT_RAM reach ht1.sh (paths made absolute), and HT_WORK with
# HT_RECORDS (tests: /mnt/bko-ram/NAME and /bkoscratch/NAME), and HT_STALL_MIN
# (ht1-lib.sh's watchdog; the jobs' Test2 rows then don't count); any other HT_
# one (HT_QUICK, HT_LIMIT_KIB and the like) refuses the start.  HoltTest2's
# T2_RUN, T2_CELLS and T2_HOST_ROOT reach the jobs too (their ledger rows:
# ht1-lib.sh).  bko-holt is HT_HOLT's, HT_HOLT_BIN's or, by default, the
# promoted ~/backotter-work/holt-bin's (ht1.sh's header), whose SHA256SUMS
# must vouch for its linux/bko-holt; the start says Linux's, path and
# sha256, and the log's binaries: line too.  If the binaries (rustic-bko's
# set, and HT_HOLT_BIN's SHA256SUMS when it has one, or holt-bin's) change
# during the run, nothing more starts and a job of ours still in line
# leaves it; nothing more starts either after 3 jobs in a row that
# failed within 60 s, or a line ram-size.sh can't size.
# (--pop is the queue host's half of taking a line, --putback of giving one
# back; --holt prints the bko-holt a runner here would use, SHA12 PATH.)
# Exit 0 when done, stopped or aborted; 2 on bad usage.
set -uo pipefail

W=/home/m/backotter-work
HERE=$(dirname "$(realpath "$0")")
L=/bkoscratch/holttest1d
H=$(hostname -s)
# A todo line (README "Queues: ht1-queue.sh"); [+] is a plus in bash and awk alike.
LINE_RE='^[A-Za-z0-9][A-Za-z0-9_.-]*([+](bigger|oneshot|degraded|smaller|fitbigger|nearfull|refuse|img|rescue|json|reformat-[a-z0-9]+))?(=[0-9.]+)?(%[0-9.]+)?$'
NUM_RE='^[0-9]+([.][0-9]+)?$'
usage() { sed -n '2,/^set -uo/p' "$0" | sed '$d; s/^# \{0,1\}//' >&2; exit 2; }
die() { echo "ht1-queue: $*" >&2; exit 2; }

# The queue host's half of a pop, under the todo's lock: the first good line
# that isn't in SKIP (by its name or its base guest, or as =LINE the line
# itself only), nor big while NOBIG is
# 1 (its =D, else its name in BIGNAMES; both lists comma-separated).  Prints
# it, else @SKIPPED when lines are left, else @EMPTY.  Bad lines go to
# todo.bad.  Exit 0, else nothing was taken.
pop_here() {  # Q HOST NOBIG BIG_GIB SKIP BIGNAMES
    [[ $# -eq 6 && $3 =~ ^[01]$ && $4 =~ $NUM_RE ]] || die "--pop Q HOST NOBIG BIG_GIB SKIP BIGNAMES"
    local q=$1 lk out ans nbad
    { exec {lk}>>"$q/todo.lock" && flock -w 60 "$lk"; } || return 1
    [[ -e $q/todo ]] || { echo @EMPTY; return 0; }
    rm -f "$q/todo.new" "$q/todo.bad.new"
    out=$(awk -v nobig="$3" -v big="$4" -v skip="$5" -v names="$6" -v re="$LINE_RE" -v num="$NUM_RE" \
            -v new="$q/todo.new" -v bad="$q/todo.bad.new" '
        BEGIN { n = split(skip, a, ","); for (i = 1; i <= n; i++) sk[a[i]] = 1
                n = split(names, a, ","); for (i = 1; i <= n; i++) bn[a[i]] = 1 }
        { s = $0; sub(/#.*/, "", s); gsub(/^[ \t\r]+|[ \t\r]+$/, "", s)
          if (s == "") { print > new; next }                    # a comment or a blank line
          nm = s; d = ""; m = ""
          if (match(nm, /%[0-9.]+$/)) { m = substr(nm, RSTART + 1); nm = substr(nm, 1, RSTART - 1) }
          if (match(nm, /=[0-9.]+$/)) { d = substr(nm, RSTART + 1); nm = substr(nm, 1, RSTART - 1) }
          if (s !~ re || (d != "" && d !~ num) || (m != "" && m !~ num)) { print > bad; nbad++; next }
          g = nm; sub(/[+].*/, "", g)
          if (!got && !(s in sk || ("=" s) in sk || nm in sk || g in sk) && !(nobig + 0 && (d != "" ? d + 0 >= big + 0 : nm in bn))) {
              got = 1; ans = s; next }
          left++; print > new }
        END { print (got ? ans : left ? "@SKIPPED" : "@EMPTY"), nbad + 0 }' "$q/todo") ||
        { rm -f "$q/todo.new" "$q/todo.bad.new"; return 1; }
    read -r ans nbad <<<"$out"
    if [[ $ans != @* || $nbad != 0 ]]; then   # todo changes
        [[ -e $q/todo.new ]] || : >"$q/todo.new"
        mv -f "$q/todo.new" "$q/todo" || { rm -f "$q/todo.new" "$q/todo.bad.new"; return 1; }
        [[ -e $q/todo.bad.new ]] && cat "$q/todo.bad.new" >>"$q/todo.bad"
        [[ $ans == @* ]] || echo "$ans $2" >>"$q/todo.taken"
    fi
    rm -f "$q/todo.new" "$q/todo.bad.new"
    echo "$ans"
}

# The queue host's half of giving a taken line back, under the todo's lock:
# LINE goes on top of the todo, and its last todo.taken row (LINE HOST) goes.
# Not a line whose guest has lines in todo.stopped (Test2's stop-os took them
# out: it stays taken).  Prints @BACK, else @STOPPED; exit 0 when it's back.
putback_here() {  # Q LINE HOST
    [[ $# -eq 3 && $2 =~ $LINE_RE ]] || die "--putback Q LINE HOST"
    local q=$1 lk g=${2%%[+=%]*}
    { exec {lk}>>"$q/todo.lock" && flock -w 60 "$lk"; } || return 1
    if [[ -e $q/todo.stopped ]] && awk -v g="$g" '{ s = $0; sub(/#.*/, "", s); gsub(/^[ \t\r]+|[ \t\r]+$/, "", s)
            sub(/[+=%].*/, "", s); if (s == g) f = 1 } END { exit !f }' "$q/todo.stopped"; then
        echo @STOPPED; return 1
    fi
    rm -f "$q/todo.new" "$q/todo.taken.new"
    { printf '%s\n' "$2"; [[ ! -e $q/todo ]] || cat "$q/todo"; } >"$q/todo.new" && mv -f "$q/todo.new" "$q/todo" ||
        { rm -f "$q/todo.new"; return 1; }
    if [[ -e $q/todo.taken ]]; then
        awk -v r="$2 $3" '{ l[NR] = $0; if ($0 == r) k = NR } END { for (i = 1; i <= NR; i++) if (i != k) print l[i] }' \
            "$q/todo.taken" >"$q/todo.taken.new" && mv -f "$q/todo.taken.new" "$q/todo.taken"
        rm -f "$q/todo.taken.new"
    fi
    echo @BACK
}

order() {  # LINE...: biggest D first (a line's own =D, else ram-size.sh's)
    local l k d sz n i=0 names=()
    local -A dd=()
    [[ $# -gt 0 ]] || usage
    for l; do
        [[ $l =~ $LINE_RE ]] || die "not GUEST[+VARIANT][=D][%M]: $l"
        [[ $l == *=* ]] || names+=("${l%%[=%]*}")
    done
    if ((${#names[@]})); then
        sz=$("$HERE/ram-size.sh" "${names[@]}") || exit 2
        while read -r n d _; do dd[$n]=$d; done <<<"$sz"
    fi
    for l; do
        k=${l%%[=%]*}
        if [[ $l =~ =([0-9.]+) ]]; then d=${BASH_REMATCH[1]}; else d=${dd[$k]:-0}; fi
        printf '%s\t%s\t%s\n' "$d" "$((i++))" "$l"
    done | sort -t $'\t' -k1,1gr -k2,2n | cut -f3
}

# The bko-holt the jobs test, as the drivers take it (ht1-lib.sh's
# ht_holt_pick; Linux's said): HOLTP its path and HOLT12 its sha256's first
# 12, and hsums the SHA256SUMS pinned with the binaries: HT_HOLT_BIN's when
# it has one (HoltTest2's builds do); without HT_HOLT or HT_HOLT_BIN the
# promoted holt-bin's, which must vouch for its linux/bko-holt, or every job
# would refuse.  HT_HOLT and HT_HOLT_BIN are absolute by then.
holt_pick() {
    local want
    hsums=""; [[ -z ${HT_HOLT_BIN:-} || ! -f $HT_HOLT_BIN/SHA256SUMS ]] || hsums=$HT_HOLT_BIN/SHA256SUMS
    if [[ -n ${HT_HOLT:-} ]]; then HOLTP=$HT_HOLT
    elif [[ -n ${HT_HOLT_BIN:-} ]]; then
        HOLTP=$HT_HOLT_BIN/linux/bko-holt; [[ ! -f $HT_HOLT_BIN/bko-holt ]] || HOLTP=$HT_HOLT_BIN/bko-holt
        # (an aarch64 host's Linux lines are arm64 guests': linux-arm64's, as ht1.sh takes it)
        [[ $(uname -m) != aarch64 || -f $HT_HOLT_BIN/bko-holt ]] || HOLTP=$HT_HOLT_BIN/linux-arm64/bko-holt
    else
        HOLTP=$W/holt-bin/linux/bko-holt hsums=$W/holt-bin/SHA256SUMS
        [[ -f $HOLTP ]] || die "no $HOLTP (the promoted holt-bin: testvm/promote-bins.sh --sets holt-bin; or set HT_HOLT or HT_HOLT_BIN)"
        want=$(awk '{ n = $2; sub(/^\*/, "", n); sub(/^\.\//, "", n) } n == "linux/bko-holt" { print $1; exit }' "$hsums" 2>/dev/null)
        [[ -n $want && $(sha256sum "$HOLTP" | cut -d' ' -f1) == "$want" ]] ||
            die "$hsums doesn't vouch for $HOLTP (promote holt-bin again): every job would refuse"
    fi
    # (A set without Linux's, HoltTest2's for other systems' cells, is no
    # reason to refuse: each driver checks its own PLATFORM/bko-holt.)
    HOLT12=$(sha256sum "$HOLTP" 2>/dev/null | cut -c1-12); HOLT12=${HOLT12:-none}
}
# --holt: that bko-holt, "SHA12 PATH" (ht1-farm.sh asks each host), or exit 2.
holt_show() {
    local v p
    for v in HT_HOLT HT_HOLT_BIN; do
        [[ -n ${!v:-} ]] || continue
        p=$(realpath -e -- "${!v}" 2>/dev/null) || die "$v=${!v}: no such file"
        export "$v=$p"
    done
    holt_pick
    echo "$HOLT12 $HOLTP"
}

case ${1:-} in
--pop) shift; pop_here "$@"; exit ;;
--putback) shift; putback_here "$@"; exit ;;
--order) shift; order "$@"; exit ;;
--holt) shift; holt_show; exit ;;
esac
[[ $# -eq 3 || $# -eq 4 ]] || usage
RUN=$1 BASE=$2 MAX=$3 QHOST=${4:-}
# RUN as ht1-lib.sh takes it; debug and debug-state are ht1-debug.sh's.
[[ $RUN =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || die "RUN: a letter or digit, then letters, digits, . _ -"
[[ $RUN != debug && $RUN != debug-state ]] || die "RUN $RUN is ht1-debug.sh's"
[[ $BASE == 2600 ]] || die "BASEPORT: 2600 (the queue's ports are 2600-2689; the others' are taken)"
[[ $MAX =~ ^[0-9]+$ ]] || die "MAXJOBS: a number"
MAX=$((10#$MAX))
MINFREE_GB=${MINFREE_GB:-80} BIG_GIB=${BIG_GIB:-13} RAM=${HT_RAM:-1} ONLY_ELSEWHERE=${ONLY_ELSEWHERE:-}
DISK_OVER=${DISK_OVER:-0}
[[ $DISK_OVER == [01] ]] || die "DISK_OVER: 0 (the default) or 1 (a line over the RAM disk works on /bkoscratch)"
# The host's scratch mode and its RAM and SSD slots (the header: hosts.py
# holt-slots, "MODE RAM SSD"); a table that can't say: ram, and MAXJOBS of each.
HOSTS_PY=$(dirname "$HERE")/test2/t2lib/hosts.py
read -r tmode tram tssd < <(python3 -I -B "$HOSTS_PY" holt-slots "$H" 2>/dev/null) || true
MODE=${SCRATCH_MODE:-${tmode:-}}
[[ -n $MODE ]] || MODE=ram
[[ $MODE == ram || $MODE == overflow || $MODE == ssd ]] || die "SCRATCH_MODE: ram, overflow or ssd"
RSLOTS=${HOLT_RAM_SLOTS:-${tram:-}} SSLOTS=${HOLT_SSD_SLOTS:-${tssd:-}}
[[ -n $RSLOTS ]] || RSLOTS=$MAX
[[ -n $SSLOTS ]] || SSLOTS=$MAX
[[ $RSLOTS =~ ^[0-9]+$ && $SSLOTS =~ ^[0-9]+$ ]] || die "HOLT_RAM_SLOTS and HOLT_SSD_SLOTS: whole numbers"
RSLOTS=$((10#$RSLOTS)) SSLOTS=$((10#$SSLOTS))
[[ $MINFREE_GB =~ ^[0-9]+$ ]] || die "MINFREE_GB: a number of GB"
MINFREE_GB=$((10#$MINFREE_GB))
LINEWAIT_MIN=${LINEWAIT_MIN:-30}
[[ $LINEWAIT_MIN =~ ^[0-9]+$ ]] || die "LINEWAIT_MIN: whole minutes in cmp-run.sh's line before a job's place is worked out again"
LINEWAIT_MIN=$((10#$LINEWAIT_MIN))
[[ $BIG_GIB =~ $NUM_RE ]] || die "BIG_GIB: a number of GiB"
[[ $RAM == [01] ]] || die "HT_RAM: 1 (in RAM, the default) or 0 (on /bkoscratch)"
# Any other HT_ setting (debugging, a test hook) would change every job's run
# (sudo -E passes them on).  HT_STALL_MIN does too, but only how long a hung
# stage waits (every job's Test2 row then doesn't count): it passes.
[[ -z ${HT_STALL_MIN+set} || $HT_STALL_MIN =~ ^(0|[1-9][0-9]*)$ ]] ||
    die "HT_STALL_MIN=$HT_STALL_MIN: whole minutes of no progress that stop a job's stage (0: never; no leading zero)"
for v in $(compgen -e); do
    case $v in
    HT_HOLT|HT_HOLT_BIN|HT_BKO_BIN|HT_ROUND|HT_RUSTIC|HT_RAM|HT_WORK|HT_RECORDS|HT_STALL_MIN) ;;
    HT_*) die "$v is set: unset it (the queue's jobs are plain HoltTest1 runs)" ;;
    esac
done
((EUID)) || die "run it as m, not root: cmp-run.sh's lock files are m's"
# Paths as this runner and its jobs both see them (this works in $L, and
# cmp-run.sh in ~/backotter-work).
for v in HT_HOLT HT_HOLT_BIN HT_BKO_BIN HT_RUSTIC; do
    [[ -n ${!v:-} ]] || continue
    p=$(realpath -e -- "${!v}" 2>/dev/null) || die "$v=${!v}: no such file"
    export "$v=$p"
done
[[ -z ${HT_HOLT_BIN:-} || -d $HT_HOLT_BIN ]] || die "HT_HOLT_BIN=$HT_HOLT_BIN: not a directory (DIR/bko-holt, DIR/PLATFORM/bko-holt)"
p=${CMP_RUN:-$W/cmp-run.sh}   # the shared ledger, always
CMP_RUN=$(realpath -e -- "$p" 2>/dev/null) || die "no $p"
# The sweep (as root) takes each WORK/X/Y whose run lock, named after
# RECORDS/X/Y, is free for a dead run: the two go as a pair, the defaults or
# a NAME of their own on both.
WORK=$(realpath -m -- "${HT_WORK:-/mnt/bko-ram/holttest1d}") RECS=$(realpath -m -- "${HT_RECORDS:-$L}")
n=${WORK#/mnt/bko-ram/}
[[ $n =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ && $n != tmp && $WORK == "/mnt/bko-ram/$n" && $RECS == "/bkoscratch/$n" ]] ||
    die "HT_WORK $WORK and HT_RECORDS $RECS: /mnt/bko-ram/NAME and /bkoscratch/NAME, one NAME (holttest1d)"
[[ -z ${HT_WORK+set} ]] || export HT_WORK=$WORK
[[ -z ${HT_RECORDS+set} ]] || export HT_RECORDS=$RECS
mountpoint -q /mnt/bko-ram || die "no RAM disk at /mnt/bko-ram (cmp-run.sh needs it, with HT_RAM=0 too)"
for f in "$HERE/ht1.sh" "$HERE/ht1-lib.sh" "$HERE/ram-size.sh" "$CMP_RUN"; do [[ -x $f ]] || die "no $f"; done
# (HT_RAM=0: every line on /bkoscratch already, under --reserve 0 M as ever.)
((RAM)) || MODE=ram
# A mode other than ram does what DISK_OVER does (the plan places a cell over
# the RAM-disk ceiling here on that), also with a cmp-run.sh from before
# --reserve-ssd (the shared one, not synced yet): then the mode is ram, and
# such a line runs under --reserve 0 M, as DISK_OVER's always did.
MODE_WHY=""
# (Mode overflow with no slot of one kind is the other kind's mode.)
if [[ $MODE == overflow ]] && ((SSLOTS == 0)); then MODE=ram MODE_WHY=" (overflow with 0 SSD slots)"
elif [[ $MODE == overflow ]] && ((RSLOTS == 0)); then MODE=ssd MODE_WHY=" (overflow with 0 RAM slots)"; fi
[[ $MODE == ram ]] || DISK_OVER=1
if [[ $MODE != ram ]] && ! grep -q -- '--reserve-ssd' "$CMP_RUN"; then
    MODE_WHY=" (the host table says $MODE, but $CMP_RUN has no --reserve-ssd yet)"; MODE=ram
fi
# The binaries every job restores with (ht1-lib.sh's ht_rustic_take), pinned.
if [[ -n ${HT_RUSTIC:-} ]]; then
    binfile=$HT_RUSTIC bins="HT_RUSTIC $HT_RUSTIC, no set"
else
    bset=${HT_BKO_BIN:-$W/bko-bin}; [[ -n ${HT_ROUND:-} ]] && bset=$W/round$HT_ROUND/bin
    binfile=$bset/SHA256SUMS
    bins="$bset: $(head -1 "$bset/BUILD-INFO" 2>/dev/null || echo "${HT_ROUND:+round $HT_ROUND}")"
fi
holt_pick
binsum() { [[ -r $binfile ]] || return 0; cat -- "$binfile" ${hsums:+"$hsums"} 2>/dev/null | sha256sum | cut -c1-64; }
BINSUM=$(binsum); [[ -n $BINSUM ]] || die "no $binfile: every job would refuse"
bignames() { "$HERE/ram-size.sh" --host "$H" --big "$BIG_GIB" | paste -sd, -; }
BIGNAMES=$(bignames) || die "ram-size.sh --big $BIG_GIB failed"
read -ra skip <<<"$ONLY_ELSEWHERE"
[[ -x $W/tools/redox/bin/redoxfs ]] || skip+=(redox)   # its tools are on Cinqcent only
# What this host can never run (the header): CANT, SKIP entries made again
# from the todo before each take (cant_scan), and REFUSED, the lines
# cmp-run.sh refused here as never fitting (for the run).  A missing image
# skips the guest (each of its lines), anything else the line only (=LINE).
zfs_guests() {  # classes.json's holt.needs_host_zfs, space-separated (none when it can't be read)
    python3 -I -B -c 'import json, sys; print(" ".join(json.load(open(sys.argv[1]))["holt"].get("needs_host_zfs") or []))' \
        "$(dirname "$HERE")/test2/classes.json" 2>/dev/null
}
NEEDS_ZFS=${NEEDS_ZFS-$(zfs_guests)}
read -ra zfs_list <<<"$NEEDS_ZFS"
HOSTZFS=0   # zpool where root's PATH has it (facts_host.py's caps.zfs)
for p in /usr/sbin/zpool /sbin/zpool /usr/local/sbin/zpool /usr/bin/zpool /bin/zpool; do [[ -f $p && -x $p ]] && HOSTZFS=1; done
((HOSTZFS)) || ! command -v zpool >/dev/null 2>&1 || HOSTZFS=1
# sbverify (sbsigntool), where root's PATH has it: ht1.sh's verify (mok_check)
# holds a MOK guest's restored grubx64.efi to the source's MOK with it.  A
# host without it would give bko-holt a FAIL for its own missing tool
# (choubox, t2h-20261123T1801-d49a), so such a guest is left for the others.
HOSTSBV=0
for p in /usr/local/sbin/sbverify /usr/local/bin/sbverify /usr/sbin/sbverify /usr/bin/sbverify /sbin/sbverify /bin/sbverify; do [[ -f $p && -x $p ]] && HOSTSBV=1; done
CANT=() REFUSED=() NOTNOW=() CANTWHY="" CANTSAID="" CEIL="" WHYNOT="" SSDROOM="" RAMROOM="" RSFREE=1 SSFREE=1 IDLE=1
# This host's architecture and a guest's (hosts.py's guest_arch: *-arm64 is
# arm64, every other amd64): a line of another architecture's guest is never run here.
HOSTARCH=amd64; [[ $(uname -m) == aarch64 ]] && HOSTARCH=arm64
guest_arch() { if [[ $1 == *-arm64 ]]; then echo arm64; else echo amd64; fi; }   # GUEST
has_image() { local f; for f in "$W/vms/$1/"*.qcow2; do [[ -f $f ]] && return 0; done; return 1; }   # GUEST
needs_zfs() { local z; for z in "${zfs_list[@]}"; do [[ $z == "$1" ]] && return 0; done; return 1; }   # GUEST
has_debs() { compgen -G "$L/bin/f2fs-tools_*.deb" >/dev/null && compgen -G "$L/bin/jfsutils_*.deb" >/dev/null; }
# ht1.sh's mok: the guest's vm-run-options (its first line's words) have --mok.
has_mok() { local o=(); [[ -f $W/vms/$1/vm-run-options ]] && read -ra o < "$W/vms/$1/vm-run-options"; [[ " ${o[*]-} " == *" --mok "* ]]; }   # GUEST
# cmp-run.sh's ceiling(), "DISK MEM" (CEIL), or "" when it can't say: then no
# line is held to it here (cmp-run.sh still refuses one over it).
ceil_now() { CEIL=$("$CMP_RUN" --ceiling 2>/dev/null) && [[ $CEIL =~ ^[0-9.]+\ -?[0-9.]+$ ]] || CEIL=""; }
over_ceil() { [[ -n $CEIL && -n $1 && -n $2 ]] && ! fits_ceil "$1" "$2"; }   # D M
fits_ceil() { awk -v c="$CEIL" -v d="$1" -v m="$2" 'BEGIN { split(c, x, " "); exit !(d + 0 <= x[1] + 0 && m + 0 <= x[2] + 0) }'; }
# Why this host can never run a line (WHYNOT, rc 0), else rc 1.  OVER: 1 or 0
# when the ceiling was checked already, else it is checked here.
cant_why() {  # NM GUEST VARIANT D M [OVER]
    local g=$2 v=$3 drv=linux rg="" ri
    [[ $v != rescue ]] || v=img
    case $g in
    freebsd*|hardenedbsd*|ghostbsd*|netbsd*|alpinebsd*|openbsd*|dragonfly*|omnios*|oi*|haiku*) drv=bsd ;;   # ht1.sh's drivers
    redox|sculpt*|qubes*) drv=offline ;;
    esac
    # ht1-bsd.sh's rescuer guest (its RG), booted from the same vms/ (+img's backup and verify too)
    case $g in
    freebsd*|hardenedbsd*|ghostbsd*) rg=freebsd15-ufs ;;
    netbsd*|alpinebsd*) rg=netbsd11 ;;
    dragonfly*) rg=dragonfly6 ;;
    openbsd*) rg=openbsd8 ;;
    omnios*|oi*) rg=omnios60 ;;
    haiku*) rg=haiku6 ;;
    esac
    ri=${HT_RESCUER_IMG:-$L/rescuer/rescuer.qcow2}   # ht1.sh's and ht1-offline.sh's rescuer
    [[ $g != qubes* || -n ${HT_RESCUER_IMG:-} ]] || ri=$L/rescuer/rescuer-uefi.qcow2   # Qubes's: UEFI (ht1-offline.sh)
    [[ $g != *-arm64 || -n ${HT_RESCUER_IMG:-} ]] || ri=$L/rescuer/rescuer-arm64.qcow2   # an arm64 guest's (ht1.sh), with no debs
    WHYNOT=""
    if [[ $(guest_arch "$g") != "$HOSTARCH" ]]; then WHYNOT="an $(guest_arch "$g") guest, and this host is $HOSTARCH"
    elif ! has_image "$g"; then WHYNOT="no $W/vms/$g/*.qcow2 here"
    elif [[ -n $rg ]] && ! has_image "$rg"; then WHYNOT="no $W/vms/$rg/*.qcow2 here (rescuer of $g)"
    elif [[ $drv == offline || ($drv == linux && $v != img) ]] && [[ ! -f $ri ]]; then
        WHYNOT="no rescuer $ri here"
    elif [[ $g == pclinuxos-bios && $v != img && -z ${HT_RESCUER_IMG:-} && ! -f $L/rescuer/rescuer-uefi.qcow2 ]]; then   # ht1.sh's RKERN
        WHYNOT="no rescuer $L/rescuer/rescuer-uefi.qcow2 here (its rebuild boots its kernel)"
    elif [[ $drv == linux && $v != img && $g != *-arm64 ]] && ! has_debs; then WHYNOT="no f2fs-tools and jfsutils debs in $L/bin here"
    elif ((HOSTZFS == 0)) && needs_zfs "$g"; then
        WHYNOT="needs OpenZFS here (NEEDS_ZFS), and this host has no zpool"
    elif [[ $drv == linux ]] && ((HOSTSBV == 0)) && has_mok "$g"; then
        WHYNOT="boots with a MOK (vm-run-options --mok), and this host has no sbverify (apt-get install -y sbsigntool) to check the restored GRUB's signature with"
    elif [[ $g == qubes* ]] && ! grep -qs '[1Y]' /sys/module/kvm_amd/parameters/nested /sys/module/kvm_intel/parameters/nested; then
        WHYNOT="runs Xen nested (Qubes OS), and this host has no kvm_amd/kvm_intel nested=1"
    elif if [[ -n ${6:-} ]]; then ((${6})); else over_ceil "$4" "$5"; fi; then
        WHYNOT="--reserve $4 $5 over this host's ceiling $CEIL${SSDROOM:+ (and /bkoscratch has room for $SSDROOM GiB of scratch now)}"
    fi
    [[ -n $WHYNOT ]]
}
# The todo as it is now (on QHOST, over ssh), for cant_scan, then a line END
# (after a newline: a last line may have none); exit 1
# when it can't be read (no todo: empty).
todo_text() {
    if [[ -z $QHOST ]]; then { [[ ! -e $Q/todo ]] || cat -- "$Q/todo"; } && printf '\nEND\n'; return; fi
    timeout 90 ssh -n -o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=10 \
        -o ServerAliveCountMax=3 -o ControlMaster=no -o ControlPath=none "m@$QHOST" \
        "$(printf 'if [ -e %q ]; then cat -- %q || exit 1; fi; printf "\\nEND\\n"' "$Q/todo" "$Q/todo")" 2>/dev/null
}
cant_scan() {  # [TEXT] -> CANT and CANTWHY ("ENTRY (WHY); ..."), from the todo's good lines;
    # both as they were when the todo can't be read; and NOTNOW, the lines (=LINE) with no
    # place here right now (mode overflow: place_lines' "wait"), which the pop skips this time.
    # TEXT: todo_text's, already read (idle_done's: one read of the queue host, not two)
    local l s nm g v d m n sd sm e over sz k=0 text a
    local -a todo=() names=()
    local -A szd=() szm=() seen=() ov=()
    ceil_now
    SSDROOM=""; [[ $MODE == ram ]] || { SSDROOM=$("$CMP_RUN" --ssd-free 2>/dev/null) && [[ $SSDROOM =~ $NUM_RE ]] || SSDROOM=0; }
    NOTNOW=()
    if (($#)); then text=$1; else text=$(close_locks; todo_text); fi   # (a child: the runner keeps the port locks)
    [[ $text == END || $text == *$'\n'END ]] || return 0
    CANT=() CANTWHY=""
    while IFS= read -r l; do
        s=${l%%#*}; s=${s#"${s%%[![:space:]]*}"}; s=${s%"${s##*[![:space:]]}"}
        [[ $s =~ $LINE_RE ]] || continue
        todo+=("$s")
        [[ $s == *=*%* ]] || names+=("${s%%[=%]*}")
    done <<<"${text%END}"
    ((${#todo[@]})) || return 0
    if ((${#names[@]})) && sz=$("$HERE/ram-size.sh" --host "$H" $(printf '%s\n' "${names[@]}" | sort -u) 2>/dev/null); then
        while read -r n sd sm _; do szd[$n]=$sd szm[$n]=$sm; done <<<"$sz"
    fi
    # The ceiling, for every line at once (one awk).
    if [[ -n $CEIL ]]; then
        while read -r n over; do ov[$n]=$over; done < <(
            for s in "${todo[@]}"; do
                nm=${s%%[=%]*} d="" m=""
                [[ $s =~ =([0-9.]+) ]] && d=${BASH_REMATCH[1]}
                [[ $s =~ %([0-9.]+) ]] && m=${BASH_REMATCH[1]}
                d=${d:-${szd[$nm]:-}} m=${m:-${szm[$nm]:-}}; ((RAM)) || d=0
                [[ -n $d && -n $m ]] && echo "$((k++)) $d $m $([[ $nm == *+img || $nm == *+rescue ]] && echo 1 || echo 0)"
            done | awk -v c="$CEIL" -v dov="${DISK_OVER:-0}" -v lim="$([[ $MODE == ram ]] && echo 0 || echo 1)" -v room="${SSDROOM:-0}" '
                BEGIN { split(c, x, " ") }
                # DISK_OVER: on /bkoscratch, --reserve 0 M (not +img: ht1.sh runs it only in RAM); in a
                # mode other than ram under --reserve-ssd D M, so only with room for its D on the SSD now
                { d = $2 + 0; if (dov + 0 && !($4 + 0) && d > x[1] + 0 && !(lim + 0 && d > room + 0)) d = 0
                  print $1, ((d > x[1] + 0 || $3 + 0 > x[2] + 0) ? 1 : 0) }')
    fi
    k=0
    for s in "${todo[@]}"; do
        nm=${s%%[=%]*} g=${s%%[+=%]*} v="" d="" m=""
        [[ $nm == *+* ]] && v=${nm#*+}
        [[ $s =~ =([0-9.]+) ]] && d=${BASH_REMATCH[1]}
        [[ $s =~ %([0-9.]+) ]] && m=${BASH_REMATCH[1]}
        d=${d:-${szd[$nm]:-}} m=${m:-${szm[$nm]:-}}; ((RAM)) || d=0
        over=0; [[ -n $d && -n $m && -n $CEIL ]] && over=${ov[$((k++))]:-0}
        cant_why "$nm" "$g" "$v" "$d" "$m" "$over" || continue
        if [[ $WHYNOT == "no $W/vms/"* ]]; then e=$g; else e="=$s"; fi
        [[ -z ${seen[$e]:-} ]] || continue
        seen[$e]=1 CANT+=("$e") CANTWHY+="${e#=} ($WHYNOT); "
    done
    # The lines with no slot or no room for them here right now (one awk for them all).
    [[ $MODE == overflow ]] || return 0
    RAMROOM=$(ram_room) || RAMROOM=""
    while read -r n a _; do
        [[ $a != wait ]] || NOTNOW+=("=${todo[$n]}")
    done < <(
        for k in "${!todo[@]}"; do
            s=${todo[$k]} nm=${s%%[=%]*} d="" m=""
            [[ $s =~ =([0-9.]+) ]] && d=${BASH_REMATCH[1]}
            [[ $s =~ %([0-9.]+) ]] && m=${BASH_REMATCH[1]}
            d=${d:-${szd[$nm]:-}} m=${m:-${szm[$nm]:-}}
            [[ -n $d && -n $m ]] && echo "$k $d $m $([[ $nm == *+img || $nm == *+rescue ]] && echo 1 || echo 0)"
        done | INLINE=$IDLE place_lines)
}
Q=$L/queue/$RUN PORTS=/tmp/bko-ht1-ports
mkdir -p "$Q" "$PORTS" || die "can't make $Q or $PORTS"
cd "$L" || die "no $L"
LOG=$Q/runner-$H.log
say() { echo "$(date -u +%FT%TZ) $*" >> "$LOG"; }
# The CPU's: k10temp's Tctl (AMD: all four hosts, the Ryzen 7 255s too), else
# coretemp's package (Intel) or zenpower's; the hottest when there are several.
temp() { local h n x t=0; for h in /sys/class/hwmon/hwmon*; do n=$(cat "$h/name" 2>/dev/null); case $n in k10temp|coretemp|zenpower) x=$(cat "$h/temp1_input" 2>/dev/null) && [[ $x =~ ^[0-9]+$ ]] && (( x / 1000 > t )) && t=$(( x / 1000 )) ;; esac; done; echo "$t"; }
freegb() { df -BG --output=avail "$L" | tail -1 | tr -dc 0-9; }
# PID and its descendants, less a vm-mount or vm-umount at work and what it
# runs: one cut short leaves the host's devices half set up, or a state no
# retry can take down; it finishes, then the driver's trap runs (ht1-lib.sh's
# ht_desc).
tree() { echo "$1"; local c; for c in $(pgrep -P "$1"); do mounting "$c" || tree "$c"; done; }
mounting() { tr '\0' ' ' 2>/dev/null <"/proc/$1/cmdline" | grep -qE '(^|/)vm-u?mount '; }
# The job's own QEMU, as ht1-lib.sh's ht_own takes them: its command line
# names R/ (a run's disks are all in R; a plain substring, not a pattern),
# and it forwards the job's PORT or has the job's TMPDIR=R/tmp in its
# environment (root's: read through sudo -n).  Never one started by hand on
# R's files (with HT_RAM=0, R is K on /bkoscratch).
qemu_of() {  # R PORT
    local p c
    [[ $1 == /?* ]] || return 0
    for p in $(pgrep -f '^qemu-system'); do
        c=$(tr '\0' ' ' 2>/dev/null <"/proc/$p/cmdline") && [[ $c == *"$1/"* ]] || continue
        if [[ ${2:-} =~ ^[0-9]+$ && $c == *":$2-:22"* ]] || sudo -n grep -qzxF -- "TMPDIR=$1/tmp" "/proc/$p/environ" 2>/dev/null; then
            echo "$p"
        fi
    done
    return 0
}
qemu_on() { pgrep -f "^qemu-system.*:$1-:22" || true; }   # anyone's on PORT: ht1-lib.sh's port check (ht_require)
# A HoltTest driver at work (R/.ht/pid's PID; PIDs get reused).
alive() { [[ ${1:-} =~ ^[0-9]+$ ]] && tr '\0' ' ' 2>/dev/null <"/proc/$1/cmdline" | grep -qE 'ht1(-bsd|-offline)?[.]sh '; }
in_ledger() { awk -v p="$1" '$1 == p { f = 1 } END { exit !f }' /mnt/bko-ram/.reserve 2>/dev/null; }
# The heat pause's processes, parents first: a running job's driver's
# descendants and its QEMU.  Never a sudo nor what is under one, the driver
# included (its parent is the inner sudo): a sudo whose command stops stops
# itself, and wakes only if CONT reaches it after its command.
kids() { local c; for c in $(pgrep -P "$1"); do [[ $(cat "/proc/$c/comm" 2>/dev/null) == sudo ]] || { echo "$c"; kids "$c"; }; done; }
held() {  # SLOT: nothing while it is in line or its driver hasn't begun
    local r d
    [[ -n ${TA[$1]} ]] || return 0
    r=$(rdir "${GVS[$1]}" "${JR[$1]:-$RAM}")
    d=$(cat "$r/.ht/pid" 2>/dev/null) && alive "$d" || return 0
    { kids "$d"; qemu_of "$r" "${PORT_OF[$1]:-}"; } | awk '!s[$0]++'
}
hold() {  # STOP|CONT: every running job's (CONT children first)
    local s p
    for s in "${!JOB[@]}"; do
        if [[ $1 == CONT ]]; then mapfile -t p < <(held "$s" | tac); else mapfile -t p < <(held "$s"); fi
        ((${#p[@]} == 0)) || sudo -n kill -"$1" "${p[@]}" 2>/dev/null
    done
}
# A job of ours still in cmp-run.sh's line leaves it: its cmp-run.sh is
# killed under the ledger's lock, so never inside its locked part and never
# once it has its row.
unline() {  # SLOT WHY
    local lk rc=1
    exec {lk}>>/mnt/bko-ram/.reserve.lock || return 1
    flock -w 60 "$lk" && ! in_ledger "${JOB[$1]}" && kill "${JOB[$1]}" 2>/dev/null && rc=0
    exec {lk}>&-
    ((rc)) && return 1
    SIG[$1]=line; say "$2: slot $1's ${GVS[$1]} leaves cmp-run.sh's line (its line is in $Q/todo.taken${QHOST:+ on $QHOST})"
}
# HoltTest runs on this host, ours or not, as "BASE D": the ledger's and the
# line's rows for ht1.sh, the live drivers in WORK and RECORDS, and the runs
# left there under a live reservation (.ht/held: ht1-debug.sh's debug/GUEST
# between its steps) (D 0).
host_runs() {
    local f pid d rest a i r gv h
    for f in /mnt/bko-ram/.reserve /mnt/bko-ram/.reserve.wait; do
        while read -r pid d _ _ rest; do
            [[ $pid =~ ^[0-9]+$ && -d /proc/$pid ]] || continue
            read -ra a <<<"$rest"
            for ((i = 0; i + 1 < ${#a[@]}; i++)); do
                [[ ${a[i]} == ht1.sh || ${a[i]} == */ht1.sh ]] && { echo "${a[i + 1]} $d"; break; }
            done
        done <"$f"
    done 2>/dev/null
    for r in "$WORK"/*/* "$RECS"/*/*; do
        if ! { [[ -e $r/.ht/pid ]] && alive "$(cat "$r/.ht/pid" 2>/dev/null)"; }; then
            h=$(cat "$r/.ht/held" 2>/dev/null); [[ $h =~ ^[0-9]+$ && -d /proc/$h ]] || continue
        fi
        gv=${r##*/}; [[ $gv =~ ^(.*)-(bigger|oneshot|degraded|smaller|fitbigger|nearfull|refuse|img|rescue|rescue-full|json|reformat-[a-z0-9]+)$ ]] && gv=${BASH_REMATCH[1]}
        echo "$gv 0"
    done
}
ge() { awk -v a="$1" -v b="$2" 'BEGIN { exit !(a + 0 >= b + 0) }'; }
rdir() { if ((${2:-$RAM})); then echo "$WORK/$RUN/$1"; else echo "$RECS/$RUN/$1"; fi; }   # GV [RAM]: the job's R
waiting() { [[ $1 == "$WHY" ]] || { [[ -z $2 ]] || say "waiting: $2"; WHY=$1; }; }   # KEY TEXT: once per reason
stop_why() { local w; w=$(head -n 1 "$Q/stop" 2>/dev/null | tr -d '\r' | cut -c1-200); [[ -z $w ]] || echo " ($w)"; }   # queue/RUN/stop's first line
sweep() {  # runs that died in RAM: their records to /bkoscratch, R deleted (as root)
    local out rc l
    out=$(sudo -n -E "$HERE/ht1-lib.sh" --sweep "$WORK" 2>&1); rc=$?
    if ((rc == 0)); then
        SWEPT=""; [[ -z $out ]] || while IFS= read -r l; do say "sweep: $l"; done <<<"$out"
    elif [[ "$rc $out" != "$SWEPT" ]]; then   # a failure, once until it changes
        SWEPT="$rc $out"; say "sweep failed (rc $rc): ${out//$'\n'/ | }"
    fi
}

where="in RAM"; ((RAM)) || where="on /bkoscratch (HT_RAM=0)"
((RAM && DISK_OVER)) && where+=", a line over this host's RAM-disk ceiling on /bkoscratch (DISK_OVER=1)"
((RAM)) && where+=", scratch_mode $MODE$MODE_WHY"
((RAM)) && [[ $MODE == overflow ]] && where+=" ($RSLOTS RAM slots, $SSLOTS SSD slots: a line in a free RAM slot when its D fits the RAM disk now, else in a free SSD slot, else not now)"
say "start: run $RUN, ports $BASE-$((BASE + 89)), at most $MAX, queue ${QHOST:-here}, $HERE/ht1.sh, $where"
say "env: $(env | grep -E '^(HT_[A-Za-z0-9_]*|T2_[A-Za-z0-9_]*|BIG_GIB|MINFREE_GB|LINEWAIT_MIN|ONLY_ELSEWHERE|NEEDS_ZFS|CMP_RUN|DISK_OVER|SCRATCH_MODE|HOLT_RAM_SLOTS|HOLT_SSD_SLOTS)=' | sort | tr '\n' ' ')"
say "binaries: $bins (sha256 ${BINSUM:0:12} of $binfile${hsums:+ and $hsums}); bko-holt $HOLT12 ($HOLTP)"
echo "ht1-queue: bko-holt $HOLT12 ($HOLTP); log $LOG"
if [[ $MODE == overflow ]]; then say "big (D >= $BIG_GIB GiB): no turns in mode overflow (a line starts in the RAM disk only when its D fits it now)"
else say "big (D >= $BIG_GIB GiB; one at a time here): ${BIGNAMES//,/ }"; fi
((${#skip[@]})) && say "left for other hosts: ${skip[*]}"
ceil_now
say "this host: ceiling ${CEIL:-not known (cmp-run.sh --ceiling)}, OpenZFS $( ((HOSTZFS)) && echo yes || echo "no (left for others: $NEEDS_ZFS)"), rescuer $([[ -f ${HT_RESCUER_IMG:-$L/rescuer/rescuer.qcow2} ]] && echo yes || echo no) (${HT_RESCUER_IMG:-$L/rescuer/rescuer.qcow2}), bin/ debs $(has_debs && echo yes || echo no), sbverify $( ((HOSTSBV)) && echo yes || echo "no (the MOK guests are left for others: apt-get install -y sbsigntool)")"
SWEPT=""; sweep
for d in "$WORK"/*/*; do
    [[ -d $d ]] || continue
    case ${d#"$WORK"/} in debug/*|debug-state/*) continue ;; esac   # ht1-debug.sh's
    p=$(cat "$d/.ht/pid" 2>/dev/null)
    alive "$p" && continue
    # (Left in RAM on purpose, HT_CLEAN=0 or HT_KEEP=1, while the reservation it names lives.)
    h=$(cat "$d/.ht/held" 2>/dev/null); [[ $h =~ ^[0-9]+$ && -d /proc/$h ]] && continue
    if [[ ! -d $d/.ht ]]; then why="no .ht: not ht1-lib.sh's"
    elif [[ -n $p ]]; then why="its pid $p is gone"
    elif [[ -n $h ]]; then why="the reservation in its .ht/held ($h) is gone"
    else why="no .ht/pid"; fi
    say "leftover in the RAM disk, left alone: $d ($(du -sh "$d" 2>/dev/null | cut -f1), $why)"
done
hr=$(host_runs)
[[ -z $hr ]] || say "HoltTest runs here already (guest D; their guests and the big ones wait): ${hr//$'\n'/, }"

declare -A JOB=() GVS=() BASEG=() PORT_OF=() PLK=() JD=() JM=() T0=() TA=() WARN=() SIG=() LINE_OF=() JR=()   # per slot
NEWPORT="" NEWLK="" WHY="" paused=0 newbig=0 changed=0 BROKE="" QUICK="" NQUICK=0
IDLE_AT="" POPFAILS=0 POPFAIL_T0=0   # idle_done's last read (SECONDS); the pops failed in a row with no job of ours, since
LOOKED=-60   # move_waiting's last look (SECONDS)
POPFAIL_S=600   # a pop failing for this long (s) with no job of ours ends the runner
# A runner that ends (TERM, INT, HUP, or its own exit) resumes the jobs it
# paused: stopped, they would hold their reservations forever.  (A kill -9
# can't be caught: README "Stop and abort".)
trap '((paused == 0)) || { hold CONT; paused=0; say "resumed: the runner is exiting"; }' EXIT
trap 'exit 143' TERM; trap 'exit 130' INT; trap 'exit 129' HUP

close_locks() {  # [keep]: in a child, close the port locks' fds (keep: all but NEWLK's)
    local s fd
    for s in "${!PLK[@]}"; do fd=${PLK[$s]}; exec {fd}>&-; done
    [[ ${1:-} == keep || -z $NEWLK ]] || exec {NEWLK}>&-
}
free_port() {  # -> NEWPORT, locked (NEWLK) until its job ends: no job of ours, listener or QEMU on it
    local p s fd
    for ((p = BASE; p <= BASE + 89; p++)); do
        for s in "${!PORT_OF[@]}"; do [[ ${PORT_OF[$s]} == "$p" ]] && continue 2; done
        [[ -z $(ss -Hltn "sport = :$p" 2>/dev/null) ]] || continue
        [[ -z $(qemu_on "$p") ]] || continue
        exec {fd}>>"$PORTS/$p.lock" || continue
        if flock -n "$fd"; then NEWPORT=$p NEWLK=$fd; return 0; fi
        exec {fd}>&-
    done
    return 1
}
nobig() {  # RUNS ("BASE D" lines): 1 when a big one runs or waits here
    local s g d
    for s in "${!JOB[@]}"; do ge "${JD[$s]}" "$BIG_GIB" && { echo 1; return; }; done
    while read -r g d; do [[ -n $d ]] && ge "$d" "$BIG_GIB" && { echo 1; return; }; done <<<"$1"
    echo 0
}
in_line() { local s; for s in "${!JOB[@]}"; do [[ -n ${TA[$s]} ]] || { echo "$s"; return 0; }; done; return 1; }
pop() {  # NOBIG RUNS -> a todo line, @SKIPPED or @EMPTY; anything else is a failed pop
    local s g a=() sk=("${skip[@]}" "${CANT[@]}" "${REFUSED[@]}" "${NOTNOW[@]}")
    # A guest and its variants: one at a time here, ours or not.
    for s in "${!BASEG[@]}"; do sk+=("${BASEG[$s]}"); done
    while read -r g _; do [[ -z $g ]] || sk+=("$g"); done <<<"$2"
    a=("$Q" "$H" "$1" "$BIG_GIB" "$(IFS=,; echo "${sk[*]}")" "$BIGNAMES")
    close_locks   # (in $(...): the runner keeps them)
    [[ -n $QHOST ]] || { pop_here "${a[@]}"; return; }
    timeout 90 ssh -n -o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=10 \
        -o ServerAliveCountMax=3 -o ControlMaster=no -o ControlPath=none "m@$QHOST" \
        "$(printf '%q ' "$HERE/ht1-queue.sh" --pop "${a[@]}")"
}
# cmp-run.sh --free's "after" figures, "DISK MEM": the room a new --reserve
# would be offered right now (the RAM disk's and the memory's, those in its
# line counted); rc 1 when it can't say.  With PID, a waiter in that line:
# the room at its own place there, those before it counted and not itself nor
# those behind; with -PID, the room a new --reserve would have with PID gone
# from the line (both by cmp-run.sh's own after_line, cut out of it as drive.py
# does, on --free's first figures; rc 1 too when PID has no row in the line).
ram_room() {  # [PID|-PID]
    local fr ad am w me=${1:-} p; p=${me#-}
    fr=$("$CMP_RUN" --free 2>/dev/null) || return 1
    if [[ -z $me ]]; then read -r _ ad am < <(sed -n '3p' <<<"$fr")
    else
        w=$(cat /mnt/bko-ram/.reserve.wait 2>/dev/null) && grep -q "^$p " <<<"$w" || return 1
        [[ $me != -* ]] || { me=0; w=$(sed "/^$p /d" <<<"$w"); }
        read -r ad am < <(sed -n '1p' <<<"$fr")
        read -r ad am _ < <(eval "$(sed -n '/^after_line()/,/^}/p' "$CMP_RUN")"
                            after_line "$me" "$ad" "$am" "$(cat /mnt/bko-ram/.reserve 2>/dev/null)" "$w" 2>/dev/null)
        [[ ${ad:-} != -* ]] || ad=0.0   # (held back for: under 0, as --free floors it)
        [[ ${am:-} != -* ]] || am=0.0
    fi
    [[ ${ad:-} =~ $NUM_RE && ${am:-} =~ $NUM_RE ]] || return 1
    echo "$ad $am"
}
# This runner's free slots: RSFREE and SSFREE (1: a RAM slot, an SSD slot is
# free; always 1 outside mode overflow, where MAXJOBS alone counts) and IDLE
# (1: no job of ours here, running or in cmp-run.sh's line).
slots_now() {
    local s nr=0 ns=0
    for s in "${!JOB[@]}"; do if ((${JR[$s]:-$RAM})); then nr=$((nr + 1)); else ns=$((ns + 1)); fi; done
    IDLE=1; ((nr + ns == 0)) || IDLE=0
    RSFREE=1 SSFREE=1
    [[ $MODE == overflow ]] || return 0
    ((nr < RSLOTS)) || RSFREE=0
    ((ns < SSLOTS)) || SSFREE=0
}
# Where each line's scratch goes (the header), for the lines on stdin, "K D M
# IMG" (IMG 1: a +img line), as "K ANSWER":
#   ram        in the RAM disk, under --reserve D M (a RAM slot);
#   ssd WHY    on /bkoscratch (an SSD slot; mode ram's DISK_OVER line too);
#   none ROOM  nowhere here: its D is over the RAM-disk ceiling and
#              /bkoscratch has room for ROOM GiB of scratch now (or "no");
#   wait WHY   not now (mode overflow only): no slot of a kind it can take is
#              free, or the RAM disk has no room for it now and it has no SSD
#              slot to go to.
# From what the caller read once: MODE, RAM, DISK_OVER, CEIL; RSFREE and SSFREE
# (slots_now); RAMROOM (ram_room's, "" when cmp-run.sh can't say) and SSDROOM
# (cmp-run.sh --ssd-free's GiB, "" likewise); INLINE (1: a line whose slot is
# free may start and wait in cmp-run.sh's line for RAM-disk room it has now
# nowhere else to find: launch, and a runner with no job of ours; 0: such a
# line waits in the todo while the others are tried).  Mode overflow:
#   +img: a RAM slot only.  Over the ceiling: an SSD slot only.
#   A RAM slot free: in RAM when its D fits the RAM disk now and its D + M the
#   memory (cmp-run.sh's memory room is for both, since 2026-11-24), or
#   cmp-run.sh can't say, or even its M is short of the memory (it waits for
#   that in cmp-run.sh's line wherever its scratch is); else in a free SSD slot
#   with room for its D, where it needs M alone: a line whose D fits the RAM
#   disk but whose D + M doesn't fit the memory goes there too.
#   No RAM slot free: in a free SSD slot with room, though the RAM disk has room.
place_lines() {
    awk -v mode="$MODE" -v ram="$RAM" -v dov="$DISK_OVER" -v ceil="$CEIL" -v rs="${RSFREE:-1}" -v ss="${SSFREE:-1}" \
        -v room="${RAMROOM:-}" -v ssd="${SSDROOM:-}" -v inl="${INLINE:-1}" '
        function place(d, m, img,    over, sok, fits, memr, mems, noroom, nomem) {
            if (!(ram + 0)) return "ram"
            over = (hc && d > c[1] + 0)
            sok = (hs && ssd + 0 >= d)
            if (mode == "ram") return (!img && dov + 0 && over) ? "ssd DISK_OVER: over the RAM-disk ceiling " ceil : "ram"
            if (img && mode == "ssd") return "ram"
            if (!img && over && !sok) return "none " (hs ? ssd : "no")
            if (mode == "ssd") return over ? "ssd DISK_OVER: over the RAM-disk ceiling " ceil : sok ? "ssd scratch_mode ssd" : "ram"
            # The memory room is for D + M in the RAM disk (cmp-run.sh charges the
            # RAM disk of a job as memory too), for M alone on the SSD.
            fits = (kn && r[1] + 0 >= d); memr = (kn && r[2] + 0 >= d + m - 0.001); mems = (kn && r[2] + 0 >= m - 0.001)
            noroom = "the RAM disk has room for " r[1] " GiB now, not its " d
            nomem = "the memory has room for " r[2] " GiB now, not its D + M " (d + m)
            if (img) {
                if (!(rs + 0)) return "wait no RAM slot free (+img works only in the RAM disk)"
                return (!kn || fits || !memr || inl + 0) ? "ram" : "wait " noroom " (+img works only in the RAM disk)"
            }
            if (over) return (ss + 0) ? "ssd DISK_OVER: over the RAM-disk ceiling " ceil : "wait no SSD slot free (its D is over the RAM-disk ceiling " ceil ")"
            if (rs + 0) {
                if (!kn || (fits && memr) || !mems) return "ram"
                if (sok && ss + 0) return "ssd overflow: " (fits ? nomem : noroom)
                return (sok && !(inl + 0)) ? "wait " (fits ? nomem : noroom) ", and no SSD slot is free" : "ram"
            }
            if (!(ss + 0)) return "wait no slot free"
            return sok ? "ssd no RAM slot free" : "wait no RAM slot free, and /bkoscratch has room for " (hs ? ssd : "no") " GiB of scratch now"
        }
        BEGIN { hc = (split(ceil, c, " ") >= 1); kn = (split(room, r, " ") == 2); hs = (ssd != "") }
        NF >= 4 { print $1, place($2 + 0, $3 + 0, $4 + 0) }'
}
# One line's place (place_lines' answer), with the room read now.  RAM first:
# on /bkoscratch only a line that can't be in the RAM disk now.  PID or -PID:
# of a job already in cmp-run.sh's line (ram_room's).
place() {  # D M VARIANT [PID|-PID]
    local RAMROOM="" SSDROOM="" INLINE=1 img=0 a
    [[ $3 != img && $3 != rescue ]] || img=1
    if ((RAM)) && [[ $MODE != ram ]]; then
        SSDROOM=$("$CMP_RUN" --ssd-free 2>/dev/null) && [[ $SSDROOM =~ $NUM_RE ]] || SSDROOM=""
        [[ $MODE != overflow ]] || RAMROOM=$(ram_room "${4:-}") || RAMROOM=""
    fi
    a=$(echo "0 $1 $2 $img" | place_lines) && [[ $a == "0 "?* ]] || { echo ram; return 0; }
    echo "${a#0 }"
}
launch() {  # LINE: its job in the lowest free slot, on NEWPORT
    local line=$1 nm d="" m="" g v="" sz="" sd sm s jram=$RAM ssd="" pwhy="" res pl
    nm=${line%%[=%]*} g=${line%%[+=%]*}
    [[ $nm == *+* ]] && v=${nm#*+}
    [[ $line =~ =([0-9.]+) ]] && d=${BASH_REMATCH[1]}
    [[ $line =~ %([0-9.]+) ]] && m=${BASH_REMATCH[1]}
    if [[ -z $d || -z $m ]]; then
        { sz=$("$HERE/ram-size.sh" --host "$H" "$nm") && read -r _ sd sm _ <<<"$sz" && [[ -n ${sm:-} ]]; } ||
            { BROKE="$line: not started, ram-size.sh failed (the line is in $Q/todo.taken${QHOST:+ on $QHOST})"
              say "$BROKE; starting nothing more"; return 1; }
        d=${d:-$sd} m=${m:-$sm}
    fi
    ((RAM)) || d=0
    # Its place (place: RAM first).  A +img line over the RAM disk stays the RAM
    # disk's (ht1.sh runs it only there): cant_why gives it back.
    pl=$(place "$d" "$m" "$v")
    case $pl in
    "none "*)   # (No room for it on the SSD now: back to the others, as cant_scan leaves it.)
        CANT+=("=$line")
        give_back "$line" "not started here: its D $d is over the RAM-disk ceiling $CEIL, and /bkoscratch has room for ${pl#none } GiB of scratch now" ||
            done_row "$g${v:+-$v}" 1 "$d" "$m" "$NEWPORT" 0 -
        return 1 ;;
    "wait "*)   # (No slot for it now, though the scan left it in: back to the todo, for later or the others.)
        give_back "$line" "not started now: ${pl#wait }" ||
            done_row "$g${v:+-$v}" 1 "$d" "$m" "$NEWPORT" 0 -
        return 1 ;;
    "ssd "*) ssd=$d pwhy=${pl#ssd } d=0 jram=0 ;;
    esac
    # The backstop to cant_scan (the todo may have changed since): a line this
    # host can never run goes back to the others.
    # (Skipped here from now on, until the next look at the todo says otherwise.)
    if cant_why "$nm" "$g" "$v" "$d" "$m"; then
        if [[ $WHYNOT == "no $W/vms/"* ]]; then CANT+=("$g"); else CANT+=("=$line"); fi
        # One that stays taken gets its done row, as reap's refused one: else no host runs it and nothing says so.
        give_back "$line" "not started here: $WHYNOT" ||
            done_row "$g${v:+-$v}" 1 "$d" "$m" "$NEWPORT" 0 -
        return 1
    fi
    for ((s = 0; ; s++)); do [[ -n ${JOB[$s]:-} ]] || break; done
    GVS[$s]=$g${v:+-$v}
    # env and setsid exec in place (not a group leader): $! is cmp-run.sh's,
    # which becomes the ledger row's sudo.  The job keeps its own port's lock.
    # On /bkoscratch in a mode other than ram: its D against the SSD's room.
    res=(--reserve "$d" "$m"); [[ $MODE == ram || -z $ssd ]] || res=(--reserve-ssd "$ssd" "$m")
    ( close_locks keep
      exec env WEAR_TAG="ht1:$RUN:${GVS[$s]}" HT_RAM="$jram" HT_PORT="$NEWPORT" HT_VARIANT="$v" \
          setsid "$CMP_RUN" "${res[@]}" sudo -E "$HERE/ht1.sh" "$g" "$RUN"
    ) > "$L/$RUN-${GVS[$s]}.log" 2>&1 < /dev/null &
    JOB[$s]=$! BASEG[$s]=$g PORT_OF[$s]=$NEWPORT PLK[$s]=$NEWLK JD[$s]=$d JM[$s]=$m T0[$s]=$(date +%s) TA[$s]="" WARN[$s]="" SIG[$s]="" LINE_OF[$s]=$line JR[$s]=$jram
    say "slot $s: $line on port $NEWPORT (pid ${JOB[$s]}), ${res[*]}${sz:+ (ram-size.sh: ${sz#* })}$( ((jram < RAM)) && echo ", on /bkoscratch ($pwhy)")$([[ $MODE != overflow ]] || { ((jram)) && echo ", a RAM slot" || echo ", an SSD slot"; }), ${t} C, ${f} GB free"
}
# A taken line back on top of the todo (the queue host's --putback), with
# WHY in the log; rc 1 when it stays taken (in todo.taken).
give_back() {  # LINE WHY
    local out
    out=$( close_locks
           if [[ -z $QHOST ]]; then putback_here "$Q" "$1" "$H"; else
               timeout 90 ssh -n -o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=10 \
                   -o ServerAliveCountMax=3 -o ControlMaster=no -o ControlPath=none "m@$QHOST" \
                   "$(printf '%q ' "$HERE/ht1-queue.sh" --putback "$Q" "$1" "$H")"
           fi )
    if [[ $out == @BACK ]]; then say "$1: $2; back on top of the todo, for the other hosts"; return 0; fi
    say "$1: $2; it couldn't go back to the todo (${out:-no answer}): it is in $Q/todo.taken${QHOST:+ on $QHOST}"
    return 1
}
done_row() {  # GV RC D M PORT WAIT RUN: a row of queue/RUN/done (its header first)
    [[ -s $Q/done ]] || printf 'end_utc\thost\tgv\trc\td_gib\tm_gib\tport\twait_s\trun_s\n' >> "$Q/done"
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$(date -u +%FT%TZ)" "$H" "$@" >> "$Q/done"
}
reap() {  # a job whose PID is gone: its exit status to done, its port freed
    local s rc end w r fd refused back
    for s in "${!JOB[@]}"; do
        [[ -e /proc/${JOB[$s]} ]] && continue
        wait "${JOB[$s]}"; rc=$? refused=0
        end=$(date +%s)
        if [[ -n ${TA[$s]} ]]; then w=$(( ${TA[$s]} - ${T0[$s]} )) r=$(( end - ${TA[$s]} )); else w=$(( end - ${T0[$s]} )) r=-; fi
        fd=${PLK[$s]}; exec {fd}>&-
        # Two that are no job that ran, nor a failure: back to the todo, with a
        # done row only when it stays taken.  One move_waiting took out of the
        # line, to be started again on the SSD; and one whose --reserve
        # cmp-run.sh refused as one that can never fit here (the ceiling moved
        # since cant_why), never again here.
        back=""
        if [[ ${SIG[$s]:-} == moved ]]; then back="slot $s: left cmp-run.sh's line to work on the SSD (not a failure)"
        elif ((rc == 1)) && [[ -z ${TA[$s]} ]] && grep -qE -- '^--reserve(-ssd)? .* can never fit here' "$L/$RUN-${GVS[$s]}.log" 2>/dev/null; then
            REFUSED+=("=${LINE_OF[$s]}")
            back="slot $s: cmp-run.sh refused --reserve ${JD[$s]} ${JM[$s]} here (can never fit; not a failure)"
        fi
        if [[ -n $back ]]; then
            if give_back "${LINE_OF[$s]}" "$back"; then
                unset "JOB[$s]" "GVS[$s]" "BASEG[$s]" "PORT_OF[$s]" "PLK[$s]" "JD[$s]" "JM[$s]" "T0[$s]" "TA[$s]" "WARN[$s]" "SIG[$s]" "LINE_OF[$s]" "JR[$s]"
                newbig=1; continue
            fi
            refused=1   # (done's row, below; never a quick failure)
        fi
        done_row "${GVS[$s]}" "$rc" "${JD[$s]}" "${JM[$s]}" "${PORT_OF[$s]}" "$w" "$r"
        say "slot $s: ${GVS[$s]} done, exit $rc (waited $w s, ran $r s)"
        if ((refused)); then :   # a refused --reserve, or a moved job: no change to the quick failures
        elif ((rc && end - ${T0[$s]} < 60)); then QUICK+=" ${GVS[$s]} (exit $rc)"; ((++NQUICK)); else QUICK="" NQUICK=0; fi
        if ((NQUICK >= 3)) && [[ -z $BROKE ]]; then
            BROKE="$NQUICK jobs in a row failed within 60 s:$QUICK (see $L/$RUN-GV.log)"; say "$BROKE; starting nothing more"
        fi
        unset "JOB[$s]" "GVS[$s]" "BASEG[$s]" "PORT_OF[$s]" "PLK[$s]" "JD[$s]" "JM[$s]" "T0[$s]" "TA[$s]" "WARN[$s]" "SIG[$s]" "LINE_OF[$s]" "JR[$s]"
        newbig=1
    done
}
admitted() {  # a job whose PID has a ledger row has its room; one still in line is shown every 30 min
    local s now l
    now=$(date +%s)
    for s in "${!JOB[@]}"; do
        if [[ -n ${TA[$s]} ]]; then continue
        elif in_ledger "${JOB[$s]}"; then
            TA[$s]=$now; say "slot $s: ${GVS[$s]} has its room, after $(( now - ${T0[$s]} )) s"
        elif (( now - ${WARN[$s]:-${T0[$s]}} >= 1800 )); then
            WARN[$s]=$now
            say "slot $s: ${GVS[$s]} has waited $(( (now - ${T0[$s]}) / 60 )) min for --reserve ${JD[$s]} ${JM[$s]}; the ledger, its line and /mnt/bko-ram:"
            while IFS= read -r l; do say "  ledger: $l"; done < /mnt/bko-ram/.reserve
            while IFS= read -r l; do say "  line: $l"; done < /mnt/bko-ram/.reserve.wait
            say "  $(df -h /mnt/bko-ram | tail -1)"
        fi
    done 2>/dev/null
}
# A job of ours that has waited LINEWAIT_MIN for the RAM disk leaves cmp-run.sh's
# line for the SSD when place says so now (the header); reap then gives its
# line back.  Asked twice, its own RAM slot counted as free: at its place in
# line (its own row there is no reason to find no room), and as launch will ask
# once it has left, with those now behind it before it, or it could lose its
# turn and only join the line again.  A +img line's place is never the SSD.
move_waiting() {
    local s nm v="" who pl RSFREE SSFREE IDLE
    [[ $MODE == overflow ]] && s=$(in_line) && [[ -z ${SIG[$s]} ]] && ((${JR[$s]:-$RAM})) || return 0
    (($(date +%s) - ${T0[$s]} >= LINEWAIT_MIN * 60 && SECONDS - LOOKED >= 60)) || return 0
    LOOKED=$SECONDS
    (($(freegb) >= MINFREE_GB)) || return 0   # (nothing starts now: run_loop)
    nm=${LINE_OF[$s]%%[=%]*}; [[ $nm == *+* ]] && v=${nm#*+}
    slots_now; RSFREE=1
    for who in "${JOB[$s]}" "-${JOB[$s]}"; do
        pl=$(place "${JD[$s]}" "${JM[$s]}" "$v" "$who"); [[ $pl == "ssd "* ]] || return 0
    done
    unline "$s" "moved to the SSD after $((($(date +%s) - ${T0[$s]}) / 60)) min in line for --reserve ${JD[$s]} ${JM[$s]} (${pl#ssd })" || return 0
    SIG[$s]=moved
}
# Abort, once per job: one still in line just leaves it (unline); a
# running one gets SIGTERM to its driver (R/.ht/pid) and the driver's
# children, so that its foreground command returns and its trap keeps the
# state, and to its QEMU.  Not to iolog.sh, cmp-run.sh or the sudos: they
# pass TERM on, and the driver gets one only.
abort_jobs() {
    local s d r pids
    for s in "${!JOB[@]}"; do
        [[ -z ${SIG[$s]} ]] || continue
        r=$(rdir "${GVS[$s]}" "${JR[$s]:-$RAM}")
        if [[ -z ${TA[$s]} ]] && ! in_ledger "${JOB[$s]}"; then
            unline "$s" abort
        elif d=$(cat "$r/.ht/pid" 2>/dev/null) && alive "$d"; then
            mapfile -t pids < <(tree "$d"; qemu_of "$r" "${PORT_OF[$s]:-}")
            sudo -n kill -TERM "${pids[@]}" 2>/dev/null
            SIG[$s]=term; say "abort: SIGTERM to slot $s's ${GVS[$s]} (driver pid $d and ${#pids[@]} processes)"
        fi   # else its driver hasn't begun yet, or is ending: next time
    done
}

# A runner with no job of ours and a reason to start none now (under
# MINFREE_GB, max 0, hot, no slot, no port) never pops, so no pop's @EMPTY
# ever ended it: copland, 77-79 GB free under MINFREE_GB 80, hung three t2
# HoltTest2 runs on 2026-11-27.  So it reads the todo itself, never taking a
# line, and ends as a pop would: rc 0 on a todo with no good line, or with
# only lines this host never runs (skip, CANT and REFUSED, as the pop skips
# them) and no HoltTest run here, as on a pop's @SKIPPED (DONEWHY says so);
# rc 1 while a line is left for it, or when the todo can't be read (a read
# that works clears POPFAILS: the queue host answers, so a pop that failed
# before a wait here and one after it are not 10 minutes of failure).  One read
# of the todo (cant_scan takes its text), at most once a minute (run_loop's
# IDLE_AT): with QHOST, six idle hosts made 48 ssh calls a minute to it before.
idle_done() {
    local text l s nm g c
    local -a lines=()
    DONEWHY=""
    text=$(close_locks; todo_text) && [[ $text == END || $text == *$'\n'END ]] || return 1
    POPFAILS=0   # (the queue host reads: pops that failed before this don't count toward its end)
    while IFS= read -r l; do
        s=${l%%#*}; s=${s#"${s%%[![:space:]]*}"}; s=${s%"${s##*[![:space:]]}"}
        [[ $s =~ $LINE_RE ]] && lines+=("$s")
    done <<<"${text%END}"
    ((${#lines[@]})) || return 0
    cant_scan "$text"   # (CANT as of now: no scan runs while it waits)
    for s in "${lines[@]}"; do
        nm=${s%%[=%]*} g=${s%%[+=%]*}
        for c in "${skip[@]}" "${CANT[@]}" "${REFUSED[@]}"; do
            [[ $c == "$s" || $c == "=$s" || $c == "$nm" || $c == "$g" ]] && continue 2
        done
        return 1
    done
    [[ -z $(host_runs) ]] || return 1
    DONEWHY=": what is left is for other hosts"
}

# The runner's loop (a function: the tests run it with stubs).
run_loop() {
while :; do
    reap
    if ((newbig)); then   # a run's peaks can change who is big
        newbig=0
        b=$(bignames) && [[ $b != "$BIGNAMES" ]] && { BIGNAMES=$b; say "big now: ${b//,/ }"; }
    fi
    admitted
    sweep
    # queue/RUN/max-HOST (on this host), if present, overrides MAXJOBS.
    if [[ -s $Q/max-$H ]]; then m=$(tr -dc 0-9 < "$Q/max-$H"); [[ -z $m ]] || MAX=$((10#$m)); fi
    t=$(temp)
    # The binaries every job takes once admitted: checked every loop, and a
    # job of ours still in line leaves it when they change.
    if ((changed == 0)); then
        sum=$(binsum)
        if [[ $sum != "$BINSUM" ]]; then
            changed=1; say "the binaries changed during the run ($binfile: sha256 ${BINSUM:0:12}, now ${sum:0:12}); restart the queue to continue"
        fi
    fi
    if ((changed)); then for s in "${!JOB[@]}"; do [[ -n ${TA[$s]} || -n ${SIG[$s]} ]] || unline "$s" "the binaries changed"; done; fi
    if [[ -e $Q/abort ]]; then
        if ((paused)); then hold CONT; paused=0; say "resumed at ${t} C, for the abort"; fi
        abort_jobs
    elif (( paused == 0 && t >= 95 && ${#JOB[@]} > 0 )); then
        hold STOP; paused=1; say "paused at ${t} C"
    elif (( paused == 1 && t < 85 )); then
        hold CONT; paused=0; say "resumed at ${t} C"
    fi
    # (Only while this runner starts jobs: a line put back then would not be started again.)
    if ((${#JOB[@]} && MAX && !paused && !changed && t < 90)) && [[ -z $BROKE && ! -e $Q/abort && ! -e $Q/stop ]]; then move_waiting; fi
    if ((paused)); then waiting paused ""
    elif [[ -e $Q/abort ]]; then waiting abort "abort: ending ${#JOB[@]} jobs, starting none"
    elif [[ -e $Q/stop ]]; then waiting stop "stop: starting nothing more$(stop_why), ${#JOB[@]} running"
    elif ((changed)); then waiting changed ""
    elif [[ -n $BROKE ]]; then waiting broke ""
    elif ((MAX == 0)); then waiting max "max 0 ($Q/max-$H)"
    elif ((${#JOB[@]} >= MAX)); then waiting full ""
    elif slots_now; ((RSFREE + SSFREE == 0)); then waiting slots ""
    elif ((t >= 90)); then waiting hot "hot, ${t} C"
    elif f=$(freegb); ((f < MINFREE_GB)); then waiting space "${f} GB free on $L, under MINFREE_GB $MINFREE_GB"
    elif ws=$(in_line); then waiting line "slot $ws's ${GVS[$ws]} waits for its room in cmp-run.sh's line"
    elif ! free_port; then waiting port "no free port in $BASE-$((BASE + 89))"
    else
        hr=$(host_runs); nb=$(nobig "$hr")
        [[ $MODE != overflow ]] || nb=0   # (the slots and the fit now stand in for the big ones' turns)
        cant_scan   # (the LRU cache, the ceiling, the slots and the room change: every time)
        if [[ $CANTWHY != "$CANTSAID" ]]; then
            CANTSAID=$CANTWHY; [[ -z $CANTWHY ]] || say "left for other hosts, never run here: ${CANTWHY%; }"
        fi
        out=$(pop "$nb" "$hr"); rc=$?
        if ((rc == 0)) || ((${#JOB[@]})); then POPFAILS=0
        else ((POPFAILS++ > 0)) || POPFAIL_T0=$SECONDS; fi
        if ((rc == 0)) && [[ $out =~ $LINE_RE ]]; then
            launch "$out" || exec {NEWLK}>&-
            WHY=""
        else
            exec {NEWLK}>&-
            if ((rc == 0)) && [[ $out == @EMPTY || $out == @SKIPPED ]]; then
                if ((${#JOB[@]} == 0)) && [[ $out == @EMPTY || -z $hr ]]; then
                    say "queue done$([[ $out == @SKIPPED ]] && echo ": what is left is for other hosts")"; break
                fi
                if [[ $out == @EMPTY ]]; then waiting empty "queue empty, ${#JOB[@]} running"
                else waiting skipped "only lines this host can't start now are left (big ones, or guests running here, or ones with no slot or no room here now, or ones for other hosts); ${#JOB[@]} running"; fi
            else
                waiting pop "pop failed (rc $rc${out:+: ${out//$'\n'/ | }})${QHOST:+; a line taken but not run is in $Q/todo.taken on $QHOST}"
            fi
        fi
    fi
    if ((${#JOB[@]} == 0)); then
        # Paused with no job of ours (its last one ended while hot): nothing is held, and
        # paused would keep it from ever popping or ending.  Hot, it waits as "hot" from now on.
        if ((paused)); then paused=0; say "resumed: no job of ours is left to hold (${t} C)"; fi
        case $WHY in max|slots|hot|space|port|paused)   # (it never pops now: idle_done, once a minute)
            if [[ -z $IDLE_AT ]] || ((SECONDS - IDLE_AT >= 60)); then
                IDLE_AT=$SECONDS
                if idle_done; then say "queue done$DONEWHY (seen while waiting: $WHY)"; break; fi
            fi ;;
        esac
        if [[ -e $Q/abort ]]; then say aborted; break
        elif [[ $WHY == pop ]] && ((POPFAILS > 1 && SECONDS - POPFAIL_T0 >= ${POPFAIL_S:-600})); then
            say "stopped: the queue host can't be read (pop failed $POPFAILS times)"; break
        elif [[ -e $Q/stop ]]; then say "stopped$(stop_why)"; break
        elif ((changed)); then say "stopped: the binaries changed"; break
        elif [[ -n $BROKE ]]; then say "stopped: $BROKE"; break; fi
    fi
    sleep 15
done
}
run_loop
exit 0
