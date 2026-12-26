#!/usr/bin/env bash
# One job of the fsmeta/judge comparisons (the user's of 2026-12-23: cases
# 01-L, 01-Q, 06, 07, KL-M) under a reservation, with an SSH port of its own
# for its whole life.  On a KVM test host, as m, from ~/backotter-work:
#
#   cmp-launch.sh DISK_GIB MEM_GIB CMD...
#
# takes the first free port of 2600-2689 under ht1-queue.sh's
# /tmp/bko-ht1-ports/PORT.lock (flock -n on the file, held, as holt-e2.sh
# and build-holt.sh take theirs: a port some other program already listens
# on is skipped, as ss shows it), exports it as HT_PORT (ht1.sh, ht1-bsd.sh,
# cmp-loop.sh) and SSH_PORT (vm-run, cmp-blkdebug.sh), and then execs
# ~/backotter-work/cmp-run.sh --reserve DISK_GIB MEM_GIB CMD..., which runs
# CMD once its room is free.  ht1.sh itself locks no port: it only refuses
# one that is busy (ht1-lib.sh), which leaves a race between two runs that
# start together, and a stick run's or a bare vm-run's default port (2691,
# 2222) is in the by-hand range.  So every job of these cases goes through
# here, CMD given the port by HT_PORT and SSH_PORT (a stick run passes
# --port "$HT_PORT"; sudo -E keeps both).
#
# The lock lasts as long as the job: the lock's fd stays open across the
# exec (cmp-run.sh keeps it while it waits for its room, and execs sudo with
# it), and a watcher holds it too while this PID lives (exec keeps the PID:
# cmp-run.sh's, then sudo's, which stays CMD's parent until CMD ends), as
# ht1-lib.sh's ht_lockwatch holds a run lock, so sudo's closefrom (CMD gets
# no fd above 2) doesn't free it early.  A VM CMD starts in the background
# (setsid -f vm-run) keeps the fd as well, so the port stays locked while
# that VM still listens on it.  Stop a job with TERM to this script's PID,
# which by then is sudo's: it hands the signal to CMD.
#
# WEAR_TAG goes through as cmp-run.sh wants it: set it per command, never
# exported (WEAR_TAG=ht1:cmp06f-base:fedora44 cmp-launch.sh 6 4 sudo -E ...).
# Exit: 2 bad arguments or no free port (CMD not run); else cmp-run.sh's
# (CMD's own exit status, or cmp-run.sh's 1 for a reservation that can never
# fit here).
#
# Tests only: CMP_LAUNCH_PORTS="FIRST LAST" another range, CMP_LAUNCH_LOCKS
# another lock directory, CMP_LAUNCH_CMP_RUN another cmp-run.sh
# (cmp-launch-test.sh).
set -uo pipefail

WORK=${BKO_WORK:-/home/m/backotter-work}
die() { echo "cmp-launch: $*" >&2; exit 2; }

[[ $# -ge 3 ]] || die "usage: cmp-launch.sh DISK_GIB MEM_GIB CMD..."
d=$1 m=$2; shift 2
num='^(0|[1-9][0-9]*)([.][0-9]+)?$'
[[ $d =~ $num && $m =~ $num ]] || die "DISK_GIB and MEM_GIB: numbers of GiB (3, 2.5), not '$d' '$m'"
run=${CMP_LAUNCH_CMP_RUN:-$WORK/cmp-run.sh}
[[ -x $run ]] || die "no cmp-run.sh at $run"
read -r lo hi <<<"${CMP_LAUNCH_PORTS:-2600 2689}"
[[ $lo =~ ^[1-9][0-9]{3,4}$ && $hi =~ ^[1-9][0-9]{3,4}$ ]] && ((lo <= hi && hi <= 65535)) ||
    die "CMP_LAUNCH_PORTS='${CMP_LAUNCH_PORTS:-}': FIRST LAST, two ports"
locks=${CMP_LAUNCH_LOCKS:-/tmp/bko-ht1-ports}
command -v flock >/dev/null || die "no flock"
mkdir -p "$locks" || die "can't make $locks"

port="" plk=""
for ((p = lo; p <= hi; p++)); do
    # (One something else already listens on: not ours to take, lock or no lock.)
    [[ -z $(ss -Hltn "sport = :$p" 2>/dev/null) ]] || continue
    exec {plk}>>"$locks/$p.lock" || { plk=""; continue; }
    if flock -n "$plk"; then port=$p; break; fi
    exec {plk}>&-; plk=""
done
[[ -n $port ]] || die "no free port in $lo-$hi (each one locked in $locks or listened on)"

# The watcher: holds the lock while this PID (cmp-run.sh's, then sudo's) lives,
# closing its own copy for each sleep's child; signals that end the job's
# process group don't end it first.  ps, not kill -0: once the PID is sudo's,
# root's, m may not signal it (EPERM), which kill -0 would take for gone.
(
    trap '' TERM INT HUP
    cd / || :
    while ps -p $$ -o pid= >/dev/null 2>&1; do sleep 1 {plk}>&-; done
) </dev/null >/dev/null 2>&1 &

export HT_PORT=$port SSH_PORT=$port
echo "cmp-launch: port $port (lock $locks/$port.lock, held by pid $$ and its job)" >&2
exec "$run" --reserve "$d" "$m" "$@"
