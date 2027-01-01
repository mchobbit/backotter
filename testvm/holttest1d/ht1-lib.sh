#!/usr/bin/env bash
# HoltTest1's write path, sourced by ht1.sh, ht1-bsd.sh and ht1-offline.sh
# (README: "Where a run works, and what it keeps"):
#   - R is where a run works: HT_WORK/RUN/GV in the RAM disk while the run
#     holds a cmp-run.sh --reserve of at least 1 GiB, else K itself.  TMPDIR
#     is R/tmp, so QEMU's -snapshot files are R's too.
#   - K, HT_RECORDS/RUN/GV, is where it ends up.  A pass that ran verify keeps
#     its records only (report.txt, logs/, dumps/, HT_ZIP compressed); any
#     other run keeps everything.  An earlier K is renamed K.1, K.2, ...
#   - A run holds a lock on RUN/GV for its life.  It refuses before any phase
#     (exit 2, nothing left behind), samples R's peaks (logs/phases.tsv,
#     HT_RECORDS/peaks.tsv) and stops a run in RAM that outgrows or outlives
#     its reservation, records the binaries (logs/manifest.txt), and gives a
#     rerun from a later phase a failure's state back from K.
#   - A stage that makes no progress for HT_STALL_MIN minutes (none of R's
#     files changes, no QEMU of the run writes, its own tools use no CPU) is
#     stopped: a FAIL that names the stage, everything kept ("The
#     no-progress watchdog", above ht_stall_sec).
#
# The driver sets G RUN GV VARIANT PHASES PORT W HERE T, fails=0, say ok bad,
# imgs and HOLT (ht_holt_pick PLAT; and PLAT, ht1-bsd.sh) before ht_paths,
# and HT_BULK (globs in R a pass deletes) and HT_ZIP (files in R a pass
# compresses) before ht_begin.
# It may define ht_release (its own mounts), which ht_end calls before the
# lib releases the rest, and harness (bad, for a FAIL that is the harness's),
# which ht_harness calls.  The calls, in order: ht_paths; the driver's own
# refusals; ht_require; ht_seed PATTERN...; ht_begin; ht_rustic_take PLAT; the
# header say; ht_manifest [FILE...]; for each phase ht_phase_start P, phase_P,
# ht_phase_end P; ht_summary; the RESULT say and the exit.  The lib sets R, K,
# RESERVED, HT_MODE (ram or disk), RUSTIC (R's checked rustic-bko) and
# HT_RUSTIC_REC; the driver may call ht_note TEXT (the report's note: line)
# and ht_qemus R (the PIDs of the run's own QEMU: those with a file in R
# that the run started, ht_own).  A VM the driver starts after ht_begin gets
# {HT_FD1}>&- {HT_FD2}>&- (ht_begin's copies of the driver's stdout and
# stderr) if it can outlive the run.
#
# A run's own processes are the ones it started (ht_own): their environment
# holds the TMPDIR=R/tmp that ht_begin exports, which vm-run, vm-mount, and
# the QEMU and qemu-nbd they start keep; a QEMU also when it forwards the
# run's port.  On /bkoscratch (R is K) the run signals, unmounts and
# detaches only those (and the driver's own mounts, its ht_release): what
# someone else started on K's files is left alone.  An earlier attempt's VM
# still up on K's files has K's TMPDIR too: a run from source refuses until
# it is stopped (ht_require), a rerun in K takes it over.  In RAM, R is the
# run's alone, so whatever still holds it at the end goes too, but for the
# qemu-nbd of a vm-mount someone else made of R's files: that vm-mount
# stays up, and the run says R is still held (ht_free).
#
# Env: HT_RAM (unset: RAM when reserved, else /bkoscratch with a note; 1: RAM
# or refuse; 0: /bkoscratch), HT_CLEAN (0: leave R as it is), HT_RESERVE_PID
# (the ledger PID of a reservation that outlives the run, read instead of the
# ancestors'), HT_KEEP, HT_RUSTIC, HT_ROUND, HT_BKO_BIN, HT_FAIL_AT (a test
# hook: a FAIL after that phase), HT_OVERLAP (0: the parts of a phase that can
# run at once run in turn: ht_overlap), HT_STALL_MIN (minutes of no progress that
# stop a stage; 0: never; unset: ht_stall_sec's defaults; a run's Test2 row
# with it set doesn't count); tests only: HT_WORK, HT_RECORDS, HT_LIMIT_KIB
# (the use past which a run in RAM is stopped), HT_FREE_KIB (the RAM disk's
# free KiB, as the sampler sees it), HT_STALL_SEC, HT_STALL_TICK and
# HT_STALL_CPU (the watchdog's limit and check interval in seconds, and its
# CPU threshold in CPU seconds), the last five refused with the default
# HT_WORK.  Numbers have no leading zero.
# Exit codes: 0 PASS; 1 FAIL, ended early, stopped over its reservation or
# for making no progress;
# 2 refused before any phase, R removed; 129, 130, 143 ended by HUP, INT, TERM.
#
# Test2's ledger (README "Where a run works, and what it keeps"): ht_end
# runs this copy's testvm/test2/t2-host (T/test2/t2-host) for the run's row
# once K is in place, and for a refusal after ht_begin: best effort, at most
# 30 s, nothing written into R or K, at most one note: line on the driver's
# stderr; the exit code, what is kept and the move are the same with it or
# without it.  T2_HOST_ROOT, T2_CELLS and T2_RUN reach it from the
# environment (HoltTest2's queue sets them; without them the row is a
# HoltTest1 run's, rule test1).  HT_CLEAN=0 and RUN debug get no row.
#
# R/.ht is the lib's: pid (the driver), k (K), seeding (a seed not finished),
# moved (R is in K), held (left on purpose: the reservation PID that holds it),
# summed, overrun and lowfree (ht_summary's and the sampler's; a dead run's go
# when a rerun takes R); stage (the stage the run is in, for the watchdog),
# progress (its last look at R) and stalled (why it stopped the run).
#
#   ht1-lib.sh --sweep [HT_WORK]   (root; ht1-queue.sh runs it) moves each run
#       in HT_WORK that the lib made and that died (its lock free, its .ht/pid
#       dead) to K, records only, and deletes it from the RAM disk.  Anything
#       without R/.ht, ht1-debug.sh's debug/ and debug-state/ stay.  HT_WORK
#       and HT_RECORDS go as a pair: the defaults, or /mnt/bko-ram/NAME and
#       /bkoscratch/NAME.  A run from source in RAM sweeps such an R of its
#       own RUN/GV first (ht_require).

HT_WORK_DEFAULT=/mnt/bko-ram/holttest1d
HT_WORK=${HT_WORK:-$HT_WORK_DEFAULT}              # where a run in RAM works (tests override)
HT_RECORDS=${HT_RECORDS:-/bkoscratch/holttest1d}  # where every run ends up (tests override)
HT_LEDGER=/mnt/bko-ram/.reserve                   # cmp-run.sh's ledger: PID DISK MEM SCOPE WHAT... (its "Ledger rows")
HT_LOCKS=/run/lock/bko-ht1                        # run locks: on neither disk, gone at a reboot
HT_LIB=$(realpath "${BASH_SOURCE[0]}")
HT_NAME='^[A-Za-z0-9][A-Za-z0-9._-]*$'            # RUN and GV: plain names (R and K are deleted and moved)
HT_UINT='^(0|[1-9][0-9]*)$'                       # a number as the env gives it: no leading zero (bash reads 08 as octal)
HT_STARTED=0 HT_MADE_R=0 HT_SUMMED=0 HT_SAMPLER="" HT_LOCKER="" HT_BESIDE="" HT_SIG="" HT_NOTE="" HT_SEEDED="" HT_ROTATED="" HT_SEED_NEW=0
HT_FD1="" HT_FD2=""
HT_WHERE=""   # the phase the run is in or after, for ht_end's FAIL line
HT_PHASE=""   # the phase the run is in, for ht_stage
HT_RAN=0      # how many of PHASES have ended, for ht_summary
HT_PEAK=0 HT_PEAK_ANON=- HT_CG="" HT_T0=0 HT_P0=0 HT_PLAT=linux HT_RESERVE_ROW=""
HT_RUSTIC_REC="" HT_RUSTIC_SRC="" HT_RUSTIC_SHA="" HT_MODE="" RESERVED=0
HT_BULK=() HT_ZIP=()

