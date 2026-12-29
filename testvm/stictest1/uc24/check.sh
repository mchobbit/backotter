#!/usr/bin/env bash
# SticTest1's targeted check for uc24 (Ubuntu Core 24, the stock signed
# image installed with no TPM: docs/design/ubuntu-core.md).  Ubuntu Core has
# no root file system of its own: / is the core24 base snap (squashfs), and
# bko backs up the four partitions of the pc gadget at snap-bootstrap's
# mount points, /run/mnt/{ubuntu-seed,ubuntu-boot,ubuntu-save,data}.  The
# scratch disk (vdb) holds that layout once per tree, laid out like the
# guest's own GPT (BIOS Boot, ubuntu-seed with the ESP type, ubuntu-boot,
# ubuntu-save, ubuntu-data, by GPT name): vfat ubuntu-seed with the guest's
# fixed volume ID and FAT geometry, ext4 ubuntu-boot and ubuntu-save with
# the guest's features, and ubuntu-data as LUKS2 like uc24-fde's
# (ubuntu-data-enc: 2 MiB metadata areas, 2.5 MiB of keyslots, the data at
# 7 MiB; keyslot 0 preferred, keyslot 1 a 16-byte "recovery key", and a
# systemd-tpm2-like token) holding ext4 ubuntu-data.  Each tree's four
# roots go into one snapshot, as bko-holt's dump lists them; each restore
# target is made as bko-holt load makes one: the source's header put back
# with luksHeaderRestore and opened by key (no luksFormat), every file
# system made with the source's UUID, label and vfat volume ID.  The fixture
# puts squashfs .snap files (the guest's own and made by mksquashfs) in the
# seed's pool and data's snaps, and the guest's own seed, boot, save and
# data files beside the usual checklist.  Never a whole-disk run, never a
# boot of a restored disk: the GPT, the boot chain and the TPM are
# HoltTest1's (a LIMIT here).
#
# Usage: check.sh BIN_DIR PORT PREFIX [NEED_FILTER]
#   BIN_DIR: restic-bko and rustic-bko for Linux (roundN/bin/linux)
# Prints "PASS|FAIL|LIMIT need: detail", writes results.json beside the
# logs (~/backotter-work/stictest1/uc24/logs/PREFIX-*), exits 0 if
# nothing FAILs.  NEED_FILTER keeps the lines that match it, and every "FAIL
# harness" line: a need that wasn't judged can't pass.  Takes a guest slot and
# a cmp-run.sh reservation itself.
# STC_SCRATCH_DIR (default /mnt/bko-ram) is where its scratch (QEMU's
# --snapshot overlay, the scratch and work disks) goes; outside the RAM
# disk (/bkoscratch, when the RAM disk is taken) it reserves no RAM disk.
# uc24 only: uc24-fde's own disk is never booted here (its TPM state and
# OVMF variables would have to be copies); its LUKS2 layout is made on the
# scratch disk instead.
set -u
GUEST=uc24
here=$(cd "$(dirname "$0")" && pwd)
WORK=$HOME/backotter-work
[[ $# -ge 3 ]] || { echo "usage: check.sh BIN_DIR PORT PREFIX [NEED_FILTER]" >&2; exit 2; }
BIN=$(realpath "$1") PORT=$2 PREFIX=$3 FILTER=${4:-}
SCR=${STC_SCRATCH_DIR:-/mnt/bko-ram}
if [[ -z ${BKST_INNER:-} ]]; then
    # shellcheck source=/dev/null
    . "${BKO_TESTVM:-$WORK/testvm}/compare/guest-slot.sh"
    slot_take 3 "$(slot_range_here)"
    if [[ $SCR == /mnt/bko-ram ]]; then BKST_INNER=1 HOT_C=90 "$WORK/cmp-run.sh" --reserve 5 5 "$here/check.sh" "$@"
    else BKST_INNER=1 HOT_C=90 "$WORK/cmp-run.sh" --reserve 0 6 "$here/check.sh" "$@"; fi
    rc=$?
    slot_give
    exit $rc
fi
STC_LOGS=${STC_LOGS:-$WORK/stictest1/$GUEST/logs}
S=$SCR/$PREFIX/$GUEST LOGS=$STC_LOGS/$PREFIX-$(date +%Y%m%d-%H%M%S)
mkdir -p "$S" "$LOGS"
export TMPDIR=$S
. "${BKO_TESTVM:-$WORK/testvm}/vm-lib.sh"
scr_used() {  # MiB this run holds in its scratch: its files and QEMU's --snapshot overlays (deleted, open)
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
cleanup() {  # the room the run took (for --reserve), then everything
    scr_used >"$LOGS/ram-used" 2>&1; vm_halt; rm -rf "$S"; rmdir "$SCR/$PREFIX" 2>/dev/null
}
trap cleanup EXIT
# vdb: the gadget-like disk (5 sets of its partitions and one ext4 more,
# ~10 GiB, sparse); vdc: work (the repositories, the LUKS2 header files).
qemu-img create -q -f qcow2 "$S/gadget.qcow2" 16G && qemu-img create -q -f qcow2 "$S/work.qcow2" 8G
VM_BOOT_TIMEOUT=400 vm_boot $GUEST "$PORT" "$S/vm" --snapshot --memory 4096 --cpus 2 \
    --disk "$S/gadget.qcow2" --disk "$S/work.qcow2" ||
    { echo "FAIL harness: $GUEST didn't boot"; exit 2; }
T=60 vm_ssh "mkdir -p /root/bk"
for f in "$BIN/restic-bko" "$BIN/rustic-bko" "${BKO_TESTVM:-$WORK/testvm}/compare/fsmeta.py" "${BKO_TESTVM:-$WORK/testvm}/compare/rt-common.sh" \
         "${BKO_TESTVM:-$WORK/testvm}/compare/nonroot-inner.sh" "$here/fixture.sh" "$here/inner.sh" "$here/judge.py" "$here/fatattr.py" \
         "$here/gpt.py" "$here/bkoshim.py" "$here/luksfacts.py"; do
    vm_put "$f" "/root/bk/$(basename "$f")" || { echo "FAIL harness: copying $f"; exit 2; }
done
T=3600 vm_ssh "bash /root/bk/inner.sh $GUEST" >"$LOGS/check.out" 2>&1
rc=$?
echo "inner exit $rc" >>"$LOGS/check.out"
T=300 vm_ssh "cat /root/bk/logs.tar" 2>"$LOGS/tar.err" | tar xf - -C "$LOGS" 2>>"$LOGS/tar.err"
cp "$S/vm/serial.log" "$LOGS/serial.log" 2>/dev/null
# No line yet, not even a FAIL harness: inner.sh never got to its judge (it died, or the
# connection or its time went).  A FAIL, before the non-root run's line, which could PASS alone.
grep -qE '^(PASS|FAIL|LIMIT) ' "$LOGS/check.out" ||
    echo "FAIL harness: no result from the judge (inner exit $rc)" >>"$LOGS/check.out"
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
grep -E '^(PASS|FAIL|LIMIT) ' "$LOGS/check.out" | { [[ -n $FILTER ]] && grep -E -e "$FILTER" -e '^FAIL harness: ' || cat; } | tee "$LOGS/lines.txt"
python3 - "$LOGS" "$GUEST" "$BIN" >"$LOGS/results.json" <<'PY'
import json, sys, os, re
L = sys.argv[1]
out = []
for l in open(os.path.join(L, "lines.txt")):
    m = re.match(r"(PASS|FAIL|LIMIT) (.*?): (.*)", l.rstrip("\n"))
    if m: out.append({"result": m[1], "need": m[2], "detail": m[3]})
json.dump({"guest": sys.argv[2], "bin": sys.argv[3], "logs": L, "results": out}, sys.stdout, indent=1)
PY
cp "$LOGS/results.json" "$STC_LOGS/results.json"
echo "logs: $LOGS"
[[ -s $LOGS/lines.txt ]] || { echo "FAIL harness: no results (see $LOGS/check.out)"; exit 1; }
! grep -q '^FAIL ' "$LOGS/lines.txt"
