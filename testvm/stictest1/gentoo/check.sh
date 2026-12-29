#!/usr/bin/env bash
# SticTest1's targeted check for gentoo (Gentoo Linux as the Thinkpad has
# it: glibc, OpenRC, Portage's binary packages; UEFI, GPT with a 1 GiB ESP
# at /efi, a swap partition, LVM vg0 with / ext4 and /home XFS;
# docs/design/gentoo.md).  Based on rocky10-lvm's check, with
# chimera-uefi's fatattr.py for the ESP.  Boots a throwaway overlay
# (vm-run --snapshot) with two spare disks: vdb laid out like the guest's
# disk (GPT: ESPs of the guest's ESP's size, a swap partition, a volume
# group of the rest whose LVs are made and mounted like / and /home), vdc
# for the repositories and logs.  The fixture (fixture.sh) is on an ext4
# LV like /, with an XFS LV like /home and an ESP like /efi mounted inside
# it (the guest's own files from /, /boot and the ESP as real examples),
# each restore target the same, mounted before the restore as BackOtter
# does.  Runs restic->restic, rustic->rustic, restic->rustic,
# rustic->restic, a restore over existing immutable/append-only files and
# FAT attributes with each tool, a backup pair on relatime, the
# cross-file-system case (each tool's snapshot of the ext4 tree restored
# onto an XFS /, judged without ext4's own inode flags), nonroot-inner.sh
# (backup as root, restores as uid 4321) on an ext4 LV, and judges
# (judge.py, fsmeta.py, rt-common.sh's node comparison).  Never a
# whole-disk run: the GPT, PV/VG/LV metadata and boot loader are
# HoltTest1's (a LIMIT here).  gentoo-systemd's check.sh is this one with
# its own guest name; inner.sh, fixture.sh and judge.py read the layout
# from the guest.
#
# Usage: check.sh BIN_DIR PORT PREFIX [NEED_FILTER]
#   BIN_DIR: restic-bko and rustic-bko for Linux (roundN/bin/linux)
# Prints "PASS|FAIL|LIMIT need: detail", writes results.json beside the
# logs (~/backotter-work/stictest1/gentoo/logs/PREFIX-*), exits 0 if
# nothing FAILs.  NEED_FILTER keeps the lines that match it, and every "FAIL
# harness" line: a need that wasn't judged can't pass.  Takes a guest slot and
# a cmp-run.sh reservation itself.
set -u
GUEST=gentoo
here=$(cd "$(dirname "$0")" && pwd)
WORK=$HOME/backotter-work
[[ $# -ge 3 ]] || { echo "usage: check.sh BIN_DIR PORT PREFIX [NEED_FILTER]" >&2; exit 2; }
BIN=$(realpath "$1") PORT=$2 PREFIX=$3 FILTER=${4:-}
if [[ -z ${BKST_INNER:-} ]]; then
    # shellcheck source=/dev/null
    . "${BKO_TESTVM:-$WORK/testvm}/compare/guest-slot.sh"
    slot_take 3 "$(slot_range_here)"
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
cleanup() {  # the RAM the run took (for --reserve), then everything
    ram_used >"$LOGS/ram-used" 2>&1; vm_halt; rm -rf "$S"; rmdir "/mnt/bko-ram/$PREFIX" 2>/dev/null
}
trap cleanup EXIT
# vdb: the guest-like disk (partitions and the volume group); vdc: work.
qemu-img create -q -f qcow2 "$S/stack.qcow2" 26G && qemu-img create -q -f qcow2 "$S/work.qcow2" 8G
VM_BOOT_TIMEOUT=300 vm_boot $GUEST "$PORT" "$S/vm" --snapshot --memory 4096 --cpus 2 \
    --disk "$S/stack.qcow2" --disk "$S/work.qcow2" ||
    { echo "FAIL harness: $GUEST didn't boot"; exit 2; }
T=60 vm_ssh "mkdir -p /root/bk"
for f in "$BIN/restic-bko" "$BIN/rustic-bko" "${BKO_TESTVM:-$WORK/testvm}/compare/fsmeta.py" "${BKO_TESTVM:-$WORK/testvm}/compare/rt-common.sh" \
         "${BKO_TESTVM:-$WORK/testvm}/compare/nonroot-inner.sh" "$here/fixture.sh" "$here/inner.sh" "$here/judge.py" "$here/fatattr.py" "$here/setpriv.py"; do
    vm_put "$f" "/root/bk/$(basename "$f")" || { echo "FAIL harness: copying $f"; exit 2; }
done
T=1500 vm_ssh "bash /root/bk/inner.sh $GUEST" >"$LOGS/check.out" 2>&1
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
