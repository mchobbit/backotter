#!/bin/sh
# Replays one OtterGrind2 S3 [bb] case (docs/design/ottergrind2.md §4.3, §5.5) on a machine of
# the case's OS, as root, in a throwaway install or VM (it plants a hostile tree: flags, odd
# owners, device nodes; prep may remount a filesystem or make a ZFS dataset).  A fork item's
# replay: run from the item's dir as `sh files/replay.sh input/N.case`.
#
# Needs, by absolute path: RESTIC_BKO and RUSTIC_BKO (the builds to test, for this OS),
# OG2_PLANT (og2-plant built for this OS: files/build.sh OUTDIR GOOS on a machine with Go and
# golang.org/x/sys).  The case's env says the filesystem and the prep; its direction which tool
# backs up and which restores.
# Exit: 0 the restore's listing matches the source's, 1 it differs (the diff on stdout), 2 bad
# usage, 3 the round trip itself failed (inner.sh's exit and log tail), 4 this machine cannot
# make the case's filesystem (not-covered).
set -u
case=${1:?usage: sh files/replay.sh input/N.case}
: "${RESTIC_BKO:?the restic-bko to test, by absolute path}" "${RUSTIC_BKO:?the rustic-bko to test, by absolute path}"
: "${OG2_PLANT:?og2-plant for this OS, by absolute path (files/build.sh)}"
files=$(cd "$(dirname "$0")" && pwd)
OG2_G=${OG2_REPLAY_DIR:-/root/og2-replay}
export OG2_G
rm -rf "$OG2_G" && mkdir -p "$OG2_G/out" || exit 2
ln -s "$RESTIC_BKO" "$OG2_G/restic-bko"
ln -s "$RUSTIC_BKO" "$OG2_G/rustic-bko"
cp "$OG2_PLANT" "$OG2_G/og2-plant" && chmod 755 "$OG2_G/og2-plant"
cp "$files/inner.sh" "$files/rt-common.sh" "$OG2_G/"
[ -f "$files/fsmeta.py" ] && cp "$files/fsmeta.py" "$OG2_G/"
"$OG2_G/og2-plant" tree "$case" >"$OG2_G/tree.json" || exit 2
"$OG2_G/og2-plant" env "$case" >"$OG2_G/inner.env" || exit 2
. "$OG2_G/inner.env"
(cd "$OG2_G" && sh ./inner.sh "$OG2_B" "$OG2_R") >"$OG2_G/out/inner.log" 2>&1
s=$?
if [ $s -ne 0 ]; then
    tail -n 20 "$OG2_G/out/inner.log"
    exit $s
fi
cat "$OG2_G/out/rc.txt"
[ -f "$OG2_G/out/dst.list" ] || { echo "no restore listing (see rc.txt)"; exit 1; }
# The listings (og2lib/listings.py's format), atimes cut when prep could not stop them moving.
cut_atime() {
    if grep -q 'ATIME=yes' "$OG2_G/out/prep.txt"; then cat "$1"
    else awk -F'|' 'BEGIN { OFS = "|" } /^S / { $8 = "-" } { print }' "$1"; fi
}
cut_atime "$OG2_G/out/src.list" >"$OG2_G/out/src.cmp"
cut_atime "$OG2_G/out/dst.list" >"$OG2_G/out/dst.cmp"
if diff -u "$OG2_G/out/src.cmp" "$OG2_G/out/dst.cmp"; then
    echo "og2 S3 replay: the restore matches the source"
    exit 0
fi
exit 1
