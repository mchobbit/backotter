#!/usr/bin/env bash
# t2-wait.sh PIDFILE [MAX_S] [GUARD_UTC]: wait until every controller-side t2
# pid in PIDFILE has exited, or MAX_S seconds (default 580) pass, or the UTC
# time GUARD_UTC (YYYY-MM-DDTHH:MM:SSZ) is reached.
#
# PIDFILE has one line per run: "PID FAMILY LOG" (OtterGrind1's cN.pids and
# freeze.pids; docs/ottergrind1.md).  Prints one status line per run (family,
# done|running, the last line of its log), then the UTC time.
# Exit: 0 every run is done; 3 some still run (call again); 4 the guard time
# has passed and some still run (the caller stops waiting).
# Read-only: it never signals anything.  Linux and macOS (bash 3.2 will do).
set -u
pf=${1:?usage: t2-wait.sh PIDFILE [MAX_S] [GUARD_UTC]}
max=${2:-580}
guard=${3:-}
[ -r "$pf" ] || { echo "t2-wait: no pidfile $pf" >&2; exit 2; }
# The guard is compared as a string: it must have the same shape as now's.
if [ -n "$guard" ] && ! [[ $guard =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$ ]]; then
    echo "t2-wait: GUARD_UTC must be YYYY-MM-DDTHH:MM:SSZ, got $guard" >&2; exit 2
fi
now() { date -u +%Y-%m-%dT%H:%M:%SZ; }
past_guard() { [ -n "$guard" ] && [[ ! "$(now)" < "$guard" ]]; }
end=$(( $(date +%s) + max ))
live=0
while :; do
    live=0
    while read -r pid _ _; do
        [ -n "${pid:-}" ] && kill -0 "$pid" 2>/dev/null && live=$((live + 1))
    done < "$pf"
    [ "$live" -eq 0 ] && break
    past_guard && break
    left=$(( end - $(date +%s) ))
    [ "$left" -le 0 ] && break
    [ "$left" -gt 30 ] && left=30
    sleep "$left"
done
live=0   # counted again with the status lines, so the exit code says what they say
while read -r pid fam log; do
    [ -z "${pid:-}" ] && continue
    st=done
    kill -0 "$pid" 2>/dev/null && { st=running; live=$((live + 1)); }
    echo "$fam $st $(tail -n 1 "$log" 2>/dev/null | cut -c1-160)"
done < "$pf"
now
[ "$live" -eq 0 ] && exit 0
past_guard && exit 4
exit 3
