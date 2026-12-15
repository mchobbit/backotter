#!/usr/bin/env bash
# SticTest1's targeted check for steamos3 (SteamOS 3; docs/design/steamos.md,
# "Tests", S6): never the guest's own system but a scratch disk laid out
# like it.  Boots a throwaway overlay (vm-run --snapshot) with two spare
# NVMe disks: one with the guest's eight GPT partitions (its names, types and
# sizes, home 4 GiB) and one for the repositories, logs and the directories
# above.  The tree is the one every BackOtter tool builds of a SteamOS disk:
# the booted slot's rootfs (btrfs, zstd, its top level read-only), in it its
# var (ext4), efi and esp (vfat) and home (ext4 -O casefold), and the other
# slot's rootfs at var/mnt with its var and efi.  In it: the guest's own
# /etc, /var, /efi and /esp, an /etc overlay upper in each var made through
# overlayfs itself (whiteouts, opaque directories, a redirect, metacopy
# files, every other trusted.overlay.* xattr), +F (casefold) directories and
# a mixed-case tree in home, and the usual checklist.  All of it twice, once
# with each form of the file system labels: Valve's installer's (efi twice,
# var twice) and its system image's (efi-A, efi-B, var-A, var-B).  Runs
# restic->restic, rustic->rustic, restic->rustic, rustic->restic, a restore
# over existing changed files with each tool, a restore broken on purpose
# that judge.py has to catch, and nonroot-inner.sh, and judges (judge.py,
# fsmeta.py).  The restored top level's ro and the compressed sizes are
# measured, not judged (LIMITs: load sets them, S3 and S4); the rest of the
# disk is HoltTest1's, a LIMIT too.
#
# Usage: check.sh BIN_DIR PORT PREFIX [NEED_FILTER]
#   BIN_DIR: restic-bko and rustic-bko for Linux (roundN/bin/linux)
#   STC_FORMS="installer image": the label forms to run (default both)
#   STC_BREAK=rr|uu|ru|ur breaks that direction's restore after it was made,
#   to see the check FAIL (as kdelinux's)
# Prints "PASS|FAIL|LIMIT need: detail", writes results.json beside the
# logs (~/backotter-work/stictest1/steamos3/logs/PREFIX-*), exits 0 if
# nothing FAILs.  Takes a guest slot and a cmp-run.sh reservation itself.
set -u
GUEST=steamos3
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
    # D is an estimate until S6's first run (its ram-samples say): the tree's ~0.5 GiB,
    # two repositories of it and the guest's overlay; M the 4096 MiB guest's RAM plus 1.
    BKST_INNER=1 HOT_C=90 "$WORK/cmp-run.sh" --reserve 4 5 "$here/check.sh" "$@"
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
# The guest-like disk (NVMe serial backotter1), then work (backotter2), both sparse.  --discard: a target made anew gives its room back.
qemu-img create -q -f qcow2 "$S/stack.qcow2" 17G && qemu-img create -q -f qcow2 "$S/work.qcow2" 10G
VM_BOOT_TIMEOUT=400 vm_boot $GUEST "$PORT" "$S/vm" --snapshot --discard --memory 4096 --cpus 2 \
    --disk "$S/stack.qcow2" --disk "$S/work.qcow2" ||
    { echo "FAIL harness: $GUEST didn't boot"; exit 2; }
# The peak while it runs (the RAM disk's share of the reservation), sampled.
( while sleep 20; do ram_used; done >"$LOGS/ram-samples" 2>&1 ) & sampler=$!
T=60 vm_ssh "mkdir -p /root/bk"
for f in "$BIN/restic-bko" "$BIN/rustic-bko" "${BKO_TESTVM:-$WORK/testvm}/compare/fsmeta.py" "${BKO_TESTVM:-$WORK/testvm}/compare/rt-common.sh" \
         "${BKO_TESTVM:-$WORK/testvm}/compare/nonroot-inner.sh" "$here/fixture.sh" "$here/inner.sh" "$here/judge.py" "$here/facts.py" \
         "$here/../vanilla3/gpt.py" "$here/../vanilla3/fatattr.py" "$here/../vanilla3/nodecopy.py"; do
    vm_put "$f" "/root/bk/$(basename "$f")" || { echo "FAIL harness: copying $f"; exit 2; }
done
T=3600 vm_ssh "STC_BREAK=${STC_BREAK:-} STC_FORMS='${STC_FORMS:-installer image}' bash /root/bk/inner.sh" >"$LOGS/check.out" 2>&1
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
