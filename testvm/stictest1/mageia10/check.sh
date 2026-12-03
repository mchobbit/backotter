#!/usr/bin/env bash
# SticTest1's targeted check for mageia10 (Mageia 10: glibc, systemd, rpm
# and urpmi; DrakX's default install under UEFI without Secure Boot (Mageia
# has no signed shim): GRUB 2 as EFI/mageia/grubx64.efi through its NVRAM
# entry, no EFI/BOOT/BOOTX64.EFI.  GPT: the ESP at /boot/EFI (with
# /boot/efi -> EFI), ext4 / (relatime,acl), swap; plain dracut's
# /boot/initrd-K.img; msec, shorewall; no SELinux; docs/design/mageia.md).
# solus49's check (kali's, with the ESP inside the backed-up path: a scratch
# disk laid out from the guest's own `sfdisk -d`, file systems mounted inside
# the backed-up path, each restore target a disk image laid out the same)
# with void-zbm's boot: vm-run-options' --guest-vars, whose NVRAM entry is
# the only way in (--snapshot boots on a copy of the store).
#
# Boots a throwaway overlay (vm-run --snapshot; --uefi --no-secure-boot
# --guest-vars uefi-vars.fd) with two spare disks: vdb laid out like the
# guest's vda, vdc for the repositories, the restore targets and the logs.
# The fixture (inner.sh) is on the ext4 made like / (the guest's features,
# inode and block size, mounted with fstab's options), with the ESP (a FAT
# made in the guest with its ESP's type and geometry, fstab's options) at
# tree/boot/EFI and an ext4 with project quotas and casefolding at
# tree/feat, the guest's own files as real examples (set-id programs, files
# with capabilities, shadow, fstab, /boot's kernels, the current one's
# initrd and System.map, its symlinks, /boot/grub2 with install.sh and
# grubenv, the ESP's EFI/mageia with its FAT attributes, rpm's sqlite
# database, /var/lib/urpmi, /etc/urpmi, /etc/security/msec, /etc/shorewall,
# dracut's drop-ins, tester's home, the journal if kept).  msec's hourly
# cron, crond, anacron and every timer are stopped first, and held to it at
# the end.  Runs restic->restic, rustic->rustic, restic->rustic,
# rustic->restic, a restore over existing immutable/append-only files,
# changed GRUB files and changed FAT attributes with each tool, each tool's
# check --read-data of the other's repository, one non-root run (uid 4321's
# own tree), and judges (judge.py, fsmeta.py, fatattr.py, rt-common.sh's
# node comparison).  Never a whole-disk run: the GPT, the swap, the NVRAM
# entry, the initrd and grub2-install are HoltTest1's (a LIMIT here).
#
# Usage: check.sh BIN_DIR PORT PREFIX [NEED_FILTER]
#   BIN_DIR: restic-bko and rustic-bko for Linux (roundN/bin/linux)
# Prints "PASS|FAIL|LIMIT need: detail", writes results.json beside the
# logs (~/backotter-work/stictest1/mageia10/logs/PREFIX-*), exits 0 if nothing
# FAILs.  Takes a guest slot and a cmp-run.sh reservation itself.
set -u
GUEST=mageia10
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
    # solus49's 4 4 until a mageia10 run is measured (docs/design/mageia.md
    # F14): the same shape, one kernel and initrd and the package database in
    # the source and 4 targets (its ram-used was 3.0 GiB).
    BKST_INNER=1 HOT_C=90 "$WORK/cmp-run.sh" --reserve 4 4 "$here/check.sh" "$@"
    rc=$?
    slot_give
    exit $rc
fi
STC_LOGS=${STC_LOGS:-$WORK/stictest1/$GUEST/logs}
S=/mnt/bko-ram/$PREFIX/$GUEST LOGS=$STC_LOGS/$PREFIX-$(date +%Y%m%d-%H%M%S)
mkdir -p "$S" "$LOGS"
export TMPDIR=$S
# shellcheck source=/dev/null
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
# vdb: the guest-like disk, the guest's vda's size (32 GiB); vdc: work.
qemu-img create -q -f qcow2 "$S/stack.qcow2" 32G && qemu-img create -q -f qcow2 "$S/work.qcow2" 80G
VM_BOOT_TIMEOUT=300 vm_boot $GUEST "$PORT" "$S/vm" --snapshot --memory 3072 --cpus 2 \
    --disk "$S/stack.qcow2" --disk "$S/work.qcow2" ||
    { echo "FAIL harness: $GUEST didn't boot"; exit 2; }
T=60 vm_ssh "mkdir -p /root/bk"
for f in "$BIN/restic-bko" "$BIN/rustic-bko" "${BKO_TESTVM:-$WORK/testvm}/compare/fsmeta.py" "${BKO_TESTVM:-$WORK/testvm}/compare/rt-common.sh" \
         "${BKO_TESTVM:-$WORK/testvm}/compare/torture.sh" "$here/inner.sh" "$here/judge.py" "$here/fatattr.py" "$here/nracl.py"; do
    vm_put "$f" "/root/bk/$(basename "$f")" || { echo "FAIL harness: copying $f"; exit 2; }
done
T=1800 vm_ssh "bash /root/bk/inner.sh" >"$LOGS/check.out" 2>&1
echo "inner exit $?" >>"$LOGS/check.out"
# inner.sh's own tar, else (a timeout) what its logs dir holds so far, with the processes then
T=60 vm_ssh "ps -eo pid,ppid,etime,time,stat,rss,args --forest; free -m; df -m" >"$LOGS/guest-ps.txt" 2>&1
T=300 vm_ssh "if [ -f /root/bk/logs.tar ]; then cat /root/bk/logs.tar; else tar -C /mnt/bkw/logs -cf - .; fi" 2>"$LOGS/tar.err" | tar xf - -C "$LOGS" 2>>"$LOGS/tar.err"
cp "$S/vm/serial.log" "$LOGS/serial.log" 2>/dev/null
grep -E '^(PASS|FAIL|LIMIT) ' "$LOGS/check.out" | { [[ -n $FILTER ]] && grep -E -- "$FILTER" || cat; } | tee "$LOGS/lines.txt"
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
