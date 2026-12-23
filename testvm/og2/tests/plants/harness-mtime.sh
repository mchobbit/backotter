#!/bin/sh
# og2's self-test harness for wrapper plants (docs/design/ottergrind2.md §4, §10):
#   harness-mtime.sh TOOL TARGET
# makes TARGET (ours, so root only rewrites it and leaves no root-owned file), runs
# `TOOL restore TARGET` by its absolute path under `sudo -n sh -c` as §4's [bb] harnesses call
# tools (sudo from PATH: the real one, or the tests' stand-in), then checks TARGET's mtime, a
# one-attribute fsmeta check.  A wrong mtime is an oracle finding in $OG2_KEEP/findings.jsonl.
set -u
tool=$1
target=$2
q() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }
: >"$target"
sudo -n sh -c "$(q "$tool") restore $(q "$target")" || { echo "harness-mtime: sudo -n or $tool failed" >&2; exit 3; }
# GNU stat -c, else BSD stat -f (a Mac runs these tests too).
st() { stat -c "$1" "$3" 2>/dev/null || stat -f "$2" "$3"; }
got=$(st %Y %m "$target")
echo "harness-mtime: $tool restore: mtime $got (want 1700000000), uid $(st %u %u "$target")"
if [ "$got" != 1700000000 ]; then
    printf '{"kind": "oracle", "fields": {"oracle": "fsmeta", "path": "mtime", "value_class": "changed", "module": "selftest"}, "fork": {"tool": "restic-bko", "version": "selftest"}, "summary": "restore: mtime %s, want 1700000000"}\n' "$got" >>"$OG2_KEEP/findings.jsonl"
fi
exit 0