ht_die()  { echo "${0##*/}: $*" >&2; exit 2; }
ht_note() { HT_NOTE+="${HT_NOTE:+; }$*"; }
ht_gib()  { awk -v k="$1" 'BEGIN { printf "%.1f", k / 1048576 }'; }   # KiB -> GiB
ht_ge()   { awk -v a="$1" -v b="$2" 'BEGIN { exit !(a + 0 >= b + 0) }'; }   # A >= B (GiB figures: 2.5 too)
ht_lockfile() { echo "$HT_LOCKS/$(tr / % <<<"$1").lock"; }   # K -> its run lock
ht_kept() { local m=""; read -r m 2>/dev/null <"$1/logs/kept.txt"; echo "${m%%:*}"; }   # DIR -> pass, fail, ...
# fsmeta.py's record NAME (src, dst) in R.  Since 2026-11-30 (BackShot2 RAM cut
# A) the drivers write it zstd-compressed, NAME-meta.json.zst (kinoite44's
# 1.40 GB record is 0.056 GB, microos's 87 MB 8.2 MB); fsmeta.py compare and judge.py
# read either form by its magic.  ht_meta NAME: the one to read, the .zst, or
# the plain NAME-meta.json of a state from before (a rerun's from an older K, a
# prepared source's).  ht_meta_new NAME: the one to write, the .zst, with a
# plain one of an older state removed (it would be the stale record).
ht_meta() { local f=$R/$1-meta.json; if [[ -f $f && ! -f $f.zst ]]; then echo "$f"; else echo "$f.zst"; fi; }
ht_meta_new() { rm -f "$R/$1-meta.json"; echo "$R/$1-meta.json.zst"; }
# SSH_CTO: the drivers' sshk (and ht1-bsd.sh's shk) ConnectTimeout, which
# covers the TCP connect, the banner and the key exchange.  5 s was too short
# for a rescuer's sshd busy just after a big write (copland 2026-11-19,
# hardenedbsd15-zfs: the source's listing, the first ssh after the 587M
# backup, closed preauth 5 s in; choubox's db2512e and c541185 the same).
# A poll for a guest that may not be up yet keeps its own short timeout
# (vm_wait's TMO=8), so it costs no more.
SSH_CTO=30
# ht_status_read FILE CMD...: CMD, the drivers' sshk of `bko-holt load
# --only status` (which only reads), into FILE.  sshk gives the rescuer's
# sshd SSH_CTO seconds to answer (it was 5), and on a loaded host a slow one answers nothing
# at all (choubox 2026-11-18, freebsd14: an empty
# rebuild-status-after-boot.txt read as a FAIL of the boot stage), so a read
# that got no answer -- ssh's 255, timeout's 124, or no output at all -- is
# tried again a few times, with a note on stderr.  Anything bko-holt printed
# is its answer and is judged as it is.  1: still no answer, the harness's
# problem, not the load's.
ht_status_read() {
    local file=$1 i rc; shift
    for i in 1 2 3; do
        [[ $i == 1 ]] || { echo "${0##*/}: no answer reading ${file##*/} (exit $rc), try $i of 3" >&2; sleep 3; }
        "$@" > "$file" 2>&1; rc=$?
        [[ $rc != 255 && $rc != 124 && -s $file ]] && return 0
    done
    return 1
}
# ht_status_closed FILE: whether FILE, `load --only status` after close, has format "not made
# yet" only for what is in containers that close has closed: each device and each ZFS dataset
# that format's row names must be one that assemble's row misses, or in a pool it misses.
# Status can't look into a closed LUKS or GELI container, an array, a volume group or an
# exported pool (next_stage in holt/src/load/status.rs), so there format's row says nothing of
# what load made.  A file system outside them that is missing still counts.
ht_status_closed() {
    python3 -I -c '
import re, sys
t = open(sys.argv[1]).read()
def row(name, what):
    m = re.search(r"^%s .*\(%s: (.*)\)[ \t]*$" % (name, what), t, re.M)
    return m.group(1).split(", ") if m else []
missing = row("assemble", "missing")
def closed(x):
    node = re.sub(r" \([^()]*\)$", "", x)
    return node in missing if node.startswith("/") else "pool " + node.split("/")[0] in missing
made = row("format", "not made yet")
sys.exit(not (made and all(map(closed, made))))' "$1"
}
# ht_load_stages FILE CMD...: the stages to run, on one line: CMD is load with
# `--only plan`, its output kept in FILE.  Only a plan with btrfs snapshots to
# make after boot has the stage snapshots, and an older bko-holt's never.
# Exit 1 when the plan can't be read.
ht_load_stages() {
    local file=$1 late=; shift
    ht_status_read "$file" "$@" || return 1
    ! grep -q '^# ---- snapshots ----$' "$file" || late=" snapshots"
    echo "partition assemble format mount restore boot$late close"
}
# ht_load_try OUT ERR CMD...: CMD, the drivers' sshk of a load stage, its
# remote command begun with `echo $HT_STARTED;`, its stdout (that line
# taken off) into OUT, its stderr into ERR; CMD's exit.  The slow sshd
# ht_status_read waits out can drop the stage's own ssh as well: choubox
# 2026-11-19, freebsd14, the restore's connection closed preauth 5 seconds
# in, ssh's 255 with nothing on either stream and nothing restored, a FAIL
# of the restore and of everything verified after it.  The same on choubox
# that morning, freebsd15-mirror, the refuse-decoy stage: 255, both streams
# empty, ended 5.04 seconds after it began: sshk's ConnectTimeout, which
# bounds what comes before the login (QEMU's forward takes the connect at
# once), so the rescuer's sshd was slow before any login -- not UseDNS's
# lookup, which comes during it and would hang, not end at 5 s.  (The
# rescuer's overlay, its auth.log in it, went at the rebuild's end;
# ht1-bsd.sh keeps that log of a failed rebuild now, logs/rebuild-auth.log.)
# An ssh that exits 255 before the remote shell said HT_STARTED never ran
# the stage, so it is tried again a few times, with a note on stderr.  Once
# the line is there the stage ran, and its exit (255 too: the connection
# lost mid-stage) is judged as it is.  Each 255 also leaves a line in ERR:
# which of the two, and how many seconds in (the driver's ConnectTimeout:
# sshd never got as far as the login; 45 or so: ssh's ServerAlive gave up
# on a guest gone quiet; 0: sshd closed at once), so a FAIL's text tells an
# ssh that never got in from bko-holt cut off.  While it runs, the
# watchdog's stage is "load NAME" (OUT's name: rebuild-NAME.out), the
# phase's again after it.
HT_STARTED=HT1-LOAD-STARTED
ht_load_try() {
    local out=$1 err=$2 i rc t0 notes=() st=${1##*/}; shift 2
    st=${st%.out}; ht_stage "load ${st#rebuild-}"
    for i in 1 2 3; do
        [[ $i == 1 ]] || { echo "${0##*/}: no answer starting ${out##*/} (exit $rc), try $i of 3" >&2; sleep 3; }
        t0=$SECONDS
        "$@" > "$out.raw" 2> "$err"; rc=$?
        if [[ $(head -n 1 "$out.raw") == "$HT_STARTED" ]]; then
            tail -n +2 "$out.raw" > "$out"; rm -f "$out.raw"
            [[ $rc != 255 ]] || notes+=("ht1: ssh exit 255 $((SECONDS - t0)) s in, after the stage started: the connection was lost, bko-holt's own exit unknown")
            ((${#notes[@]} == 0)) || printf '%s\n' "${notes[@]}" >> "$err"
            ht_stage "$HT_PHASE"
            return $rc
        fi
        [[ $rc == 255 ]] || break
        notes+=("ht1: try $i of 3: ssh exit 255 $((SECONDS - t0)) s in, before the stage started: no answer from the guest's sshd, bko-holt never ran")
    done
    mv -f "$out.raw" "$out"
    ((${#notes[@]} == 0)) || printf '%s\n' "${notes[@]}" >> "$err"
    ht_stage "$HT_PHASE"
    return $rc
}
# ht_stage NAME [FILE...]: the stage the watchdog names (R/.ht/stage: NAME,
# the phase, then the FILEs); a new one is progress, and so is a change of
# a FILE (outside R: ht1-bsd.sh's one-time rescuer's .part, that its prep's
# QEMU writes).  A stage "wait ..." is never stopped (ht_stall_sec).
# Nothing outside a run's R (ht_load_try's own self-test).
ht_stage() {
    [[ -n ${R:-} && -d $R/.ht ]] && printf '%s\n' "${1:-start}" "$HT_PHASE" "${@:2}" >"$R/.ht/stage"
    return 0
}
# R is this driver's, for K: a dead run's markers of its attempt go (seeding
# is ht_seed's, and held stays: the sweep and the queue read its PID).
ht_mark() { mkdir -p "$R/.ht" && rm -f "$R/.ht/summed" "$R/.ht/overrun" "$R/.ht/lowfree" "$R/.ht/moved" "$R/.ht/stalled" "$R/.ht/stage" "$R/.ht/progress" && echo $$ >"$R/.ht/pid" && echo "$K" >"$R/.ht/k"; }

# The cmp-run.sh --reserve row the run holds, as "PID DISK": HT_RESERVE_PID's,
# else the nearest ancestor's.  cmp-run.sh's reserving PID execs sudo (the
# exec that ends its --reserve), so the driver runs under it; sudo's use_pty
# monitor is one more step on the way.  A row counts only while its PID lives
# (rows outlive their holders until cmp-run.sh prunes them).  Read, never
# locked.
ht_reserve_row() {
    local p=${HT_RESERVE_PID:-$$} d i
    for ((i = 0; i < 64; i++)); do
        [[ $p =~ ^[0-9]+$ ]] && ((p > 1)) || return 0
        d=$(awk -v p="$p" '$1 == p { print $2; exit }' "$HT_LEDGER" 2>/dev/null)
        if [[ -n $d && -d /proc/$p ]]; then echo "$p $d"; return 0; fi
        [[ -z ${HT_RESERVE_PID:-} ]] || return 0
        p=$(ps -o ppid= -p "$p" 2>/dev/null | tr -d ' ')
    done
}
ht_reserved_gib() {  # the DISK GiB of that row, else 0
    local r; r=$(ht_reserve_row)
    if [[ -n $r ]]; then echo "${r#* }"; else echo 0; fi
}
ht_reserved_mem() {  # the MEM of that row in KiB, else nothing
    local r; r=$(ht_reserve_row)
    [[ -z $r ]] || awk -v p="${r%% *}" '$1 == p { printf "%d", $3 * 1048576; exit }' "$HT_LEDGER" 2>/dev/null
}

# R, K, RESERVED and the mode; nothing is made yet.  Refused here too: a PORT
# that isn't one (it goes into pgrep patterns), and ht1-debug.sh's RUNs:
# debug, a run it keeps in the RAM disk under its own reservation, and
# debug-state, its build and reservation.
ht_paths() {
    local p row
    # (Today an unknown phase passes: its "command not found" counts no FAIL.)
    for p in "${PHASES[@]}"; do
        case $p in source|backup|rebuild|verify) ;; *) ht_die "no phase $p (source backup rebuild verify)" ;; esac
    done
    for p in "$RUN" "$GV"; do
        [[ $p =~ $HT_NAME ]] || ht_die "'$p': RUN and the guest's name must be plain names ([A-Za-z0-9._-])"
    done
    [[ ${PORT:-} =~ ^[1-9][0-9]{3,4}$ ]] && ((PORT >= 1024 && PORT <= 65535)) || ht_die "HT_PORT=${PORT:-}: a port, 1024-65535"
    case $RUN in
        debug-state) ht_die "RUN debug-state is ht1-debug.sh's own state: take another RUN" ;;
        debug) [[ ${HT_CLEAN:-1} == 0 && -n ${HT_RESERVE_PID:-} ]] ||
            ht_die "RUN debug is ht1-debug.sh's (with HT_CLEAN=0 and HT_RESERVE_PID): take another RUN" ;;
    esac
    # (Numbers without a leading zero: $((08)) is an error, and 010 is 8.)
    for p in HT_LIMIT_KIB HT_FREE_KIB; do
        [[ -z ${!p:-} ]] || [[ ${!p} =~ $HT_UINT && $HT_WORK != "$HT_WORK_DEFAULT" ]] ||
            ht_die "$p=${!p}: a number of KiB, for tests (with their own HT_WORK) only"
    done
    for p in HT_STALL_SEC HT_STALL_TICK HT_STALL_CPU; do
        [[ -z ${!p:-} ]] || [[ ${!p} =~ $HT_UINT && $HT_WORK != "$HT_WORK_DEFAULT" ]] ||
            ht_die "$p=${!p}: a number of seconds, for tests (with their own HT_WORK) only"
    done
    [[ -z ${HT_STALL_MIN:-} || $HT_STALL_MIN =~ $HT_UINT ]] ||
        ht_die "HT_STALL_MIN=$HT_STALL_MIN: whole minutes of no progress that stop a stage (0: never; no leading zero)"
    K=$HT_RECORDS/$RUN/$GV
    row=$(ht_reserve_row); HT_RESERVE_ROW=${row%% *} RESERVED=${row#* }; RESERVED=${RESERVED:-0}
    case ${HT_RAM:-} in
        1) HT_MODE=ram ;;
        0) HT_MODE=disk ;;
        "") if mountpoint -q /mnt/bko-ram && ht_ge "$RESERVED" 1; then
                HT_MODE=ram
            else
                HT_MODE=disk
                ht_note "no reservation of the RAM disk (cmp-run.sh --reserve D M): working on /bkoscratch, as HT_RAM=0"
            fi ;;
        *) ht_die "HT_RAM=$HT_RAM: 1 (in RAM), 0 (on /bkoscratch) or unset (in RAM when reserved)" ;;
    esac
    if [[ $HT_MODE == ram ]]; then R=$HT_WORK/$RUN/$GV; else R=$K; fi
}

# The run lock on RUN/GV (K's), held by a watcher of the driver: the driver's
# children (QEMU, setsid'd helpers) don't inherit it, so it frees itself when
# the driver dies, however it dies.  ht_end frees it last.
ht_lock() {
    local lk f; f=$(ht_lockfile "$K")
    mkdir -p "$HT_LOCKS" && exec {lk}>>"$f" || ht_die "can't open the run lock $f"
    if ! flock -n "$lk"; then exec {lk}>&-; ht_die "$RUN/$GV is in use (another run holds $f)"; fi
    ht_lockwatch "$lk" </dev/null >/dev/null 2>&1 &
    HT_LOCKER=$!
    exec {lk}>&-
    trap 'ht_unlock' EXIT
}
ht_lockwatch() {  # FD: holds it while the driver lives; only ht_unlock's KILL ends it sooner
    local fd=$1
    trap '' TERM INT HUP
    cd / || :   # (holds nothing of R's or K's: ht_free leaves it be)
    while kill -0 $$ 2>/dev/null; do sleep 1 {fd}>&-; done
}
ht_unlock() { [[ -z $HT_LOCKER ]] || { kill -9 "$HT_LOCKER" 2>/dev/null; wait "$HT_LOCKER" 2>/dev/null; HT_LOCKER=""; }; }

ht_in_use() {  # DIR: the PID in DIR/.ht/pid, when it is a live HoltTest driver (PIDs get reused)
    local p=""
    read -r p 2>/dev/null <"$1/.ht/pid"
    [[ $p =~ ^[0-9]+$ && $p != "$$" ]] && tr '\0' ' ' 2>/dev/null <"/proc/$p/cmdline" | grep -q ht1 && echo "$p"
}

