#!/usr/bin/env bash
# SticTest1's targeted check for gnomeos51 (GNOME OS 51; docs/design/gnome-os.md,
# "Tests", GN6): never the guest's own system but a scratch disk laid out
# like it.  Boots a throwaway overlay (vm-run --snapshot) with two spare
# disks: vdb with an ESP of the guest's ESP's size (FAT32) and a btrfs made
# as the guest's root (its node size and features), its top level the tree,
# as the guest mounts it at / (subvol=/), the ESP at boot/ in it; vdc for the
# repositories, logs and the directories above.  The tree is the guest's
# physical root: /etc's upper (the guest's own, with its trusted.overlay.*
# marks, the planted whiteout and the opaque directories, and more planted),
# the confext's workdir, the subvolumes load makes (home, srv,
# var/lib/portables, var/lib/machines, var/tmp), the guest's own /var and
# /root, the swap file /swap/default-swap (nocow, 0600, sparse at the 8 GiB
# guest's 33255370752 bytes, its header page the live one's), a home, and
# the usual checklist; on the ESP the guest's own shim, systemd-boot, UKIs
# and loader/ files, a UKI with sysupdate's boot counter (+3) and an addon
# directory.  Runs restic->restic, rustic->rustic, restic->rustic,
# rustic->restic, a restore over existing changed files with each tool, a
# restore broken on purpose that judge.py has to catch, and
# nonroot-inner.sh, and judges (judge.py, fsmeta.py).  The verity /usr
# (the raw A/B slot partitions) and the rest of the disk are whole-disk,
# out of scope here: a LIMIT (HoltTest1 1Obscure, GN7).
#
# Usage: check.sh BIN_DIR PORT PREFIX [NEED_FILTER]
#   BIN_DIR: restic-bko and rustic-bko for Linux (roundN/bin/linux)
#   STC_BREAK=rr|uu|ru|ur breaks that direction's restore after it was made,
#   to see the check FAIL (as kdelinux's)
# Prints "PASS|FAIL|LIMIT need: detail", writes results.json beside the
# logs (~/backotter-work/stictest1/gnomeos51/logs/PREFIX-*), exits 0 if
# nothing FAILs.  Takes a guest slot and a cmp-run.sh reservation itself.
set -u
GUEST=gnomeos51
here=$(cd "$(dirname "$0")" && pwd)
WORK=$HOME/backotter-work
[[ $# -ge 3 ]] || { echo "usage: check.sh BIN_DIR PORT PREFIX [NEED_FILTER]" >&2; exit 2; }
BIN=$(realpath "$1") PORT=$2 PREFIX=$3 FILTER=${4:-}
# cleanup removes the scratch from a RAM disk other sessions share: it has to
# stay inside /mnt/bko-ram/PREFIX.
[[ $PREFIX =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || { echo "check.sh: PREFIX must be a plain name" >&2; exit 2; }
for b in restic-bko rustic-bko; do [[ -x $BIN/$b ]] || { echo "FAIL binaries: no $BIN/$b"; exit 1; }; done
if [[ -z ${BKST_INNER:-} ]]; then
    # shellcheck source=/dev/null
    . "${BKO_TESTVM:-$WORK/testvm}/compare/guest-slot.sh"
    slot_take 3 "$(slot_range_here)"
    # Measured 2026-12-09 (GN6, cinqcent): the RAM disk's peak 2.1 GiB (ram-samples);
    # D 1.1 x that, rounded up; M the 4096 MiB guest's RAM plus 1.
    BKST_INNER=1 HOT_C=90 "$WORK/cmp-run.sh" --reserve 3 5 "$here/check.sh" "$@"
    rc=$?
    slot_give
    exit $rc
fi
STC_LOGS=${STC_LOGS:-$WORK/stictest1/$GUEST/logs}
S=/mnt/bko-ram/$PREFIX/$GUEST LOGS=$STC_LOGS/$PREFIX-$(date +%Y%m%d-%H%M%S)
mkdir -p "$S" "$LOGS"
export TMPDIR=$S
. "${BKO_TESTVM:-$WORK/testvm}/vm-lib.sh"
ram_used() {  # MiB this run holds in the RAM disk: its files and QEMU's --snapshot overlays (deleted, open)
    local p q k=0 f
    desc() { local c; for c in $(pgrep -P "$1"); do echo "$c"; desc "$c"; done; }
    [[ -n ${VM_PID:-} ]] && for p in $VM_PID $(desc "$VM_PID"); do
        [[ $(cat /proc/$p/comm 2>/dev/null) == qemu* ]] || continue
        for f in /proc/$p/fd/*; do
            [[ $(readlink "$f") == "$S"/*" (deleted)" ]] && q=$(stat -L -c '%b*%B' "$f" 2>/dev/null) && k=$((k + q))
        done
    done
    echo "$(( ($(du -sk "$S" | cut -f1) * 1024 + k) >> 20 )) MiB in $S (overlays $((k >> 20)) MiB)"
}
sampler=""
cleanup() {  # the RAM the run took (for --reserve), then everything
    [[ -z $sampler ]] || kill "$sampler" 2>/dev/null
    ram_used >"$LOGS/ram-used" 2>&1; vm_halt; rm -rf "$S"; rmdir "/mnt/bko-ram/$PREFIX" 2>/dev/null
}
trap cleanup EXIT
# vdb: the guest-like disk; vdc: work.  --discard: a target made anew gives its room back.
qemu-img create -q -f qcow2 "$S/stack.qcow2" 9G && qemu-img create -q -f qcow2 "$S/work.qcow2" 8G
VM_BOOT_TIMEOUT=400 vm_boot $GUEST "$PORT" "$S/vm" --snapshot --discard --memory 4096 --cpus 2 \
    --disk "$S/stack.qcow2" --disk "$S/work.qcow2" ||
    { echo "FAIL harness: $GUEST didn't boot"; exit 2; }
# The peak while it runs (the RAM disk's share of the reservation), sampled.
( while sleep 20; do ram_used; done >"$LOGS/ram-samples" 2>&1 ) & sampler=$!
T=60 vm_ssh "mkdir -p /root/bk"
for f in "$BIN/restic-bko" "$BIN/rustic-bko" "${BKO_TESTVM:-$WORK/testvm}/compare/fsmeta.py" "${BKO_TESTVM:-$WORK/testvm}/compare/rt-common.sh" \
         "${BKO_TESTVM:-$WORK/testvm}/compare/nonroot-inner.sh" "$here/fixture.sh" "$here/inner.sh" "$here/judge.py" "$here/facts.py"; do
    vm_put "$f" "/root/bk/$(basename "$f")" || { echo "FAIL harness: copying $f"; exit 2; }
done
T=3600 vm_ssh "STC_BREAK=${STC_BREAK:-} bash /root/bk/inner.sh" >"$LOGS/check.out" 2>&1
echo "inner exit $?" >>"$LOGS/check.out"
kill "$sampler" 2>/dev/null; sampler=""
T=300 vm_ssh "cat /root/bk/logs.tar" 2>"$LOGS/tar.err" | tar xf - -C "$LOGS" 2>>"$LOGS/tar.err"
cp "$S/vm/serial.log" "$LOGS/serial.log" 2>/dev/null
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
if not rows: print("FAIL non-root backup and restore (uid 4321): no verdict: " + open(os.path.join(L, "nonroot.verdict")).read()[:400])
elif bad: print("FAIL non-root backup and restore (uid 4321): " + json.dumps(bad)[:900])
else: print(f"PASS non-root backup and restore (uid 4321): {len(rows)} rows pass (verdict.py judge nonroot)")
PY
grep -E '^(PASS|FAIL|LIMIT) ' "$LOGS/check.out" | { [[ -n $FILTER ]] && grep -E -- "$FILTER" || cat; } | tee "$LOGS/lines.txt"
# The judge prints its lines at its end: one that died leaves none to FAIL.
grep -qx 'inner exit 0' "$LOGS/check.out" ||
    echo "FAIL check ran to its end: $(grep '^inner exit' "$LOGS/check.out") (see $LOGS/check.out)" | tee -a "$LOGS/lines.txt"
python3 - "$LOGS" "$GUEST" >"$LOGS/results.json" <<'PY'
import json, sys, os, re
L = sys.argv[1]
out = []
for l in open(os.path.join(L, "lines.txt")):
    m = re.match(r"(PASS|FAIL|LIMIT) (.*?): (.*)", l.rstrip("\n"))
    if m: out.append({"result": m[1], "need": m[2], "detail": m[3]})
json.dump({"guest": sys.argv[2], "logs": L, "results": out}, sys.stdout, indent=1)
PY
cp "$LOGS/results.json" "$STC_LOGS/results.json"
[[ -s $LOGS/lines.txt ]] || { echo "FAIL harness: no results (see $LOGS/check.out)"; exit 1; }
! grep -q '^FAIL ' "$LOGS/lines.txt"
