#!/bin/sh
# BB6's planted faults (docs/design/bko-backup.md, Testing): a test-only
# rustic-bko in the bundle that runs the real one (/usr/local/lib/bb6/
# rustic-bko.real) and, while /run/bb6-fault names one,
# plants it once (the file then removed):
#   F2  after a backup that saved, the biggest pack it wrote has 64 bytes
#       in its middle overwritten (a pack corrupted before the read-back)
#   F3  the system.json file a backup adds (--add-file
#       /.bko-holt/system.json=FILE) swapped for one with a byte changed,
#       after bko-backup wrote it and before rustic-bko reads it: the
#       snapshot's copy isn't the one the tool built
#   F4  at the run's first check (the read-back), bko-backup (the parent)
#       killed with SIGKILL
# What it did goes to /run/bb6-fault.done.  Never shipped.
real=/usr/local/lib/bb6/rustic-bko.real
f=$(cat /run/bb6-fault 2>/dev/null)
sub=
for a in "$@"; do
    case $a in backup|check|init|cat|snapshots|tag|dump|list|repair|forget|prune|ls|key) sub=$a; break ;; esac
done
[ -n "$f" ] || exec "$real" "$@"
case $f:$sub in
F4:check)
    rm -f /run/bb6-fault
    echo "F4 killed $PPID at: $*" > /run/bb6-fault.done
    kill -KILL "$PPID"
    exit 137 ;;
F3:backup)
    file=
    prev=
    for a in "$@"; do
        case $prev:$a in
        --add-file:/.bko-holt/system.json=*) file=${a#/.bko-holt/system.json=} ;;
        *:--add-file=/.bko-holt/system.json=*) file=${a#--add-file=/.bko-holt/system.json=} ;;
        esac
        prev=$a
    done
    if [ -n "$file" ] && [ -f "$file" ]; then
        s=$(stat -c %s "$file")
        o=$((s / 2))
        b=$(dd if="$file" bs=1 skip=$o count=1 2>/dev/null | od -An -c | tr -d ' ')
        if [ "$b" = x ]; then c=y; else c=x; fi
        cp -p "$file" "$file.bb6" && printf %s "$c" | dd of="$file.bb6" bs=1 seek=$o conv=notrunc 2>/dev/null && mv -f "$file.bb6" "$file"
        rm -f /run/bb6-fault
        echo "F3 swapped $file for a copy with byte $o changed ($b to $c) before the backup read it" > /run/bb6-fault.done
    else
        echo "F3 found no system.json argument" > /run/bb6-fault.done
    fi
    exec "$real" "$@" ;;
F2:backup) ;;
*) exec "$real" "$@" ;;
esac
repo=${RUSTIC_REPOSITORY#local:}
before=/run/bb6-packs-before.$$
find "$repo/data" -type f -printf '%P\n' 2>/dev/null | sort > "$before"
"$real" "$@"
rc=$?
if [ $rc -eq 0 ] || [ $rc -eq 3 ]; then
    if [ "$f" = F2 ]; then
        p=$(find "$repo/data" -type f -printf '%P\n' | sort | comm -13 "$before" - |
            while read -r q; do echo "$(stat -c %s "$repo/data/$q") $q"; done | sort -n | tail -1 | cut -d' ' -f2)
        if [ -n "$p" ]; then
            s=$(stat -c %s "$repo/data/$p")
            head -c 64 /dev/urandom | dd of="$repo/data/$p" bs=1 seek=$((s / 2)) conv=notrunc 2>/dev/null
            rm -f /run/bb6-fault
            echo "F2 damaged ${p##*/} size $s at $((s / 2))" > /run/bb6-fault.done
        else
            echo "F2 found no new pack" > /run/bb6-fault.done
        fi
    fi
fi
rm -f "$before"
exit $rc