# The ownership test: PID is the run's own when it was started under the
# run, so that its environment holds exactly the TMPDIR=R/tmp that ht_begin
# exports (one entry of /proc/PID/environ, NUL-separated: root's to read).
# vm-run and vm-mount keep a TMPDIR that is set, and the QEMU and qemu-nbd
# they start inherit it; one started by hand on R's files has another.  A
# QEMU (its command line starts qemu-system) also counts when it forwards
# one of the PORTs.
ht_own() {  # PID R [PORT...]
    local c p
    grep -qzxF -- "TMPDIR=$2/tmp" "/proc/$1/environ" 2>/dev/null && return 0
    (($# > 2)) && c=$(tr '\0' ' ' 2>/dev/null <"/proc/$1/cmdline") && [[ $c == qemu-system* ]] || return 1
    for p in "${@:3}"; do [[ $c == *":$p-:22"* ]] && return 0; done
    return 1
}
# The run's ports, for ht_own: HT_PORT, and with it HT_PORT+1 for
# ht1-debug.sh's run (RUN debug), its build guest's.  (That guest's disks
# and serial log aren't in R, so ht_qemus never takes it today.)  None in
# the sweep, which has no PORT.
ht_ports() {
    [[ ${PORT:-} =~ ^[0-9]+$ ]] || return 0
    echo "$PORT"
    [[ ${RUN:-} != debug ]] || echo $((PORT + 1))
}
ht_qemus() {  # R: the PIDs of the run's own QEMU (ht_own) with a file in R (its disks, serial log or socket)
    local q
    for q in $(pgrep -f "^qemu-system.*$(sed 's/[][\.*^$]/\\&/g' <<<"$1")/"); do
        # shellcheck disable=SC2046  # the ports, one word each
        ht_own "$q" "$1" $(ht_ports) && echo "$q"
    done
    return 0
}
# A --snapshot boot's disk writes, for a look after QEMU is gone (a restored
# boot without SSH: its journal, ht1.sh restored_journal).  QEMU keeps them in
# temporary files it unlinks at once (TMPDIR/vl.XXXXXX, deleted), one a disk.
# snap_hold R opens those of the run's QEMU (ht_qemus R) here too, so they
# outlive QEMU: vm_down's TERM then ends it cleanly, its qcow2 caches written
# back.  Their fds in SNAP_FDS.
snap_hold() {
    local q f fd
    SNAP_FDS=()
    for q in $(ht_qemus "$1"); do
        # (In the order QEMU opened them, its disks': fd numbers, not the glob's 10 before 9.)
        for f in $(ls /proc/"$q"/fd 2>/dev/null | sort -n); do
            [[ $(readlink "/proc/$q/fd/$f" 2>/dev/null) =~ /vl\.[A-Za-z0-9]{6}\ \(deleted\)$ ]] || continue
            exec {fd}<"/proc/$q/fd/$f" && SNAP_FDS+=("$fd")
        done
    done
    return 0
}
# snap_save DIR: snap_hold's files copied into DIR (snap-0.qcow2 on) and
# closed, the copies' paths in SNAP_FILES, in snap_hold's order: qcow2 overlays
# that name no backing file (QEMU gives each its disk at run time: qemu-img
# rebase -u names it).  (Not in a subshell: it closes the fds snap_hold opened.)
snap_save() {
    local fd i=0
    SNAP_FILES=()
    for fd in "${SNAP_FDS[@]}"; do
        cp --sparse=always "/proc/self/fd/$fd" "$1/snap-$i.qcow2" && SNAP_FILES+=("$1/snap-$i.qcow2")
        exec {fd}<&-
        i=$((i + 1))
    done
    SNAP_FDS=()
}

# The refusals, before anything is made: the run lock, the port, an earlier
# attempt's VM (on /bkoscratch), the RAM disk.
ht_require() {
    local p q ours d k gv=$G${VARIANT:++$VARIANT}
    ht_lock
    p=$(ht_in_use "$R"); [[ -z $p ]] || ht_die "$R is in use (pid $p)"
    if [[ $R != "$K" ]]; then p=$(ht_in_use "$K"); [[ -z $p ]] || ht_die "$K is in use (pid $p)"; fi
    # Another's VM on the port would answer this run's ssh, and so would a
    # dead run's.  Only a rescuer that an earlier run left up on purpose
    # (HT_KEEP, HT_CLEAN=0: R/.ht/held, no .ht/pid) is this run's, for a
    # rebuild or verify, which take it down first.  (ht_paths took only a port.)
    ours=""
    [[ -e $R/.ht/held && ! -e $R/.ht/pid ]] && [[ ${PHASES[0]} == rebuild || ${PHASES[0]} == verify ]] &&
        ours=$(ht_qemus "$R")
    for q in $(pgrep -f "^qemu-system.*:$PORT-:22"); do
        grep -qx "$q" <<<"$ours" && continue
        ht_die "port $PORT in use (QEMU pid $q, not this run's)"
    done
    if [[ -z $(pgrep -f "^qemu-system.*:$PORT-:22") && -n $(ss -Hltn "sport = :$PORT" 2>/dev/null) ]]; then
        ht_die "port $PORT in use (a listener: ss -ltnp 'sport = :$PORT')"
    fi
    # On /bkoscratch every attempt in K has the TMPDIR K/tmp, so a VM that an
    # earlier attempt left up on K's files (HT_KEEP's rescuer, a dead
    # driver's) passes for the run's own (ht_own), even once a run from
    # source has renamed that attempt K.N: such a run refuses until it is
    # stopped.  (A rerun from a later phase goes on in K, with what the
    # attempt before left there: a rebuild stops a rescuer kept up for it.)
    if [[ $HT_MODE == disk && ${PHASES[0]} == source ]]; then
        q=$(ht_qemus "$K" | tr '\n' ' '); q=${q% }
        [[ -z $q ]] || ht_die "an earlier attempt's VM is up on $K's files (QEMU pid $q$([[ -e $K/.ht/held ]] && echo ", kept up: $K/.ht/held")): stop it first, or this run from source would take it for its own"
    fi
    [[ $HT_MODE == ram ]] || return 0
    mountpoint -q /mnt/bko-ram || ht_die "no RAM disk at /mnt/bko-ram (HT_RAM=0 works on /bkoscratch)"
    ht_ge "$RESERVED" 1 ||
        ht_die "no reservation of the RAM disk: run under cmp-run.sh --reserve D M (D: ram-size.sh $gv), or with HT_RAM=0"
    if [[ -z ${HT_RESERVE_PID:-} ]] && [[ ${HT_CLEAN:-1} == 0 || ${HT_KEEP:-} == 1 ]]; then
        ht_die "HT_CLEAN=0 and HT_KEEP=1 would leave the run in the RAM disk after its reservation: only with HT_RESERVE_PID (ht1-debug.sh's)"
    fi
    if [[ -x $HERE/ram-size.sh ]]; then
        d=$("$HERE/ram-size.sh" "$gv" 2>/dev/null | awk 'NF >= 3 { print $2; exit }')
        [[ $d =~ ^[0-9.]+$ ]] && ! ht_ge "$RESERVED" "$d" && ht_note "reserved $RESERVED GiB of the RAM disk; ram-size.sh says $d"
    fi
    # A dead run's R (SIGKILL, OOM; not swept yet), for a run from source: swept
    # first, as --sweep would, so its records reach K and this run starts anew.
    # (A later phase goes on with it, as with a failure's state: ht_seed.)
    if [[ ${PHASES[0]} == source && $RUN != debug ]] && ht_sweepable "$R"; then
        k=""; read -r k 2>/dev/null <"$R/.ht/k"
        [[ -z $k || $k == "$K" ]] || ht_die "$R is a dead run's, for $k: sudo $HT_LIB --sweep, then run again"
        ht_sweep_one "$R" "$K" "$GV"
        ht_note "a run that died had left $R: swept first (its records to K)"
    fi
    return 0
}

# A rerun that starts after source goes on with R's state, else with a
# failure's that ht_end moved to K: copied back into R (only read from the
# disk), less the PATTERNs, which its first phase remakes.  A record that kept
# its records only (pass, overrun, swept, lost) has no disks or repository to
# go on with.  R/.ht/seeding marks a seed not finished: R is the seed's alone,
# and it goes on (rsync resumes) or goes.
ht_seed() {  # PATTERN...
    local p m x
    [[ ${PHASES[0]} == source ]] && return 0
    if [[ ! -e $R/.ht/seeding ]] && [[ -e $R/dumps/src.json || $R == "$K" ]]; then
        m=$(ht_kept "$R")
        [[ -z $m || $m == fail ]] || ht_die "$R holds records only (logs/kept.txt: $m), no disks or repository: run from source"
        return 0
    fi
    [[ -e $K/dumps/src.json ]] || return 0
    m=$(ht_kept "$K")
    [[ -z $m || $m == fail ]] || ht_die "$K holds records only (logs/kept.txt: $m), no disks or repository: run from source"
    # (Each attempt has its own report.txt, phases.tsv, kept.txt and manifest.txt; K.N keeps the earlier one's.)
    x=(--exclude=/.ht/ --exclude=/report.txt --exclude=/logs/phases.tsv --exclude=/logs/kept.txt --exclude=/logs/manifest.txt)
    for p; do x+=("--exclude=/$p"); done
    HT_SEED_NEW=0; [[ -d $R && ! -e $R/.ht/seeding ]] || HT_SEED_NEW=1
    ht_mark && : >"$R/.ht/seeding" || ht_die "can't make $R"
    # Cut short (a refusal, ^C, TERM): a new R goes; one that was there keeps
    # .ht/seeding.  (A second signal can't cut the undo short.)
    trap 'ht_seed_undo; ht_unlock' EXIT
    trap 'trap "" TERM INT HUP; exit 143' TERM; trap 'trap "" TERM INT HUP; exit 130' INT; trap 'trap "" TERM INT HUP; exit 129' HUP
    rsync -a --sparse "${x[@]}" "$K/" "$R/" || ht_die "couldn't copy $K's state into $R"
    ht_repoint "$K" "$R"
    rm -f "$R/.ht/seeding"
    trap 'ht_unlock' EXIT; trap - TERM INT HUP
    # The attempt it came from, by the name it has once this run moves in (ht_end's ht_rotate).
    HT_SEEDED=$(ht_next "$K")
    ((HT_SEED_NEW)) && HT_MADE_R=1
    return 0
}
ht_seed_undo() { ((HT_SEED_NEW == 0)) || { rm -rf --one-file-system "$R"; rmdir "${R%/*}" 2>/dev/null; }; }

# A file of another attempt's too (--link-dest's hard links) gets its own
# copy before anything rewrites it in place.
ht_unshare() {  # FILE...
    local f
    for f; do
        [[ -f $f && ! -L $f && $(stat -c %h "$f") -gt 1 ]] || continue
        cp -a --sparse=always "$f" "$f.ht-unshare" && mv -f "$f.ht-unshare" "$f"
    done
}

# After a copy FROM -> TO (in DIR, else TO): the overlays and symlinks that
# name FROM/ name TO/ (ht1-bsd.sh's rescuer-try.qcow2, ht1-offline.sh's
# boot-*.qcow2 and check-*/sculpt-check.qcow2).  Paths here have no blanks.
ht_repoint() {  # FROM TO [DIR]
    local from=$1 to=$2 dir=${3:-$2} f b fmt t
    for f in "$dir"/*.qcow2; do
        [[ -f $f && ! -L $f ]] || continue
        read -r b fmt < <(qemu-img info -U --output=json "$f" 2>/dev/null | python3 -c '
import json, sys
d = json.load(sys.stdin)
print(d.get("backing-filename", "-"), d.get("backing-filename-format", "qcow2"))' 2>/dev/null)
        [[ ${b:-} == "$from/"* ]] || continue
        ht_unshare "$f"
        qemu-img rebase -u -F "$fmt" -b "$to/${b#"$from/"}" "$f"
    done
    while read -r f; do
        t=$(readlink "$f")
        [[ $t == "$from/"* ]] && ln -sfn "$to/${t#"$from/"}" "$f"
    done < <(find "$dir" -mindepth 1 -maxdepth 2 -type l 2>/dev/null)
    return 0
}

ht_next() {  # K: K.N, the next number after the highest
    local k=$1 f n=1
    for f in "$k".*; do [[ ${f##*.} =~ ^[0-9]+$ ]] && ((10#${f##*.} >= n)) && n=$((10#${f##*.} + 1)); done
    echo "$k.$n"
}
ht_rotate() {  # K: an existing K becomes K.N (ht_next), its references with it; prints K.N
    local k=$1 n
    [[ -e $k ]] || return 0
    n=$(ht_next "$k")
    mv -T "$k" "$n" || return 1
    ht_repoint "$k" "$n" >/dev/null 2>&1
    echo "$n"
}
# K.part becomes K, an existing K becoming K.N first; if K can't move, the
# new attempt is the next K.N instead.  Prints "WHERE [K.N]".
ht_place() {  # K
    local k=$1 d=$1 old=""
    if [[ -e $k ]]; then
        old=$(ht_rotate "$k")
        if [[ -z $old || -e $k ]]; then
            old="" d=$(ht_next "$k")
            ht_repoint "$k" "$d" "$k.part" >/dev/null 2>&1
            echo "${0##*/}: couldn't rename $k to make room: this attempt is $d" >&2
        fi
    fi
    mv -T "$k.part" "$d" && echo "$d${old:+ $old}"
}

ht_begin() {
    local f
    trap 'ht_end $?' EXIT
    # (Each ignores the next signal at once: a second can't end the shell
    # inside ht_end, before its own trap '' does that.)
    trap 'HT_SIG=TERM; trap "" TERM INT HUP; exit 143' TERM
    trap 'HT_SIG=INT; trap "" TERM INT HUP; exit 130' INT
    trap 'HT_SIG=HUP; trap "" TERM INT HUP; exit 129' HUP
    HT_T0=$(date +%s)
    # On /bkoscratch, a run from source starts a new K too (K is always the
    # latest attempt; a refusal puts the old one back).
    if [[ $R == "$K" && ${PHASES[0]} == source && -e $K ]]; then
        HT_ROTATED=$(ht_rotate "$K"); [[ -n $HT_ROTATED ]] || ht_die "couldn't rename $K for the new run"
    fi
    # A rerun from a later phase works in K itself: what it shares with K.N
    # (a seeded run's move) gets its own copy first, so K.N stays as it was.
    if [[ $R == "$K" && -d $K ]]; then
        while IFS= read -r -d '' f; do ht_unshare "$f"; done < <(find "$K" -xdev -type f -links +1 -print0 2>/dev/null)
    fi
    [[ -d $R ]] || HT_MADE_R=1
    ht_mark && mkdir -p "$R/logs" "$R/dumps" "$R/tmp" || ht_die "can't make $R"
    # QEMU's -snapshot file, vm-run's mktemp, vm-mount's COW files: in R,
    # counted with it, gone with it.
    export TMPDIR=$R/tmp RT_RAM=0
    HT_CG=/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)
    # A reservation's scope (cmp-run.sh --reserve's systemd-run --scope), not
    # a login session's (ht1-debug.sh's).
    [[ $HT_CG == */system.slice/*.scope ]] || HT_CG=""
    [[ -z $HT_CG ]] || HT_PEAK_ANON=0
    ht_sampler </dev/null >/dev/null 2>&1 &
    HT_SAMPLER=$!
    # The driver's stdout and stderr, for ht_end: a signal can end the run
    # inside a function call whose stdio is in R (sshk ... >"$R/logs/X"),
    # which the EXIT trap would inherit.  (After the sampler: it has none.)
    exec {HT_FD1}>&1 || exec {HT_FD1}>/dev/null
    exec {HT_FD2}>&2 || exec {HT_FD2}>/dev/null
}

# "DISK_KIB ANON_KIB": R's blocks, plus what any QEMU holds open in R
# unlinked (its -snapshot overlay; stictest1/debian13-stack/check.sh:33-44);
# the reservation's scope's anon, or - outside one.
ht_measure() {
    local k q f a=-
    k=$(du -sxk "$R" 2>/dev/null | cut -f1)
    k=${k:-0}
    for q in $(pgrep '^qemu-system'); do
        for f in /proc/"$q"/fd/*; do
            [[ $(readlink "$f" 2>/dev/null) == "$R/"*" (deleted)" ]] && k=$((k + $(stat -L -c %b "$f" 2>/dev/null || echo 0) / 2))
        done
    done
    [[ -z $HT_CG ]] || a=$(awk '$1 == "anon" { printf "%d", $2 / 1024 }' "$HT_CG/memory.stat" 2>/dev/null)
    echo "$k ${a:--}"
}
ht_max() {  # FILE KIB: FILE keeps the larger, written whole
    local m=0
    read -r m 2>/dev/null <"$1"; [[ $m =~ ^[0-9]+$ ]] || m=0
    [[ $2 =~ ^[0-9]+$ ]] && (($2 > m)) && echo "$2" >"$1.$BASHPID" && mv -f "$1.$BASHPID" "$1"
    return 0
}
ht_limit_kib() {  # RESERVED: the use past which a run in RAM is stopped, RESERVED + max(1 GiB, 10 %)
    if [[ -n ${HT_LIMIT_KIB:-} ]]; then echo "$HT_LIMIT_KIB"; return; fi
    awk -v r="$1" 'BEGIN { m = r * 0.1; if (m < 1) m = 1; printf "%d", (r + m) * 1048576 }'
}
# The no-progress watchdog (the sampler's): a run is stopped when the stage
# it is in (R/.ht/stage: the phase, ht_load_try's "load NAME", or
# ht1-bsd.sh's "prep" and "wait prep lock") has made no progress for
# ht_stall_sec's limit.  Progress is any of: a new stage; a file in R (but
# .ht), or one the stage names (ht_stage), new, gone, or of another size or
# mtime (logs, serial consoles, disks QEMU writes, the repository, dumps),
# but for the rescuer's own disks (HT_STALL_IDLE) outside the backup phase;
# a deleted file in R that a QEMU holds open (its -snapshot overlay) of
# another size or mtime;
# or HT_STALL_CPU (10) CPU seconds used by the driver and its own
# processes (theirs and their reaped children's, a QEMU's not), since the
# last progress: fsmeta.py or judge.py at work on a big tree, a sha256sum,
# a host-side rustic-bko.  A guest that hangs with a command (bko-holt in
# the rescuer, its ssh waiting) changes none of them; one that keeps
# writing to its console or disk counts as progressing.  The other way: a
# stage that works quietly in a guest, reading only (a rescuer's verify or
# read-data check that prints nothing until its end), shows none of them
# either, and is stopped at the limit though it isn't hung: the limits
# below are 2 to 3 times the longest such quiet seen in a PASS.  The rescuer's
# own disks are left out but in the backup phase (ht1-bsd.sh's backup goes
# into rescuer-try.qcow2): an idle Debian rescuer writes its journal, btrfs
# commits and its timers' work there every minute or two (chopin
# 2026-11-21, alpine324 with a bko-holt that hung in its restore), while a
# stage's own work goes to the targets, the share or the driver's logs.
# The limits:
# measured 2026-11-21 over every HoltTest1/HoltTest2 and BackShot2 PASS on
# the six hosts since 2026-11-01 (1212 HoltTest runs, 5200 BackShot2
# cases), the longest gap between two changes of the run's kept files was
# 912 s (a garuda load restore, chopin), 734 s in a backup (dragonfly6,
# cinqcent), 467 s in verify and 223 s in source; FAILs that were slow,
# not hung, reached 624 s (truenas25's source).  So 30 min for every stage
# and 45 min for a load restore, snapshots or oneshot (a big tree's writes), 2 to 3
# times the longest seen.  HT_STALL_MIN=N takes N minutes for every stage
# (0: no watchdog); HT_STALL_SEC (tests) the same in seconds.  But a stage
# "wait ..." is never stopped, whatever they say: ht1-bsd.sh's wait for the
# lock of a one-time rescuer another run is making (its own flock -w
# bounds it, and the run making it has its own watchdog, in its stage
# "prep").
ht_stall_sec() {  # STAGE: the seconds of no progress that stop the run in it (0: never)
    local m
    case $1 in "wait "*) echo 0; return ;; esac
    if [[ -n ${HT_STALL_SEC:-} ]]; then echo "$((10#$HT_STALL_SEC))"; return; fi
    if [[ -n ${HT_STALL_MIN:-} ]]; then m=$HT_STALL_MIN
    else case $1 in "load restore"|"load snapshots"|"load oneshot") m=45 ;; *) m=30 ;; esac; fi
    echo $((10#$m * 60))
}
ht_dur() { if (($1 % 60)); then echo "$1 s"; else echo "$(($1 / 60)) min"; fi; }   # SECONDS: "N min", else "N s"
# R's progress signals in PHASE, one line each (LC_ALL=C sorted): a file's
# path, size and mtime (HT_STALL_IDLE's but in backup); a deleted file a
# QEMU holds open in R, its size and mtime; each FILE's (the stage's own,
# outside R: its absolute path) while it is there.
HT_STALL_IDLE=(rescuer.qcow2 rescuer-try.qcow2 img.qcow2)   # (ht1-bsd.sh's +img: the image's overlay)
ht_progress() {  # PHASE [FILE...]
    local q f l x=()
    [[ $1 == backup ]] || for f in "${HT_STALL_IDLE[@]}"; do x+=(! -path "$R/$f"); done
    {
        find "$R" -xdev -path "$R/.ht" -prune -o -type f "${x[@]}" -printf '%P %s %T@\n' 2>/dev/null
        for f in "${@:2}"; do [[ $f != /* ]] || find "$f" -maxdepth 0 -printf '%p %s %T@\n' 2>/dev/null; done
        for q in $(pgrep '^qemu-system'); do
            for f in /proc/"$q"/fd/*; do
                l=$(readlink "$f" 2>/dev/null)
                [[ $l == "$R/"*" (deleted)" ]] && echo "${l#"$R/"} $(stat -L -c '%s %Y' "$f" 2>/dev/null)"
            done
        done
    } | LC_ALL=C sort
}
# The CPU clock ticks used by PID and what it runs, and their reaped
# children: utime + stime + cutime + cstime, less the SKIPs' (and theirs)
# and any QEMU's (an idle guest's CPU is no progress).
ht_cpu_ticks() {  # PID [SKIP...]
    local t=0 c s ln="" fld=()
    read -r ln 2>/dev/null </proc/"$1"/comm
    if [[ $ln != qemu-system* ]] && read -r ln 2>/dev/null </proc/"$1"/stat; then
        read -ra fld <<<"${ln##*) }"
        ((${#fld[@]} > 14)) && t=$((fld[11] + fld[12] + fld[13] + fld[14]))
    fi
    for c in $(pgrep -P "$1"); do
        for s in "${@:2}"; do [[ $c == "$s" ]] && continue 2; done
        t=$((t + $(ht_cpu_ticks "$c" "${@:2}")))
    done
    echo "$t"
}
# Every 5 s while the driver lives: the running maxima in R/.ht/peak and
# peak-anon.  In RAM, it also stops a run that outgrows its reservation
# (past ht_limit_kib's limit; or past the reservation itself while the RAM
# disk has under 1 GiB free), or outlives it (no live ledger row:
# cmp-run.sh hands its room out again): the reason in R/.ht/overrun.  In
# RAM or not, every HT_STALL_TICK (60) s it looks for progress, and stops
# a run whose stage made none for ht_stall_sec's limit (the watchdog,
# above): the reason in R/.ht/stalled, and what the run's processes were
# doing in logs/stalled.txt.  Either stop: the run's own QEMU killed
# (ht_qemus: so a foreground ssh returns), then TERM to the driver and
# what it runs (rustic's backup, qemu-img convert), so the driver's trap
# runs now.  Not to a vm-mount or vm-umount at work, which
# finishes first (ht_desc), nor to what else holds R: vm-mount's qemu-nbd
# serves a mounted disk, and ht_end's ht_free takes vm-mount's states down
# before it kills R's other holders.  A run within its reservation goes on
# when the RAM disk is that full (others' room: cmp-run.sh admits rows up to
# its size less 1 GiB, and runs may pass theirs by the limit's margin), with
# R/.ht/lowfree for ht_summary's note: line; should the disk fill, its
# ENOSPC is an ordinary FAIL.  HT_FREE_KIB (tests) stands in for df's free.
# It traps no TERM: ht_end's ends it as the kernel's default, at once.
# bash 5.2.37 can drop a trapped TERM, its trap never run: one that comes as
# a wait or a read -t returns, when a command or process substitution comes
# next (as here); measured 2026-11-30 on cinqcent, about 1 TERM in 200 at a
# 20 ms nap, a second TERM always taken; cage 2026-11-30, a run's end hung
# 2 h on it, the old trap's.  So its 5 s naps are a read -t on a pipe no one
# writes: no child to reap or leave behind.  ht_end's ht_stop bounds the
# stop all the same (a TERM ignored from the driver's start, say).
ht_sampler() {
    local k a lim rk free why miss=0 me=$BASHPID nap=""
    local hz tick=$((10#${HT_STALL_TICK:-60})) cpus=$((10#${HT_STALL_CPU:-10})) now next=0 mark=0 st ph wf=() st0="" cpu cpu0=0 last="" stall="" sl l
    trap - TERM
    cd / || :
    exec {nap}<> <(:) || nap=""
    lim=$(ht_limit_kib "$RESERVED")
    rk=$(awk -v r="$RESERVED" 'BEGIN { printf "%d", r * 1048576 }')   # the reservation itself, KiB (RESERVED may be 2.5)
    hz=$(getconf CLK_TCK 2>/dev/null); [[ $hz =~ ^[1-9][0-9]*$ ]] || hz=100
    while kill -0 $$ 2>/dev/null; do
        if [[ -n $nap ]]; then read -r -t 5 -u "$nap" _ 2>/dev/null || :; else sleep 5; fi
        read -r k a < <(ht_measure)
        ht_max "$R/.ht/peak" "$k"
        [[ $a == - ]] || ht_max "$R/.ht/peak-anon" "$a"
        [[ ! -e $R/.ht/summed ]] || continue
        why=""
        printf -v now '%(%s)T' -1
        if ((now >= next)); then
            next=$((now + tick)) st=start ph="" wf=()
            { IFS= read -r st; IFS= read -r ph; mapfile -t wf; } 2>/dev/null <"$R/.ht/stage"; [[ -n $st ]] || st=start
            ht_progress "$ph" "${wf[@]}" >"$R/.ht/progress.new"
            cpu=$(ht_cpu_ticks $$ "$me" "$HT_LOCKER")
            l=""
            if [[ $st != "$st0" ]]; then
                l="the stage $st began"
            elif ! cmp -s "$R/.ht/progress" "$R/.ht/progress.new"; then
                l=$(LC_ALL=C comm -3 "$R/.ht/progress" "$R/.ht/progress.new" | head -n 1); l=${l#$'\t'}; l="${l% * *} changed"
            elif ((cpu - cpu0 >= cpus * hz)); then
                l="the run's own processes used $(((cpu - cpu0) / hz)) s of CPU"
            elif ((cpu < cpu0)); then
                cpu0=$cpu   # (a process went, its count with it: counted from here)
            fi
            [[ -z $l ]] || { mark=$now cpu0=$cpu st0=$st last=$l; }
            mv -f "$R/.ht/progress.new" "$R/.ht/progress"
            sl=$(ht_stall_sec "$st")
            if ((sl > 0 && now - mark >= sl)); then
                stall="stage $st made no progress for $(ht_dur "$sl")"
                printf '%s\n%s\n' "$stall" "nothing changed since $(date -u -d "@$mark" +%FT%TZ): no file in R, no write of its QEMU, under $cpus s of CPU of its own processes; the last progress: $last; HT_STALL_MIN=N sets the limit" >"$R/.ht/stalled"
            fi
        fi
        if [[ -z $stall && $HT_MODE == ram ]]; then
            free=${HT_FREE_KIB:-$(df -Pk /mnt/bko-ram 2>/dev/null | awk 'NR == 2 { print $4 }')}
            # (Gone twice in a row: cmp-run.sh rewrites the ledger in place.)
            if [[ -n $(ht_reserve_row) ]]; then miss=0; else miss=$((miss + 1)); fi
            if ((k > lim)); then
                why="over its reservation: $(ht_gib "$k") GiB, past the limit of $(ht_gib "$lim") GiB ($RESERVED GiB reserved)"
            elif [[ $free =~ ^[0-9]+$ ]] && ((free < 1048576 && k > rk)); then
                why="the RAM disk has under 1 GiB free ($(ht_gib "$free") GiB), the run over its reservation at $(awk -v k="$k" 'BEGIN { printf "%.2f", k / 1048576 }') GiB of $RESERVED GiB reserved"
            elif ((miss >= 2)); then
                why="its reservation ended (no live ledger row, pid ${HT_RESERVE_ROW:-?})"
            fi
            [[ -n $why ]] || { [[ $free =~ ^[0-9]+$ ]] && ((free < 1048576)) && [[ ! -e $R/.ht/lowfree ]] && echo "$free $k" >"$R/.ht/lowfree"; }
        fi
        [[ -n $why || -n $stall ]] || continue
        if [[ -n $why ]]; then
            echo "$why" >"$R/.ht/overrun"
        else
            # What the run was at: its processes and its QEMU (ps), for the FAIL's records.
            l=$(ht_qemus "$R" | paste -sd, -)
            { cat "$R/.ht/stalled"; echo; ps -ww -o pid,ppid,etimes,time,stat,args -p "$(ht_tree $$ "$me" | paste -sd, -)"
              [[ -z $l ]] || { echo; ps -ww -o pid,etimes,time,stat,args -p "$l"; }; } >"$R/logs/stalled.txt" 2>&1
        fi
        # (Its stop to its end: ht_end's TERM, should the driver get there first, waits.)
        trap '' TERM
        # shellcheck disable=SC2046  # PIDs
        kill $(ht_qemus "$R") 2>/dev/null
        kill -TERM $$
        # shellcheck disable=SC2046  # PIDs
        kill $(ht_desc $$ "$me" "$HT_LOCKER") 2>/dev/null
        exit 0
    done
}
# A helper's stop (the sampler's, ht_end's): TERM, again each second (a
# trapped TERM can be lost: ht_sampler's note), and a KILL with a note on
# stderr if it is still there after HT_STOP_SEC (15) s; then reaped.
# One TERM and a wait with no end hung a run's end for good once (cage
# 2026-11-30, 2 h after its RESULT line).
ht_stop() {  # PID WHAT
    local p=$1 i n=$((10#${HT_STOP_SEC:-15} * 10))
    kill -TERM "$p" 2>/dev/null
    for ((i = 1; i <= n; i++)); do
        ht_live "$p" || break
        sleep 0.1
        ((i % 10)) || kill -TERM "$p" 2>/dev/null
    done
    if ht_live "$p"; then
        echo "${0##*/}: note: $2 (pid $p) didn't end within $((n / 10)) s of TERM: KILLed" >&2
        kill -KILL "$p" 2>/dev/null
    fi
    wait "$p" 2>/dev/null
    return 0
}
ht_live() {  # PID: there, and not a zombie
    local l=""
    read -r l 2>/dev/null </proc/"$1"/stat || return 1
    l=${l##*) }
    [[ ${l%% *} != Z ]]
}
ht_tree() {  # PID [SKIP...]: PID and all below it, less the SKIPs and theirs
    local c s
    echo "$1"
    for c in $(pgrep -P "$1"); do
        for s in "${@:2}"; do [[ $c == "$s" ]] && continue 2; done
        ht_tree "$c" "${@:2}"
    done
}
# PID's descendants, less the SKIPs, a vm-mount or vm-umount at work, and
# theirs.  vm-mount records each step in its state only once it is done, and
# vm-umount removes the state only at its end: one cut short (or its zpool,
# cryptsetup or qemu-nbd) leaves the host's devices half set up, or a state
# no retry can take down.
ht_desc() {  # PID [SKIP...]
    local c s
    for c in $(pgrep -P "$1"); do
        for s in "${@:2}"; do [[ $c == "$s" ]] && continue 2; done
        ht_mounting "$c" && continue
        echo "$c"; ht_desc "$c" "${@:2}"
    done
}
ht_mounting() { tr '\0' ' ' 2>/dev/null <"/proc/$1/cmdline" | grep -qE '(^|/)vm-u?mount '; }   # PID: a vm-mount or vm-umount

# Two parts of a phase at once (ht1.sh's: the restored disk's record beside
# its boot, the source's record beside its backup).  ht_overlap says whether
# this run has the room, in the report too; ht_beside starts a part in the
# background; ht_join waits for it and counts its FAILs, before anything needs
# what it made.  Its lines go into the report as it says them, among the other
# part's.
#
# ht_overlap WHAT KIB: true when the run's own reservation holds the KIB of
# memory that both need at once, and a CPU is free for the part beside (python3,
# one thread: cmp-run.sh reserves no CPUs).  No reservation, no KIB (not
# measured) or HT_OVERLAP=0: in turn, as every run was until 2026-12-23.
ht_overlap() {
    local m why="" l=0 n
    m=$(ht_reserved_mem); n=$(nproc 2>/dev/null) || n=1
    read -r l _ 2>/dev/null </proc/loadavg
    if [[ ${HT_OVERLAP:-1} == 0 ]]; then why="HT_OVERLAP=0"
    elif [[ ! $2 =~ ^[1-9][0-9]*$ ]]; then why="what it needs of memory isn't known"
    elif [[ ! $m =~ ^[1-9][0-9]*$ ]]; then why="no reservation to hold both"
    elif (($2 > m)); then why="both need $(ht_gib "$2") GiB of memory, $(ht_gib "$m") GiB reserved"
    elif ! ht_ge "$n" "$(awk -v l="$l" 'BEGIN { print l + 1 }')"; then why="no CPU free: load $l on $n CPUs"
    fi
    if [[ -n $why ]]; then say "overlap: $1: no, in turn ($why)"; return 1; fi
    say "overlap: $1: yes ($(ht_gib "$2") GiB of memory for both, $(ht_gib "$m") GiB reserved; load $l on $n CPUs)"
}
# ht_beside FUNC [ARG...]: one part at a time.  At its end, however it comes to
# it, it leaves in R/.ht/beside FUNC's status ("cut" when FUNC never returned),
# its FAILs, how many of them are the harness's, and the first one's reason.
# A TERM (ht_beside_stop's, the sampler's) ends it once the command it is in
# has ended: a vm-mount or vm-umount at work finishes first.
ht_beside() {
    rm -f "$R/.ht/beside"
    (
        rc=cut fails=0 hfails=0 HARNESS_WHY=""
        trap 'echo "$rc $fails $hfails $HARNESS_WHY" >"$R/.ht/beside"' EXIT
        trap 'trap "" TERM; exit 143' TERM
        "$@"; rc=$?
    ) &
    HT_BESIDE=$!
}
# Waits for the part, takes its counts over and returns FUNC's status.  A part
# that was cut short (a shell error in it, a KILL) made some of its checks at
# best: a FAIL of the harness's.
ht_join() {
    [[ -n $HT_BESIDE ]] || return 0
    local rc
    wait "$HT_BESIDE"; rc=$?
    HT_BESIDE=""
    ht_beside_counts && return "$HT_BESIDE_RC"
    ht_harness "the part of the $HT_PHASE phase that ran beside the other ended early, exit $rc: a shell error in it (the run's log)"
    return 1
}
ht_beside_counts() {
    local f=0 h=0 why=""
    HT_BESIDE_RC=cut
    read -r HT_BESIDE_RC f h why 2>/dev/null <"$R/.ht/beside"
    fails=$((fails + f)) hfails=$((${hfails:-0} + h)); [[ -n ${HARNESS_WHY:-} ]] || HARNESS_WHY=$why
    [[ $HT_BESIDE_RC != cut ]]
}
# ht_end's, for a run that ends with a part still running.  What the part runs
# goes too, but a vm-mount or vm-umount at work, which it waits for (ht_desc),
# as the driver does for one of its own.
ht_beside_stop() {
    [[ -n $HT_BESIDE ]] || return 0
    local p=$HT_BESIDE c at
    HT_BESIDE=""
    while ht_live "$p"; do
        # shellcheck disable=SC2046  # PIDs
        kill -TERM "$p" $(ht_desc "$p") 2>/dev/null
        at=""; for c in $(ht_tree "$p"); do ! ht_mounting "$c" || at=1; done
        [[ -n $at ]] || { ht_stop "$p" "the part beside"; break; }
        sleep 1
    done
    wait "$p" 2>/dev/null
    ht_beside_counts
    return 0
}

ht_phase_start() {  # P
    HT_STARTED=1 HT_P0=$(date +%s) HT_WHERE="in its $1 phase" HT_PHASE=$1
    ht_stage "$1"
    echo 0 >"$R/.ht/peak"; echo 0 >"$R/.ht/peak-anon"
}

ht_phase_end() {  # P: its row in logs/phases.tsv
    local p=$1 k a m=0 ma=0 t=$R/logs/phases.tsv
    ht_join   # (one a phase left running)
    HT_WHERE="after its $p phase"
    [[ ${HT_FAIL_AT:-} == "$p" ]] && bad "HT_FAIL_AT=$p: a test hook (no check failed)"
    read -r k a < <(ht_measure)
    ht_max "$R/.ht/peak" "$k"
    [[ $a == - ]] || ht_max "$R/.ht/peak-anon" "$a"
    read -r m 2>/dev/null <"$R/.ht/peak"; [[ $m =~ ^[0-9]+$ ]] || m=0
    read -r ma 2>/dev/null <"$R/.ht/peak-anon"; [[ $ma =~ ^[0-9]+$ ]] || ma=0
    ((m > HT_PEAK)) && HT_PEAK=$m
    if [[ -n $HT_CG ]]; then ((ma > HT_PEAK_ANON)) && HT_PEAK_ANON=$ma; else ma=-; fi
    [[ -s $t ]] || printf 'phase\tstart_utc\tseconds\tpeak_disk_kib\tpeak_anon_kib\treserved_gib\tmode\tfails\n' >"$t"
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$p" "$(date -u -d "@$HT_P0" +%FT%TZ)" "$(($(date +%s) - HT_P0))" \
        "$m" "$ma" "$RESERVED" "$HT_MODE" "$fails" >>"$t"
    HT_RAN=$((HT_RAN + 1))
}

ht_harness() { if declare -F harness >/dev/null; then harness "$1"; else bad "$1"; fi; }   # WHY (bs2-offline.sh has no harness)

# A check that goes by something of the source's says nothing when that isn't there, and a run that
# made fewer checks is a PASS like any (script audit issue 17: the second boot environment of void-zbm and
# OpenIndiana).  So a driver's ht_always prints what runs of these guests always say, a line each: the
# phase, how many PASS lines at least, the guests (an ERE of the whole name) and how the lines start.  A
# run with no FAIL that says fewer is a harness failure.
ht_always_held() {
    declare -F ht_always >/dev/null || return 0
    local p n g t have
    while read -r p n g t; do
        [[ " ${PHASES[*]} " == *" $p "* && $G =~ ^($g)$ ]] || continue
        # (From the last header on: ht1-bsd.sh adds a rerun in K to the attempt's before it.)
        have=$(awk -v t="PASS $t" '/^HoltTest1 / { n = 0 } index($0, t) == 1 { n++ } END { print n + 0 }' "$R/report.txt")
        ((have >= n)) ||
            ht_harness "${t%:}: a check left out with nothing said: $have of the $n PASS lines a run of $G has (the guest, or its dump, lacks what the check goes by; or ht_always in ${0##*/} is out of date)"
    done < <(ht_always)
}

# Before the run's RESULT line: whether its phases all ended and made the
# checks its guest always gets, then its peaks
# (use past the reservation stops a run in RAM, the sampler, but the line
# itself is no check).
# In a script, an arithmetic or expansion error in a function (a $((...)) over
# a command's empty answer, a "bad substitution") ends the whole command bash
# runs at its top level: for a phase the driver's loop over them all, and the
# driver goes on after it with no FAIL said.  That was a PASS for phases that
# never ran (bs2a-20261114-0655; freebsd15's first rescue run), so with no
# FAIL said and phases left, the run is a harness failure.
ht_summary() {
    local over="" mem
    ht_join   # (a shell error's: the phase never got to its own)
    : >"$R/.ht/summed"   # (the sampler stops nothing after this)
    if ((fails == 0 && HT_RAN < ${#PHASES[@]})); then   # (the words of the drivers' own guard, HT_VARIANT=rescue's)
        ht_harness "the run ended after $HT_RAN of its ${#PHASES[@]} phases (${PHASES[*]}), with no FAIL said: a shell error in the ${PHASES[HT_RAN]} phase (the run's log)"
    elif ((fails == 0)); then ht_always_held; fi
    [[ ! -e $R/.ht/lowfree ]] || ht_note "the RAM disk had under 1 GiB free; this run was within its reservation"
    [[ -z $HT_NOTE ]] || { say "note: $HT_NOTE"; HT_NOTE=""; }   # any added after the manifest's
    if [[ $HT_PEAK_ANON == - ]]; then mem="memory: not measured (no reservation's scope)"
    else mem="memory: peak $(ht_gib "$HT_PEAK_ANON") GiB anon"; fi
    if [[ $HT_MODE == ram ]]; then
        awk -v p="$HT_PEAK" -v r="$RESERVED" 'BEGIN { exit !(p / 1048576 > r + 0) }' &&
            over=": over the reservation, raise ram-sizes.tsv"
        say "RAM disk: peak $(ht_gib "$HT_PEAK") GiB, reserved $RESERVED GiB$over; $mem"
    else
        say "disk ($HT_RECORDS, HT_RAM=0): peak $(ht_gib "$HT_PEAK") GiB; $mem"
    fi
    HT_SUMMED=1   # (said: the next line is the RESULT)
}

# HOLT: the bko-holt a run tests for PLAT.  HT_HOLT's file, unchecked; else
# HT_HOLT_BIN's set: DIR/bko-holt for linux when DIR has one (HoltTest2's
# T2_HOST_ROOT/holt-bin/CODE), else DIR/PLAT/bko-holt; else the promoted
# set, W/holt-bin/PLAT/bko-holt (testvm/promote-bins.sh's, on every host),
# which must match its line in W/holt-bin/SHA256SUMS.  A missing file or a
# mismatch refuses the run (exit 2); /bkoscratch/holttest1d/bin/bko-holt is
# used only when HT_HOLT names it.
ht_holt_pick() {  # PLAT
    local plat=$1 set want got
    if [[ -n ${HT_HOLT:-} ]]; then HOLT=$HT_HOLT; return 0; fi
    set=${HT_HOLT_BIN:-$W/holt-bin}
    HOLT=$set/$plat/bko-holt
    if [[ -n ${HT_HOLT_BIN:-} ]]; then
        [[ $plat != linux || ! -f $set/bko-holt ]] || HOLT=$set/bko-holt
        [[ -f $HOLT ]] || ht_die "no $HOLT (HT_HOLT_BIN=$HT_HOLT_BIN)"
        return 0
    fi
    [[ -f $HOLT ]] || ht_die "no $HOLT (the promoted holt-bin: testvm/promote-bins.sh --sets holt-bin; or set HT_HOLT or HT_HOLT_BIN)"
    want=$(awk -v f="$plat/bko-holt" '{ n = $2; sub(/^\*/, "", n); sub(/^\.\//, "", n) } n == f { print $1; exit }' \
        "$set/SHA256SUMS" 2>/dev/null)
    [[ -n $want ]] || ht_die "no $plat/bko-holt in $set/SHA256SUMS: it doesn't vouch for $HOLT"
    got=$(sha256sum "$HOLT" | cut -d' ' -f1)
    [[ $got == "$want" ]] || ht_die "$HOLT is ${got:0:12}; $set/SHA256SUMS says ${want:0:12} (promote holt-bin again)"
}
# t2-only: redump
# HT_SOURCE_REDUMP='NAME=FILE[:off] ...' (ht1.sh and ht1-bsd.sh; the fsmeta/judge
# comparisons of 2026-12-23): after the source's dump, in the same boot, the source is
# dumped again by each FILE (another bko-holt build, on this host, copied in), with the
# main dump's own flags, into dumps/src-NAME.json (its stderr logs/source-dump-NAME.err),
# in the order given.  ":off" first runs the source prep's /run/bko-fault/off (a fault
# prep's undo, prep/fault-*.sh), once: the fault stays off for every dump after it.
# logs/redump.txt names each FILE by its sha256.  (No Test2 cell sets it: these blocks
# key no cell and do nothing in another run.)
# ht_redump_parse [NOOFF]: REDUMP_NAMES, REDUMP_FILES and REDUMP_OFF (1 or "") from it;
# exit 2 on a word that isn't NAME=FILE[:off] (NAME of a-z, 0-9 and -, FILE an absolute
# path), a NAME given twice or one a driver writes itself (src-read.json and the like), a
# FILE that isn't there, or, with NOOFF (a driver with no fault prep), an ":off".
REDUMP_NAMES=() REDUMP_FILES=() REDUMP_OFF=()
ht_redump_parse() {  # [NOOFF]
    local w ws=() n
    REDUMP_NAMES=() REDUMP_FILES=() REDUMP_OFF=()
    read -ra ws <<<"${HT_SOURCE_REDUMP:-}"
    for w in "${ws[@]}"; do
        [[ $w =~ ^([a-z0-9][a-z0-9-]*)=(/[^:]*[^:/])(:off)?$ ]] ||
            { echo "HT_SOURCE_REDUMP: NAME=FILE[:off] ..., NAME of a-z, 0-9 and -, FILE an absolute path: not $w" >&2; exit 2; }
        case ${BASH_REMATCH[1]} in read|judged|nodm|espfmt|bootunread)
            echo "HT_SOURCE_REDUMP: $w: dumps/src-${BASH_REMATCH[1]}.json is a driver's own" >&2; exit 2 ;;
        esac
        for n in "${REDUMP_NAMES[@]}"; do
            [[ $n != "${BASH_REMATCH[1]}" ]] || { echo "HT_SOURCE_REDUMP: $n twice" >&2; exit 2; }
        done
        [[ -z ${BASH_REMATCH[3]} || -z ${1:-} ]] || { echo "HT_SOURCE_REDUMP: $w: ${0##*/} has no fault prep to turn off" >&2; exit 2; }
        [[ -f ${BASH_REMATCH[2]} ]] || { echo "HT_SOURCE_REDUMP: $w: no file ${BASH_REMATCH[2]}" >&2; exit 2; }
        REDUMP_NAMES+=("${BASH_REMATCH[1]}") REDUMP_FILES+=("${BASH_REMATCH[2]}") REDUMP_OFF+=("${BASH_REMATCH[3]:+1}")
    done
}
# ht_redump KEY DIR PUT [FLAG...]: the dumps HT_SOURCE_REDUMP asks for, on the running
# source: each FILE put (PUT KEY FILE DEST: the driver's copy-in) as DIR/bko-holt-NAME,
# run as `dump FLAG...`, then removed.  A PASS or FAIL line for each; a fault that
# couldn't be turned off is the harness's FAIL, and no dump comes after it (exit 1).
ht_redump() {  # KEY DIR PUT [FLAG...]
    local key=$1 dir=$2 putf=$3 i name file dest out err sum off=0 what
    shift 3
    : > "$R/logs/redump.txt"
    for i in "${!REDUMP_NAMES[@]}"; do
        name=${REDUMP_NAMES[i]} file=${REDUMP_FILES[i]}
        out=$R/dumps/src-$name.json err=$R/logs/source-dump-$name.err dest=$dir/bko-holt-$name
        rm -f "$out" "$err"
        if [[ -n ${REDUMP_OFF[i]} ]] && ((off == 0)); then
            if ! sshk "$key" 'sh /run/bko-fault/off' > "$R/logs/source-fault-off.txt" 2>&1; then
                harness "the source's fault couldn't be turned off for HT_SOURCE_REDUMP's $name (logs/source-fault-off.txt: $(tail -n 1 "$R/logs/source-fault-off.txt"))"
                return 1
            fi
            off=1
            say "note: the source's fault turned off (/run/bko-fault/off: $(tail -n 1 "$R/logs/source-fault-off.txt"))"
        fi
        sum=$(sha256sum "$file" | cut -d' ' -f1)
        what="$name: $file (sha256 ${sum:0:12})$( ((off)) && echo ", the fault off")"
        printf '%s\t%s\t%s\t%s\n' "$name" "$file" "$sum" "$( ((off)) && echo off || echo on)" >> "$R/logs/redump.txt"
        if ! "$putf" "$key" "$file" "$dest"; then
            harness "the source's dump again by $what: couldn't copy it in"; continue
        fi
        if sshk "$key" "$dest" dump "$@" > "$out" 2> "$err"; then
            ok "dump of the source again by $what${*:+ ($*)}: dumps/src-$name.json"
        else
            bad "dump of the source again by $what: $(tail -n 1 "$err")"
        fi
        sshk "$key" "rm -f $dest"
    done
}
# t2-only-end

# RUSTIC=R/rustic-bko: a copy of the set's PLAT/rustic-bko, checked against
# the set's SHA256SUMS.  The set is HT_ROUND's ~/backotter-work/roundNAME/bin,
# else HT_BKO_BIN, else ~/backotter-work/bko-bin (what the images ship);
# HT_RUSTIC names a file to test instead, unchecked.
ht_rustic_take() {  # PLAT
    local plat=$1 set="" src want="" got id c12
    HT_PLAT=$plat
    if [[ -n ${HT_RUSTIC:-} ]]; then
        [[ -f $HT_RUSTIC ]] || ht_die "HT_RUSTIC=$HT_RUSTIC: no such file"
        src=$HT_RUSTIC id="HT_RUSTIC, no set"
    else
        set=${HT_BKO_BIN:-$W/bko-bin}
        [[ -z ${HT_ROUND:-} ]] || set=$W/round$HT_ROUND/bin
        src=$set/$plat/rustic-bko
        # bko-bin's lines are "HASH *PLAT/FILE", a round's "HASH  ./PLAT/FILE".
        want=$(awk -v f="$plat/rustic-bko" '{ n = $2; sub(/^\*/, "", n); sub(/^\.\//, "", n) } n == f { print $1; exit }' \
            "$set/SHA256SUMS" 2>/dev/null)
        [[ -n $want ]] || ht_die "no $plat/rustic-bko in $set/SHA256SUMS"
        [[ -f $src ]] || ht_die "no $src"
        id=$(head -n 1 "$set/BUILD-INFO" 2>/dev/null)
        [[ -n $id ]] || id=${HT_ROUND:+round $HT_ROUND}
        [[ -n $id ]] || id=$set
    fi
    RUSTIC=$R/rustic-bko
    if ! { cp "$src" "$RUSTIC.part" && chmod 755 "$RUSTIC.part" && mv -f "$RUSTIC.part" "$RUSTIC"; }; then
        rm -f "$RUSTIC.part"; ht_die "couldn't copy $src to $RUSTIC"
    fi
    got=$(sha256sum "$RUSTIC" | cut -d' ' -f1)
    if [[ -n $want && $got != "$want" ]]; then
        rm -f "$RUSTIC"; ht_die "$src is $got; $set/SHA256SUMS says $want"
    fi
    c12=$(head -n 1 "${src%/*}/rustic-commit" 2>/dev/null | cut -c1-12)
    HT_RUSTIC_SRC=$src HT_RUSTIC_SHA=$got
    HT_RUSTIC_REC="rustic-bko $plat $got $src ($id; rustic ${c12:-?})"
}

# logs/manifest.txt (what L1 can key a run on), then the report's binaries:
# and note: lines.  FILEs are the driver's other inputs: disk images get an
# image line (size, mtime, inode; their .sha256 file's hash), the rest a sha256.
ht_manifest() {  # [FILE...]
    local f h holt=""
    [[ ! -f ${HOLT:-} ]] || holt=$(sha256sum "$HOLT" | cut -d' ' -f1)
    {
        echo "host $(hostname -s) kernel $(uname -r) $(qemu-system-"$(uname -m)" --version 2>/dev/null | head -n 1)"
        echo "driver $(realpath "$0") mode $HT_MODE work $R records $K reserved $RESERVED${HT_RESERVE_ROW:+ (pid $HT_RESERVE_ROW)}${HT_SEEDED:+ seeded from $HT_SEEDED}"
        env | grep '^HT_' | LC_ALL=C sort | sed 's/^/env /'
        echo "$HT_RUSTIC_REC"
        # The tree's commit: a private copy's COMMIT, else the
        # .backotter-commit that testvm/sync-hosts.sh writes in each copy.
        if [[ -f $T/../COMMIT ]]; then echo "tree $(head -n 1 "$T/../COMMIT")"
        elif [[ -f $T/.backotter-commit ]]; then echo "tree $(head -n 1 "$T/.backotter-commit")"; fi
        [[ -z $holt ]] || echo "sha256 $holt $HOLT"
        echo "sha256 $HT_RUSTIC_SHA $HT_RUSTIC_SRC"
        for f in "$(realpath "$0")" "$HT_LIB" "$HERE/judge.py" "$T/compare/fsmeta.py" "$T/vm-run" "$T/vm-mount" "$@"; do
            case $f in *.qcow2|*.img|*.raw|*.iso) continue ;; esac
            [[ ! -f $f ]] || echo "sha256 $(sha256sum "$f" | cut -d' ' -f1) $f"
        done
        for f in "$@" ${imgs[@]+"${imgs[@]}"}; do
            case $f in *.qcow2|*.img|*.raw|*.iso) ;; *) continue ;; esac
            [[ -f $f ]] || continue
            h=""; [[ ! -f $f.sha256 ]] || h=" sha256-file $(head -n 1 "$f.sha256" | cut -d' ' -f1)"
            echo "image $f $(stat -L -c '%s %Y %i' "$f")$h"
        done
        if [[ $HT_PLAT == linux && -x ${HOLT:-} ]]; then
            echo "version $("$HOLT" --version 2>&1 | head -n 1); $("$RUSTIC" --version 2>&1 | head -n 1)"
        fi
    } >"$R/logs/manifest.txt"
    say "binaries: bko-holt ${holt:0:12} (${HOLT:-}); $HT_RUSTIC_REC"
    [[ -z $HT_NOTE ]] || { say "note: $HT_NOTE"; HT_NOTE=""; }
    [[ -z $HT_SEEDED ]] || say "note: this run's state came from the attempt before it ($K until this run moves in, then $HT_SEEDED)"
    return 0
}

ht_peaks_row() {  # RC [PASS|FAIL]: the run's row in HT_RECORDS/peaks.tsv (ram-size.sh reads them)
    local rc=$1 res=${2:-} t=$HT_RECORDS/peaks.tsv lk="" ph
    [[ -n $res ]] || { res=FAIL; ((rc == 0 && fails == 0)) && [[ -z $HT_SIG ]] && res=PASS; }
    ph=$(IFS=,; echo "${PHASES[*]}")
    mkdir -p "$HT_RECORDS"
    if exec {lk}>>"$HT_RECORDS/.peaks.lock"; then
        flock -w 60 "$lk" || echo "${0##*/}: no lock on $HT_RECORDS/.peaks.lock in 60 s; writing the row anyway" >&2
    fi
    [[ -s $t ]] ||
        printf 'end_utc\thost\tdriver\trun\tgv\tphases\tseeded\trc\tresult\tmode\treserved_gib\tpeak_disk_kib\tpeak_anon_kib\twall_s\n' >>"$t"
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$(date -u +%FT%TZ)" "$(hostname -s)" "${0##*/}" \
        "$RUN" "$GV" "$ph" "$([[ -n $HT_SEEDED ]] && echo 1 || echo 0)" "$rc" "$res" "$HT_MODE" "$RESERVED" \
        "$HT_PEAK" "$HT_PEAK_ANON" "$(($(date +%s) - HT_T0))" >>"$t"
    [[ -z $lk ]] || exec {lk}>&-
}

# DIR: the PIDs with an fd, cwd or mapping under DIR.  Not this shell, the
# driver, its ancestors or its lock watcher; nor this scan's own helpers,
# which have the driver's fds and cwd (the subshell of $$ it runs in, and all
# below it), nor a PID gone by the scan's end.
ht_holders() {
    local p=$$ i top="" x=("$$" "$BASHPID")
    [[ -z $HT_LOCKER ]] || x+=("$HT_LOCKER")
    for ((i = 0; i < 64; i++)); do
        p=$(ps -o ppid= -p "$p" 2>/dev/null | tr -d ' ')
        [[ $p =~ ^[0-9]+$ ]] && ((p > 1)) || break
        x+=("$p")
    done
    p=$BASHPID
    for ((i = 0; i < 64 && p != $$; i++)); do
        top=$p
        p=$(ps -o ppid= -p "$p" 2>/dev/null | tr -d ' ')
        [[ $p =~ ^[0-9]+$ ]] && ((p > 1)) || break
    done
    [[ $p == "$$" ]] || top=""
    { find /proc -mindepth 3 -maxdepth 3 -path '/proc/[0-9]*/fd/*' -lname "$1/*" 2>/dev/null | cut -d/ -f3
      find /proc -mindepth 2 -maxdepth 2 -path '/proc/[0-9]*/cwd' \( -lname "$1" -o -lname "$1/*" \) 2>/dev/null | cut -d/ -f3
      grep -lF " $1/" /proc/[0-9]*/maps 2>/dev/null | cut -d/ -f3; } | sort -u | grep -vxF -f <(printf '%s\n' "${x[@]}") |
        while read -r p; do [[ -d /proc/$p ]] && ! ht_under "$p" "$top" && echo "$p"; done
}
ht_under() {  # PID TOP: whether PID is TOP or below it (no TOP: no)
    local p=$1 i
    [[ -n $2 ]] || return 1
    for ((i = 0; i < 64; i++)); do
        [[ $p == "$2" ]] && return 0
        p=$(ps -o ppid= -p "$p" 2>/dev/null | tr -d ' ')
        [[ $p =~ ^[0-9]+$ ]] && ((p > 1)) || return 1
    done
    return 1
}

# Nothing may hold R while it moves: the run's vm-mount states (in RAM, a
# mount point in R; one of its qemu-nbd serving a file in R, started by the
# run, ht_own; at the run's own mount point, one not attached yet), mounts
# in R, loop devices on its files (and what holds those), the run's own
# QEMU with a file in R (ht_qemus), then, in RAM, any process holding R,
# which is this run's.  A state that won't come down keeps every qemu-nbd it
# names (its file systems are still mounted), and its loop devices (a RAID
# member's copy-on-write file in R/tmp) are its vm-umount's to detach: what
# holds its mount point goes first.  Up to 30 s: TERM, then KILL; at the
# last try, lazy unmounts.  On /bkoscratch R is K and nothing moves: only
# the run's own states and QEMU go (the driver's ht_release undoes its own
# mounts), and a VM, vm-mount, mount, loop device or shell that someone else
# has on K's files (a look at the last attempt's disks) is left alone.  No
# qemu-nbd of a vm-mount state that isn't the run's is killed either, in
# RAM though it holds R (`vm-mount --ro R/src-0.qcow2 /mnt/look` by hand):
# its disk is mounted, and an imported pool on it would suspend, ZFS on the
# host with it (compare.py).  That vm-mount stays up, and the run says at
# once that R is still held by it: the files of R it has open stay in RAM
# until its vm-umount.
ht_free() {  # R GV [ram|disk]
    local r=$1 gv=$2 mode=${3:-ram} try s mp dev p t pids busy keep named hold left theirs=()
    for try in 1 2 3 4 5 6 7; do
        busy="" pids="" keep=" " theirs=()
        for s in /run/vm-mount/*; do
            [[ -f $s ]] || continue
            mp=$(systemd-escape --unescape --path "${s##*/}" 2>/dev/null) || continue
            dev=$(head -n 1 "$s" 2>/dev/null) p=""
            [[ -z $dev ]] || p=$(cat "/sys/block/${dev#/dev/}/pid" 2>/dev/null)
            if [[ $mode == ram && $mp == "$r"/* ]] || ht_nbd_own "$s" "$r" ||
                { [[ -z $p ]] && [[ $mp == /mnt/ht1-src-$gv || $mp == /mnt/ht1-dst-$gv ]]; }; then
                busy+=" vm-mount:$mp"
                if ! "${HT_LIB%/*/*}/vm-umount" "$mp" >/dev/null 2>&1 && [[ -f $s ]]; then
                    keep+="$(ht_nbd_pids "$s" | tr '\n' ' ')"
                    pids+=" $(ht_holders "$mp" | tr '\n' ' ')"
                fi
            else
                # Not the run's: its qemu-nbd stay, whatever they hold.
                for t in $(ht_nbd_pids "$s"); do keep+="$t "; theirs+=("$t $mp"); done
            fi
        done
        # (In RAM only: on /bkoscratch these may be someone else's, on K's files.)
        if [[ $mode == ram ]]; then
            for mp in $(findmnt -rn -o TARGET 2>/dev/null | awk -v r="$r/" 'index($0, r) == 1' | sort -r); do
                busy+=" $mp"
                umount "$mp" 2>/dev/null || fusermount3 -u "$mp" 2>/dev/null || ((try < 6)) || umount -l "$mp"
            done
            named=" $(awk '$1 == "cow" { printf "%s ", $3 } $1 == "loop" { printf "%s ", $2 }' /run/vm-mount/* 2>/dev/null)"
            while read -r dev p; do
                [[ $p == "$r"/* && $named != *" $dev "* ]] || continue
                busy+=" $dev"
                for mp in $(findmnt -rn -S "$dev" -o TARGET 2>/dev/null); do
                    umount "$mp" 2>/dev/null || fusermount3 -u "$mp" 2>/dev/null || ((try < 6)) || umount -l "$mp"
                done
                pids+=" $(find /proc -mindepth 3 -maxdepth 3 -path '/proc/[0-9]*/fd/*' -lname "$dev" 2>/dev/null | cut -d/ -f3 | tr '\n' ' ')"
                losetup -d "$dev" 2>/dev/null
            done < <(losetup -l -n -O NAME,BACK-FILE 2>/dev/null)
        fi
        pids+=" $(ht_qemus "$r" | tr '\n' ' ')"
        hold=" "; [[ $mode == disk ]] || hold+="$(ht_holders "$r" | tr '\n' ' ')"
        pids+=$hold left=""
        for t in "${theirs[@]}"; do [[ $hold != *" ${t%% *} "* ]] || left+=" vm-mount:${t#* } (qemu-nbd ${t%% *})"; done
        pids=$(for p in $pids; do [[ $keep == *" $p "* ]] || echo "$p"; done | sort -u | tr '\n' ' ')
        if [[ -z ${busy// /} && -z ${pids// /} ]]; then
            [[ -n $left ]] || return 0
            echo "${0##*/}: $r is still held:$left: a vm-mount the run didn't make, left up (its disk is mounted); its vm-umount lets go of R's files" >&2
            return 1
        fi
        ((try < 7)) || break
        # shellcheck disable=SC2086  # PIDs
        if ((try <= 2)); then kill $pids 2>/dev/null; else kill -9 $pids 2>/dev/null; fi
        sleep 5
    done
    echo "${0##*/}: $r is still held:${busy}${left}${pids:+ (pids $pids)}" >&2
    return 1
}
# STATE: the PIDs of the qemu-nbd serving the vm-mount state's devices (line
# 1's, its "nbd DEVICE" lines').  /sys/block/nbdN/pid is qemu-nbd's serving
# thread; its Tgid is the process, as ht_holders lists it.
ht_nbd_pids() {
    local d q
    for d in $(head -n 1 "$1" 2>/dev/null) $(awk '$1 == "nbd" { print $2 }' "$1" 2>/dev/null); do
        q=$(cat "/sys/block/${d#/dev/}/pid" 2>/dev/null) && [[ $q =~ ^[0-9]+$ ]] || continue
        awk '$1 == "Tgid:" { print $2 }' "/proc/$q/status" 2>/dev/null
    done
}
# STATE R: one of those serves a file in R and is the run's own (ht_own: its
# TMPDIR).
ht_nbd_own() {
    local q
    for q in $(ht_nbd_pids "$1"); do
        tr '\0' ' ' 2>/dev/null <"/proc/$q/cmdline" | grep -qF " $2/" && ht_own "$q" "$2" && return 0
    done
    return 1
}

# rsync handles INT, HUP and TERM itself, whatever it inherits.  In a session
# of its own a terminal's ^C can't reach it; an abort's TERM to the job's tree
# still does, and costs one try of three, each going on from the last.  (A
# try cut short can leave its temp file, .NAME.XXXXXX: the callers copy into
# a new directory with --delete, so the next try removes it.)
ht_rsync() {
    local i rc
    for i in 1 2 3; do
        setsid -w rsync "$@" && return 0
        rc=$?; echo "${0##*/}: rsync exit $rc (try $i of 3)" >&2
    done
    return 1
}

# The run's row in Test2's ledger: t2-host row holt reads K's records (or
# knows the run was refused, or its records lost) and appends the row to
# T2_HOST_ROOT's ledger.  timeout's TERM at 30 s ends it though ht_end
# ignores TERM (timeout gives its command TERM's default back: exit 124,
# measured on Chopin), its KILL 5 s later one that ignores TERM itself.
# python3 -B: no __pycache__ in the copy.  It reads no stdin, and its output
# goes to one note: line: the row's id, or why there is none.
ht_t2_row() {  # RC CODE --k DIR | --lost | --refused
    local rc=$1 code=$2 tool=${T:-}/test2/t2-host out s last
    shift 2
    [[ ${HT_CLEAN:-1} != 0 && ${RUN:-} != debug ]] || return 0
    # BackShot2's cases write rows of their own (family bs2: testvm/backshot2/bs2lib/ledger.py).
    [[ ${HT_VARIANT:-} != bs2 ]] || return 0
    if [[ ! -f $tool ]]; then
        echo "${0##*/}: note: no Test2 ledger row ($tool isn't there)" >&2
        return 0
    fi
    out=$(T2_WORK=${W:-} timeout -k 5 30 python3 -B "$tool" row holt "$@" --r "${R:-}" --run "${RUN:-}" \
        --gv "${GV:-}" --driver "${0##*/}" --rc "$rc" --code "$code" </dev/null 2>&1)
    s=$?
    last=$(printf '%s\n' "$out" | grep -v '^[[:space:]]*$' | tail -n 1 | cut -c1-200)
    if ((s == 0)); then
        echo "${0##*/}: note: Test2 ledger row ${last:-written}" >&2
    elif ((s == 124 || s == 137)); then
        echo "${0##*/}: note: no Test2 ledger row ($tool took over 30 s)" >&2
    else
        echo "${0##*/}: note: no Test2 ledger row ($tool exit $s: ${last:-no output})" >&2
    fi
    return 0
}

ht_copy_records() {  # R DEST [FILE...]: into a new DEST, R's records only (report.txt, logs/, dumps/, the FILEs)
    local f x=(--include=/report.txt --include='/logs/***' --include='/dumps/***')
    for f in "${@:3}"; do x+=("--include=/$f"); done
    rm -rf --one-file-system "$2"
    ht_rsync -aHx --delete-excluded "${x[@]}" --exclude='*' "$1/" "$2/" && mkdir -p "$2/logs"
}

# The EXIT trap: how a run ends.  A refusal leaves nothing; otherwise the run
# gets a RESULT line if it has none, everything that holds R is released, its
# row goes into peaks.tsv, a pass that ran verify (or a run stopped over its
# reservation) keeps its records only, and R goes to K.  The driver is still
# under its reservation here (the ledger PID is its ancestor), so the room is
# held until the move is done.
ht_end() {  # RC
    # To its end: a later TERM (an abort, sudo's relay), a closed stdout or
    # an unbound variable can't cut it short; cp and zstd inherit the ignored
    # signals (rsync doesn't: ht_rsync).
    trap '' TERM INT HUP PIPE QUIT
    local rc=$1 code=1 m="" f pat over="" stall="" stalls="" kept last="" said=0 zipped=() x=() what="" placed="" msg="" keepmark="" kb=""
    set +eu
    trap - EXIT
    # The driver's own stdio again (ht_begin's copies): a signal that came
    # inside a redirected function call leaves this trap that call's, in R.
    if [[ -n $HT_FD1 && -n $HT_FD2 ]]; then
        exec </dev/null 1>&"$HT_FD1" 2>&"$HT_FD2"
        exec {HT_FD1}>&- {HT_FD2}>&-; HT_FD1="" HT_FD2=""
    fi
    [[ -z $HT_SAMPLER ]] || { ht_stop "$HT_SAMPLER" "the sampler"; HT_SAMPLER=""; }
    ht_beside_stop
    # (A phase cut short has its peak in the files only.)
    read -r m 2>/dev/null <"$R/.ht/peak"; [[ $m =~ ^[0-9]+$ ]] && ((m > HT_PEAK)) && HT_PEAK=$m
    m=""; read -r m 2>/dev/null <"$R/.ht/peak-anon"
    [[ $HT_PEAK_ANON != - && $m =~ ^[0-9]+$ ]] && ((m > HT_PEAK_ANON)) && HT_PEAK_ANON=$m
    read -r over 2>/dev/null <"$R/.ht/overrun"
    # The watchdog's stop (an overrun's wins): its TERM is the run's own
    # stop, not a signal from outside, so the run ends as a FAIL, exit 1.
    if [[ -z $over && -s $R/.ht/stalled ]]; then
        { IFS= read -r stall; IFS= read -r stalls; } 2>/dev/null <"$R/.ht/stalled"
        [[ $HT_SIG != TERM ]] || { HT_SIG=""; rc=1; }
    fi

    # Refused before any phase: nothing is kept, and nothing reaches K.  An R
    # in RAM that was there (a dead run's) keeps its .ht, a dead run's again,
    # for the sweep; a K put back gets its references back (ht_rotate's).
    if ((HT_STARTED == 0 && rc == 2)); then
        [[ $R != "$K" ]] && ((HT_MADE_R == 0)) || rm -rf "$R/.ht"
        rmdir "$R/tmp" 2>/dev/null
        ((HT_MADE_R)) && { rm -rf --one-file-system "$R"; rmdir "${R%/*}" 2>/dev/null; }
        [[ -z $HT_ROTATED || -e $K ]] || { mv -T "$HT_ROTATED" "$K" && ht_repoint "$HT_ROTATED" "$K" >/dev/null 2>&1; }
        ht_t2_row 2 2 --refused
        ht_unlock
        exit 2
    fi
    # Its RESULT line is the report's last line after ht_summary's (a signal
    # that comes after it ends a run that had finished).
    last=$(tail -n 1 "$R/report.txt" 2>/dev/null)
    ((HT_SUMMED)) && [[ $last == "RESULT: "* ]] && said=1
    if ((said == 0)); then
        # A FAIL line of its own, counted in the RESULT's: a run cut short has
        # its reason in the report's FAILs, never PASSes only and a bare
        # RESULT (copland 2026-11-19, omnios58-mirror: an unbound ${RN[D]} in
        # ht1-bsd.sh's rebuild, "PASS 5, FAIL 0, no fail lines").
        local where=${HT_WHERE:-before its first phase}
        if [[ -n $over ]]; then
            say "FAIL harness: $over: the run was stopped $where"
        elif [[ -n $stall ]]; then
            say "FAIL $stall ($stalls; logs/stalled.txt): the run was stopped $where"
        elif [[ -n $HT_SIG ]]; then
            say "FAIL the run was ended by SIG$HT_SIG $where (exit $rc)"
        else
            say "FAIL the run ended $where (exit $rc) before its RESULT line: the driver stopped short (an unbound variable, an exit of its own: its stderr, the job's log, says which)"
        fi
        fails=$((fails + 1))
        ((HT_SUMMED)) || ht_summary
        if [[ -n $over ]]; then
            say "RESULT: FAIL ($fails; harness: $over; stopped before its RESULT, exit $rc)"
        elif [[ -n $stall ]]; then
            say "RESULT: FAIL ($fails; $stall; stopped before its RESULT, exit $rc)"
        else
            say "RESULT: FAIL ($fails; ended ${HT_SIG:+by SIG$HT_SIG }before its RESULT, exit $rc)"
        fi
        # The exit code: 1, or a signal's 128+N (not for the sampler's own stop).
        [[ -z $HT_SIG || -n $over ]] || code=$rc
    elif [[ -n $over ]]; then
        # (Stopped just after its RESULT line: that verdict stands.)
        say "note: harness: $over (after the RESULT line): the run keeps its records only"
        ((fails == 0)) && code=0
    elif [[ -n $stall ]]; then
        say "note: $stall (after the RESULT line, which stands)"
        ((fails == 0)) && code=0
    elif [[ $last == "RESULT: PASS" ]] && ((fails == 0)) && { ((rc == 0)) || [[ -n $HT_SIG ]]; }; then
        code=0
    elif [[ -n $HT_SIG ]]; then
        code=$rc
    fi

    # Left as it is: ht1-debug.sh's run (its reservation outlives it), or a
    # rescuer HT_KEEP kept up (it has R's disks open).  .ht/held says so: the
    # next run may use that rescuer's port, and the sweep leaves R while the
    # reservation it names lives.
    if [[ ${HT_CLEAN:-1} == 0 ]] || { [[ ${HT_KEEP:-} == 1 && -n $(ht_qemus "$R") ]]; }; then
        rm -rf "$R/.ht"
        mkdir -p "$R/.ht" && echo "${HT_RESERVE_PID:-none}" >"$R/.ht/held"
        ht_unlock
        exit "$code"
    fi

    declare -F ht_release >/dev/null && ht_release
    ht_free "$R" "$GV" "$HT_MODE"
    ht_peaks_row "$rc" "$( ((code == 0)) && [[ -z $over ]] && echo PASS || echo FAIL)"

    # A pass that ran its last phase: verify, or HT_DONE_PHASE (rebuild, for
    # the refusal variants, whose whole run is source and rebuild).
    if [[ -n $over ]] || { ((code == 0)) && [[ " ${PHASES[*]} " == *" ${HT_DONE_PHASE:-verify} "* ]]; }; then
        shopt -s nullglob
        for pat in "${HT_BULK[@]}"; do
            [[ -n $pat && $pat != /* && $pat != *..* ]] || continue
            # shellcheck disable=SC2206  # a glob in R
            for f in "$R"/$pat; do rm -rf --one-file-system -- "$f"; done
        done
        for f in "${HT_ZIP[@]}"; do
            # (Written compressed already, F.zst: fsmeta.py's records, since 2026-11-30.
            # Never compressed over by a plain F beside it.)
            if [[ -f $R/$f.zst ]]; then zipped+=("$f")
            elif [[ -f $R/$f ]] && zstd -q -f -3 -T2 --rm "$R/$f"; then zipped+=("$f"); fi
        done
        shopt -u nullglob
        kept="pass: records only, $(date -u +%FT%TZ)"
        [[ -z $over ]] || kept="overrun: records only, $(date -u +%FT%TZ); harness: $over"
        echo "$kept; deleted ${HT_BULK[*]:-nothing}; zstd ${zipped[*]:-nothing}" >"$R/logs/kept.txt"
    else
        echo "fail: everything kept (exit $rc${HT_SIG:+, SIG$HT_SIG}$( ((code == 0)) && echo ", no ${HT_DONE_PHASE:-verify}")${stall:+; $stall}), $(date -u +%FT%TZ)" >"$R/logs/kept.txt"
        # The move below is evidence kept (Test2's design: a failed run's
        # state moves to /bkoscratch): its bytes go to the job's keep= in the
        # wear log, which the write stop rule leaves out (iolog.sh --keep-since).
        [[ $R == "$K" || -z ${WEAR_KEEP:-} || ! -x ${WEAR_IOLOG:-} ]] || keepmark=$("$WEAR_IOLOG" --keep-mark 2>/dev/null)
    fi

    # R to K: copied into K.part (a full /bkoscratch can't leave half a run
    # in each place), one file system only, sparse, with unchanged files of
    # the attempt before (a seeded repository) as hard links to its; then the
    # attempt before becomes K.N, and K.part K.  R/.ht stays until R goes (a
    # driver killed here leaves R to the sweep), with .ht/moved once K is in.
    if [[ $R == "$K" ]]; then
        rm -rf "$R/.ht"
    else
        mkdir -p "${K%/*}"; rm -rf --one-file-system "$K.part"
        echo "${0##*/}: moving $R to $K ($(ht_gib "$(du -sxk "$R" 2>/dev/null | cut -f1)") GiB)"
        x=(); [[ ! -d $K ]] || x=("--link-dest=$K")
        if ht_rsync -aHx --sparse --delete --exclude=/.ht/ "${x[@]}" "$R/" "$K.part/"; then
            ht_repoint "$R" "$K" "$K.part"
            what="the run is"
        else
            # Nothing of ours stays in RAM without a reservation: the records, then R goes.
            echo "${0##*/}: couldn't copy $R to $K: keeping its records only" >&2
            sed -i "1s/^/lost: records only, the copy of the rest to K failed ($(date -u +%FT%TZ)); it was /" "$R/logs/kept.txt"
            x=()
            for f in "${HT_ZIP[@]}"; do
                [[ ! -f $R/$f ]] || x+=("$f")
                [[ ! -f $R/$f.zst ]] || x+=("$f.zst")
            done
            ht_copy_records "$R" "$K.part" "${x[@]}" && what="the run's records are"
        fi
        if [[ -n $what ]] && placed=$(ht_place "$K"); then
            : >"$R/.ht/moved"
            msg="$what in ${placed%% *}"
            [[ $placed != *" "* ]] || msg+=" (the one before it: ${placed#* })"
        elif [[ -n $what ]]; then
            : >"$R/.ht/moved"
            msg="$what in $K.part (it couldn't be renamed $K)"
        else
            rm -rf --one-file-system "$K.part"
            echo "${0##*/}: couldn't copy $R's records to $K either: they are lost" >&2
        fi
        rm -rf --one-file-system "$R"; rmdir "${R%/*}" 2>/dev/null
        if [[ -n $keepmark ]] && kb=$("$WEAR_IOLOG" --keep-since "$keepmark" 2>/dev/null) && [[ -n $kb ]]; then
            echo "${0##*/}: moving the failed run's state wrote ${kb//$'\n'/ } (the wear log's keep=: Test2's write stop rule leaves it out)"
        fi
    fi
    [[ -z $msg ]] || echo "${0##*/}: $msg"
    # Test2's row, from K as it now is (README "Where a run works, and what it keeps").
    if [[ $R == "$K" ]]; then ht_t2_row "$rc" "$code" --k "$K"
    elif [[ -n $placed ]]; then ht_t2_row "$rc" "$code" --k "${placed%% *}"
    elif [[ -n $what ]]; then ht_t2_row "$rc" "$code" --k "$K.part"
    else ht_t2_row "$rc" "$code" --lost; fi
    ht_unlock
    exit "$code"
}

# The sweep: each HT_WORK/RUN/GV that the lib made (R/.ht) and whose driver
# died (SIGKILL, OOM; its run lock free): its records go to K (rotated as
# ever), and R is deleted.  A seed cut short and an R already in K are only
# deleted.  What has no R/.ht (another session's older driver), ht1-debug.sh's
# debug/ and debug-state/, and a run left on purpose (HT_CLEAN=0, HT_KEEP)
# while the reservation in its .ht/held lives, stay.
ht_sweepable() {  # R
    local h=""
    [[ -d $1 && ! -L $1 ]] && [[ -f $1/.ht/pid || -f $1/.ht/held ]] || return 1
    [[ -z $(ht_in_use "$1") ]] || return 1
    read -r h 2>/dev/null <"$1/.ht/held"
    ! [[ $h =~ ^[0-9]+$ && -d /proc/$h ]]
}
ht_sweep() {  # WORK
    local work=$1 r run gv k lk
    mkdir -p "$HT_LOCKS"
    for r in "$work"/*/*; do
        gv=${r##*/} run=${r%/*}; run=${run##*/}
        case $run in debug|debug-state) continue ;; esac
        [[ $run =~ $HT_NAME && $gv =~ $HT_NAME ]] || continue
        ht_sweepable "$r" || continue
        # K, and with it the run lock, as the run had them (its HT_RECORDS).
        k=""; read -r k 2>/dev/null <"$r/.ht/k"
        [[ $k =~ ^/[A-Za-z0-9._/-]+$ && $k != *..* && $k == */"$run/$gv" ]] || k=$HT_RECORDS/$run/$gv
        exec {lk}>>"$(ht_lockfile "$k")" || continue
        # (Again under the lock: the run may have ended in between.)
        if flock -n "$lk" && ht_sweepable "$r"; then ht_sweep_one "$r" "$k" "$gv"; fi
        exec {lk}>&-
    done
    return 0
}
ht_sweep_one() {  # R K GV: under K's run lock, a dead run's R: released, its records to K, R deleted
    local r=$1 k=$2 pid="" placed
    read -r pid 2>/dev/null <"$r/.ht/pid"
    ht_free "$r" "$3"
    if [[ -e $r/.ht/moved ]]; then
        echo "${0##*/}: deleted $r (its run is in $k)"
    elif [[ -e $r/.ht/seeding ]]; then
        echo "${0##*/}: deleted $r (a seed cut short; $k as it was)"
    elif mkdir -p "${k%/*}" && ht_copy_records "$r" "$k.part" &&
        echo "swept: records only (the run died; pid ${pid:-?}), $(date -u +%FT%TZ)" >"$k.part/logs/kept.txt" &&
        placed=$(ht_place "$k"); then
        echo "${0##*/}: swept $r into ${placed%% *}$([[ $placed != *" "* ]] || echo " (the one before it: ${placed#* })")"
    else
        rm -rf --one-file-system "$k.part"
        echo "${0##*/}: couldn't copy $r's records to $k: they are lost" >&2
    fi
    rm -rf --one-file-system "$r"; rmdir "${r%/*}" 2>/dev/null
    return 0
}

# resume_refused STATUS.json OPEN.json RC: what isn't as a refused Go on
# after a reboot wants it (nothing when all is): status's go_on false, each
# target `resumable` false; open's exit 4 with an open_refused per target.
resume_refused() {
    python3 - "$@" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
r = d.get("resume") or {}
t = d.get("targets") or []
out = []
if r.get("go_on") is not False or not t or any(x.get("resumable") is not False for x in t):
    out.append("status: resume %s; targets %s" % (json.dumps(r), json.dumps(t)))
o = open(sys.argv[2]).read()
if sys.argv[3] != "4" or o.count('"open_refused"') < len(t):
    out.append("--only open --commit: exit %s, %d open_refused for %d targets" % (sys.argv[3], o.count('"open_refused"'), len(t)))
print("; ".join(out))
PY
}

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then
    set -uo pipefail
    [[ ${1:-} == --sweep && $# -le 2 ]] || { echo "usage: ${0##*/} --sweep [HT_WORK]" >&2; exit 2; }
    [[ $EUID == 0 ]] || { echo "${0##*/} --sweep: run as root" >&2; exit 2; }
    [[ -z ${2:-} || ${2%/} == "${HT_WORK%/}" ]] || { echo "${0##*/} --sweep: $2 isn't HT_WORK ($HT_WORK)" >&2; exit 2; }
    # HT_WORK and HT_RECORDS as a pair, as ht1-queue.sh takes them: the
    # defaults, or a test's /mnt/bko-ram/NAME and /bkoscratch/NAME.
    w=$(realpath -m -- "$HT_WORK") k=$(realpath -m -- "$HT_RECORDS") n=${w#/mnt/bko-ram/}
    [[ $n =~ $HT_NAME && $n != tmp && $w == "/mnt/bko-ram/$n" && $k == "/bkoscratch/$n" ]] ||
        { echo "${0##*/} --sweep: HT_WORK $w and HT_RECORDS $k: /mnt/bko-ram/NAME and /bkoscratch/NAME, one NAME (holttest1d)" >&2; exit 2; }
    ht_sweep "$w"
fi
