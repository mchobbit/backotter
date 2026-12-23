#!/usr/bin/env bash
# A stand-in for ht1-queue.sh's runner (tests): RUN 2600 MAXJOBS [QHOST], with FAKE_HOST its
# host.  It takes the todo's lines one at a time (under a mkdir lock), "runs" each for FAKE_JOB_S
# (or with FAKE_JOB_UNTIL=PATH till PATH is there, or stop, or a minute) and appends a done row; a guest in FAKE_FAIL (space-separated) ends rc 1.  It ends when the
# todo is empty or queue/RUN/stop exists; with FAKE_HANG=1 an empty todo doesn't end it (the
# 2026-11-27 copland hang: only the stop does).  A job is a process whose command line holds
# "ht1.sh GV RUN", as a real job's does.  Roots: T2_BATCH_HT1_ROOT.
set -u
RUN=$1
Q=$T2_BATCH_HT1_ROOT/queue/$RUN
mkdir -p "$Q"
while :; do
    [[ -e $Q/stop ]] && break
    until mkdir "$Q/.lk" 2>/dev/null; do sleep 0.05; done
    line=$(head -n 1 "$Q/todo" 2>/dev/null)
    if [[ -n $line ]]; then tail -n +2 "$Q/todo" >"$Q/todo.new"; mv "$Q/todo.new" "$Q/todo"; fi
    rmdir "$Q/.lk"
    if [[ -z $line ]]; then [[ ${FAKE_HANG:-} == 1 ]] || break; sleep 0.1; continue; fi
    g=${line%%[=%]*}; gv=${g//+/-}
    bash -c 'if [[ -z ${FAKE_JOB_UNTIL:-} ]]; then sleep "${FAKE_JOB_S:-0.3}"; else
                 for ((i = 0; i < 600; i++)); do [[ -e $FAKE_JOB_UNTIL || -e $3 ]] && break; sleep 0.1; done
             fi' ht1.sh "$gv" "$RUN" "$Q/stop"
    rc=0
    for f in ${FAKE_FAIL:-}; do [[ $f == "$g" ]] && rc=1; done
    [[ -s $Q/done ]] || printf 'end_utc\thost\tgv\trc\td_gib\tm_gib\tport\twait_s\trun_s\n' >>"$Q/done"
    printf '%s\t%s\t%s\t%s\t4\t4\t2600\t0\t1\n' "$(date -u +%FT%TZ)" "$FAKE_HOST" "$gv" "$rc" >>"$Q/done"
done
