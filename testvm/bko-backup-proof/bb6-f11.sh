#!/bin/sh
# BB6 F11: every 0.1 s, every process's cmdline and environ grepped for the
# secrets in /run/bb6-secrets (one a line), until /run/bb6-f11-stop is
# there.  A hit is named by its file and the process's comm, never by the
# text.  Run in the guest: setsid -f sh /run/bb6-f11.sh > /run/bb6-f11.txt
n=0
while [ ! -e /run/bb6-f11-stop ]; do
    for f in $(grep -alFf /run/bb6-secrets /proc/[0-9]*/cmdline /proc/[0-9]*/environ 2>/dev/null); do
        p=${f#/proc/}
        p=${p%%/*}
        [ "$p" = "$$" ] && continue
        echo "HIT $f $(cat "/proc/$p/comm" 2>/dev/null)"
    done
    n=$((n + 1))
    sleep 0.1
done
echo "samples $n"
