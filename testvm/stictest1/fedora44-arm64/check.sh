#!/usr/bin/env bash
# SticTest1's targeted check for fedora44-arm64 (Fedora 44 Server aarch64 on
# Bigfoot, docs/design/arm64.md A5/A6: Anaconda's btrfs autopart, an ESP at
# /boot/efi, XFS /boot and btrfs root with compress=zstd:1, SELinux
# enforcing; no Secure Boot).  Its layout and OS are fedora44-uefi's, so its
# in-guest part is that check's (../fedora44-uefi: fixture.sh, inner.sh,
# judge.py, fatattr.py), run here on aarch64: boots a throwaway overlay
# (vm-run --snapshot) with a spare disk, builds the fixture on fresh btrfs,
# XFS and vfat file systems made like the guest's, and for each runs
# restic->restic, rustic->rustic, restic->rustic, rustic->restic, a restore
# over existing immutable/append-only files with each tool, nonroot-inner.sh
# (backup as root, restores as uid 4321), and judges (judge.py, fsmeta.py,
# rt-common.sh's node comparison).
#
# Usage: check.sh BIN_DIR PORT PREFIX [NEED_FILTER]
#   BIN_DIR: restic-bko and rustic-bko for Linux arm64 (roundN/bin/linux-arm64)
# Prints "PASS|FAIL|LIMIT need: detail", writes results.json beside the
# logs (~/backotter-work/stictest1/fedora44-arm64/logs/PREFIX-*), exits 0 if
# nothing FAILs.  NEED_FILTER keeps the lines that match it, and every "FAIL
# harness" line: a need that wasn't judged can't pass.  Takes a guest slot and
# a cmp-run.sh reservation itself.
# Runs only on an aarch64 host (Bigfoot): the guest and the binaries are arm64.
set -u
here=$(cd "$(dirname "$0")" && pwd)
help=$(cd "$here/../fedora44-uefi" && pwd)   # the in-guest part: fedora44-uefi's
WORK=$HOME/backotter-work
[[ $# -ge 3 ]] || { echo "usage: check.sh BIN_DIR PORT PREFIX [NEED_FILTER]" >&2; exit 2; }
BIN=$(realpath "$1") PORT=$2 PREFIX=$3 FILTER=${4:-}
[[ $(uname -m) == aarch64 ]] || { echo "FAIL harness: fedora44-arm64 is an arm64 guest, and this host is $(uname -m)"; exit 1; }
if [[ -z ${BKST_INNER:-} ]]; then
    # shellcheck source=/dev/null
    . "${BKO_TESTVM:-$WORK/testvm}/compare/guest-slot.sh"
    slot_take 3 "$(slot_range_here)"
    BKST_INNER=1 HOT_C=90 "$WORK/cmp-run.sh" --reserve 4 6 "$here/check.sh" "$@"
    rc=$?
    slot_give
    exit $rc
fi
STC_LOGS=${STC_LOGS:-$WORK/stictest1/fedora44-arm64/logs}
S=/mnt/bko-ram/$PREFIX/fedora44-arm64 LOGS=$STC_LOGS/$PREFIX-$(date +%Y%m%d-%H%M%S)
mkdir -p "$S" "$LOGS"
export TMPDIR=$S
. "${BKO_TESTVM:-$WORK/testvm}/vm-lib.sh"
cleanup() { vm_halt; rm -rf "$S"; rmdir "/mnt/bko-ram/$PREFIX" 2>/dev/null; }
trap cleanup EXIT
qemu-img create -q -f qcow2 "$S/spare.qcow2" 16G
VM_BOOT_TIMEOUT=300 vm_boot fedora44-arm64 "$PORT" "$S/vm" --snapshot --memory 4096 --cpus 2 --disk "$S/spare.qcow2" ||
    { echo "FAIL harness: fedora44-arm64 didn't boot"; exit 2; }
T=60 vm_ssh "mkdir -p /root/bk"
T=60 vm_ssh 'uname -m' >"$LOGS/guest-machine.txt" 2>&1
for f in "$BIN/restic-bko" "$BIN/rustic-bko" "${BKO_TESTVM:-$WORK/testvm}/compare/fsmeta.py" "${BKO_TESTVM:-$WORK/testvm}/compare/rt-common.sh" \
         "${BKO_TESTVM:-$WORK/testvm}/compare/nonroot-inner.sh" "$help/fixture.sh" "$help/inner.sh" "$help/judge.py" "$help/fatattr.py"; do
    vm_put "$f" "/root/bk/$(basename "$f")" || { echo "FAIL harness: copying $f"; exit 2; }
done
T=780 vm_ssh "bash /root/bk/inner.sh" >"$LOGS/check.out" 2>&1
rc=$?
echo "inner exit $rc" >>"$LOGS/check.out"
if [[ $rc -eq 124 ]]; then
    # Out of time: inner.sh still runs in the guest and wrote no logs.tar.  Stop
    # it ([i]: not this command's own line), judge the file system passes it
    # finished, and tar what it logged, so the partial results aren't lost.
    echo "FAIL harness: inner.sh didn't finish within 780 s (partial logs in $LOGS)" >>"$LOGS/check.out"
    T=240 vm_ssh 'pkill -f "bash /root/bk/[i]nner.sh"; pkill -f "[r]estic-bko|[r]ustic-bko|[n]onroot-inner.sh"; sleep 2
        for FS in btrfs xfs vfat; do
            grep -q "^done 0" /mnt/bkw/logs/$FS/status 2>/dev/null || continue
            timeout 60 python3 /root/bk/judge.py /mnt/bkw/logs $FS || echo "FAIL harness: [$FS] judge.py exited $?"
        done
        python3 -c "import tarfile; t = tarfile.open(\"/root/bk/logs.tar\", \"w\"); t.add(\"/mnt/bkw/logs\", arcname=\".\"); t.close()"' >>"$LOGS/check.out" 2>&1
fi
T=300 vm_ssh "cat /root/bk/logs.tar" 2>"$LOGS/tar.err" | tar xf - -C "$LOGS" 2>>"$LOGS/tar.err"
# A file system that no line speaks of wasn't judged (inner.sh's own words for a judge that
# crashed count): a FAIL.  Before the non-root run's line, which says [btrfs] too.
for FS in btrfs xfs vfat; do
    grep -qE "^((PASS|FAIL|LIMIT) |FAIL harness: )\[$FS\] " "$LOGS/check.out" ||
        echo "FAIL harness: [$FS] no result from its judge (inner exit $rc)" >>"$LOGS/check.out"
done
# The non-root run, judged as run-all.sh judges nonroot-rt.sh's log.
nr=$(python3 "${BKO_TESTVM:-$WORK/testvm}/compare/verdict.py" judge nonroot "$LOGS/nonroot.log" --full "$LOGS/nonroot.log" 2>&1)
echo "$nr" >"$LOGS/nonroot.verdict"
python3 - "$LOGS" <<'PY' >>"$LOGS/check.out"
import json, sys, os
L = sys.argv[1]
rows = []
for l in open(os.path.join(L, "nonroot.verdict")):
    try: rows.append(json.loads(l))
    except Exception: pass
bad = [r for r in rows if str(r.get("verdict", r.get("result", ""))).upper() not in ("PASS",)]
if not rows: print("FAIL [btrfs] non-root backup and restore (uid 4321): no verdict: " + open(os.path.join(L, "nonroot.verdict")).read()[:400])
elif bad: print("FAIL [btrfs] non-root backup and restore (uid 4321): " + json.dumps(bad)[:900])
else: print(f"PASS [btrfs] non-root backup and restore (uid 4321): {len(rows)} rows pass (verdict.py judge nonroot)")
PY
grep -qx aarch64 "$LOGS/guest-machine.txt" 2>/dev/null || echo "FAIL guest machine: the guest didn't say aarch64 ($(head -c 200 "$LOGS/guest-machine.txt" 2>/dev/null))" >>"$LOGS/check.out"
grep -E '^(PASS|FAIL|LIMIT) ' "$LOGS/check.out" | { [[ -n $FILTER ]] && grep -E -e "$FILTER" -e '^FAIL harness: ' || cat; } | tee "$LOGS/lines.txt"
python3 - "$LOGS" >"$LOGS/results.json" <<'PY'
import json, sys, os, re
L = sys.argv[1]
out = []
for l in open(os.path.join(L, "lines.txt")):
    m = re.match(r"(PASS|FAIL|LIMIT) (.*?): (.*)", l.rstrip("\n"))
    if m: out.append({"result": m[1], "need": m[2], "detail": m[3]})
json.dump({"guest": "fedora44-arm64", "logs": L, "results": out}, sys.stdout, indent=1)
PY
cp "$LOGS/results.json" "$STC_LOGS/results.json"
[[ -s $LOGS/lines.txt ]] || { echo "FAIL harness: no results (see $LOGS/check.out)"; exit 1; }
! grep -q '^FAIL ' "$LOGS/lines.txt"
