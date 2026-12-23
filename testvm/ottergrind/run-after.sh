#!/usr/bin/env bash
# run-after.sh PID CUTOFF_UTC CMD [ARG...]: wait for the controller-side
# process PID to exit, then exec CMD unless the UTC time CUTOFF_UTC
# (YYYY-MM-DDTHH:MM:SSZ) has passed.  OtterGrind1 uses it to start ImgTest2
# after HoltTest2 when the two cannot run together (docs/ottergrind1.md):
#   nohup python3 testvm/ottergrind/t2-detached.py testvm/ottergrind/run-after.sh \
#       HOLT_PID 2026-12-06T16:00:00Z ./testvm/test2/t2 ImgTest2 stale --hosts ... \
#       --harness-stop 4 --lock-wait 2h > LOG 2>&1 &
# The pid this prints first is the one that becomes CMD (exec), so the
# pidfile line stays right.  Exit 0 without running CMD past the cutoff.
# Linux and macOS (bash 3.2 will do).  Never signals anything.
set -u
pid=${1:?usage: run-after.sh PID CUTOFF_UTC CMD [ARG...]}
cutoff=${2:?usage: run-after.sh PID CUTOFF_UTC CMD [ARG...]}
shift 2
# Compared as a string with date's output below: it must have the same shape.
[[ $cutoff =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$ ]] ||
    { echo "run-after: CUTOFF_UTC must be YYYY-MM-DDTHH:MM:SSZ, got $cutoff" >&2; exit 2; }
[ $# -gt 0 ] || { echo "run-after: no command" >&2; exit 2; }
echo "run-after: pid $$ waits for $pid, then: $*"
while kill -0 "$pid" 2>/dev/null; do sleep 60; done
now=$(date -u +%Y-%m-%dT%H:%M:%SZ)
if [[ ! "$now" < "$cutoff" ]]; then
    echo "run-after: $pid gone at $now, past the cutoff $cutoff: not started"
    exit 0
fi
echo "run-after: $pid gone at $now; starting $1"
exec "$@"
