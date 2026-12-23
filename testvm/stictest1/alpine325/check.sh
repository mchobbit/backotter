#!/usr/bin/env bash
# SticTest1 targeted check for alpine325 (Alpine 3.25, musl, XFS root, ext4 /boot:
# alpine324's layout, built by make-bootstrap.sh alpine325).  Its disk and setup
# are alpine324's, so its in-guest part is that check's,
# ../alpine324/check-inner.sh, as alpine324-arm64's is.
# Usage: check.sh BIN_DIR PORT PREFIX [NEED_FILTER]
# Boots a throwaway (--snapshot) overlay of the guest (taking a guest slot and a
# cmp-run.sh reservation), installs the test tools there (apk: bash attr acl
# libcap-utils python3 e2fsprogs-extra coreutils), and runs check-inner.sh
# there: the fixture on loop XFS (the root's mkfs features) and ext4 (/boot's),
# four directions, restore over immutable/append-only, one non-root run, the
# two tools' snapshots compared node by node, fsmeta.py for every restore.
# Prints PASS/FAIL/LIMIT lines, writes results.json, exits 0 if nothing FAILs.
set -uo pipefail
[[ $# -ge 3 ]] || { echo "usage: check.sh BIN_DIR PORT PREFIX [NEED_FILTER]" >&2; exit 2; }
BIN=$(cd "$1" && pwd); PORT=$2; PFX=$3; FILTER=${4:-}
GUEST=alpine325
HERE=$(cd "$(dirname "$0")" && pwd)
H=$(cd "$HERE/../alpine324" && pwd)   # the in-guest part: alpine324's
WORK=$HOME/backotter-work
LOGS=${STC_LOGS:-$WORK/stictest1/$GUEST/logs}; mkdir -p "$LOGS"
if [[ -z ${CHECK_RESERVED:-} ]]; then
    # shellcheck source=/dev/null
    source "${BKO_TESTVM:-$WORK/testvm}/compare/guest-slot.sh"
    slot_take 3 "$(slot_range_here)"
    CHECK_RESERVED=1 HOT_C=90 "$WORK/cmp-run.sh" --reserve 3 5 "$HERE/check.sh" "$@"; rc=$?
    slot_give
    exit $rc
fi
SCR=/mnt/bko-ram/$PFX/$GUEST
mkdir -p "$SCR"
export TMPDIR=$SCR WORK
. "${BKO_TESTVM:-$WORK/testvm}/vm-lib.sh"
# shellcheck source=../apk-add.sh
. "$HERE/../apk-add.sh"
cleanup() { vm_halt; rm -rf -- "${SCR:?}"; rmdir "/mnt/bko-ram/${PFX:?}" 2>/dev/null; }
trap cleanup EXIT
log=$LOGS/check-$(date +%Y%m%d-%H%M%S).log
{
    echo "== $GUEST $(date -Is) bin=$BIN port=$PORT"
    cat "$BIN/restic-commit" "$BIN/rustic-commit" 2>/dev/null | head -4
    VM_BOOT_TIMEOUT=300 vm_boot $GUEST "$PORT" "$LOGS/vm" --snapshot --memory 4096 || { echo "FAIL boot: guest didn't come up"; exit 1; }
    # No copy and no inner part without the tools (apk-add.sh: the image's
    # index, this host's package cache, 4 tries; t2s-20261119T0726-e436's
    # 300 s ran out on a crawling link, and the inner part had no bash).
    if stic_apk_add bash attr acl libcap-utils python3 e2fsprogs-extra xfsprogs-extra coreutils file; then
        for f in "$BIN/restic-bko" "$BIN/rustic-bko" "${BKO_TESTVM:-$WORK/testvm}/compare/fsmeta.py" "${BKO_TESTVM:-$WORK/testvm}/compare/rt-common.sh" "$H/check-inner.sh"; do
            vm_put "$f" "/root/$(basename "$f")" || echo "FAIL harness-copy: $f"
        done
        T=780 vm_sh 'bash /root/check-inner.sh' 2>&1
    fi
    echo "== end $(date -Is)"
} >"$log" 2>&1
grep -E '^(PASS|FAIL|LIMIT) ' "$log" | { if [[ -n $FILTER ]]; then grep -E "$FILTER"; else cat; fi; } >"$SCR/lines"
cat "$SCR/lines"
python3 - "$SCR/lines" "$LOGS/results.json" "$log" <<'PY'
import json, sys
rows = []
for l in open(sys.argv[1], errors="replace"):
    st, rest = l.rstrip("\n").split(" ", 1)
    need, _, detail = rest.partition(": ")
    rows.append({"status": st, "need": need, "detail": detail})
json.dump({"guest": "alpine325", "log": sys.argv[3], "results": rows}, open(sys.argv[2], "w"), indent=1)
PY
echo "log: $log"
if grep -q '^FAIL ' "$SCR/lines" || ! grep -q '^PASS ' "$SCR/lines"; then exit 1; fi
exit 0
