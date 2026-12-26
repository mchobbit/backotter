#!/bin/sh
# BB7's planted fault: a test-only rustic-bko in the bundle that runs the
# real one (/usr/local/lib/bb6/rustic-bko.real) and, while
# /run/bb6-fault says FH, once (the file then removed):
#   FH  at a backup, every kept LUKS2 header it adds
#       (--add-file /.bko-holt/luks-headers/NAME=FILE) swapped for a copy
#       with one byte changed, after bko-backup read it right after the
#       dump and before rustic-bko reads it: the read-back must compare the
#       snapshot's header with the bytes held in memory and fail.
# What it did goes to /run/bb6-fault.done.  Never shipped.
real=/usr/local/lib/bb6/rustic-bko.real
f=$(cat /run/bb6-fault 2>/dev/null)
sub=
for a in "$@"; do
    case $a in backup|check|init|cat|snapshots|tag|dump|list|repair|forget|prune|ls|key) sub=$a; break ;; esac
done
[ "$f:$sub" = FH:backup ] || exec "$real" "$@"
done_=
prev=
for a in "$@"; do
    file=
    case $prev:$a in
    --add-file:/.bko-holt/luks-headers/*=*) file=${a#*=} ;;
    *:--add-file=/.bko-holt/luks-headers/*=*) file=${a#--add-file=}; file=${file#*=} ;;
    esac
    prev=$a
    [ -n "$file" ] && [ -f "$file" ] || continue
    s=$(stat -c %s "$file")
    o=$((s / 2))
    b=$(dd if="$file" bs=1 skip=$o count=1 2>/dev/null | od -An -tx1 | tr -d ' ')
    if [ "$b" = 78 ]; then c=y; else c=x; fi
    cp -p "$file" "$file.bb7" && printf %s "$c" | dd of="$file.bb7" bs=1 seek=$o conv=notrunc 2>/dev/null && mv -f "$file.bb7" "$file" &&
        done_="$done_ ${file##*/}@$o(0x$b)"
done
# A backup with no header to add (--help, say) leaves the fault armed.
if [ -n "$done_" ]; then
    rm -f /run/bb6-fault
    echo "FH swapped the kept header(s) for copies with a byte changed before the backup read them:$done_" > /run/bb6-fault.done
fi
exec "$real" "$@"
