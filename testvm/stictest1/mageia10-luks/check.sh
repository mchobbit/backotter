#!/usr/bin/env bash
# SticTest1's targeted check for mageia10-luks (Mageia 10 as BackShot1's
# mageia-bootstrap.sh --luks installs it, make-mageia-luks.sh: UEFI without
# Secure Boot, GRUB 2 as EFI/mageia/grubx64.efi through its NVRAM entry; GPT:
# the ESP at /boot/EFI, an ext4 /boot of its own, LUKS2 crypt_root
# (aes-xts-plain64, crypttab's "none luks") holding ext4 /, plain swap;
# systemd in dracut's initramfs asks for the passphrase on the serial console
# at every boot and vm_boot's console-boot.py types
# vms/mageia10-luks/console-passphrase; docs/design/mageia.md, M7).
# mageia10's check (its check.sh's header has the fixture and the runs) with
# this guest's layout: each root partition holds LUKS2 made with the guest's
# header parameters (elementary8-luks's), opened with a key file, with the
# ext4 like / in it; an ext4 like /boot is mounted inside the backed-up path at
# tree/boot, and the ESP inside that at tree/boot/EFI.  mageia10's fatattr.py,
# nracl.py and judge.py are used from its folder; judge.py here runs that one
# and adds LUKS2, /boot and crypttab; inner.sh is a changed copy of mageia10's.
# Never a whole-disk run: the GPT, LUKS2's header and key slots, the swap, the
# NVRAM entry, the initrd and grub2-install are HoltTest1's (a LIMIT here).
#
# Usage: check.sh BIN_DIR PORT PREFIX [NEED_FILTER]
#   BIN_DIR: restic-bko and rustic-bko for Linux (roundN/bin/linux)
# Prints "PASS|FAIL|LIMIT need: detail", writes results.json beside the
# logs (~/backotter-work/stictest1/mageia10-luks/logs/PREFIX-*), exits 0 if nothing
# FAILs.  Takes a guest slot and a cmp-run.sh reservation itself.
set -u
GUEST=mageia10-luks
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
    # An estimate until a run is measured (ram-used, iolog.sh's rdpeak):
    # mageia10's 4 GiB of RAM disk, and 2 for what is ciphertext through each
    # of the 5 LUKS2 volumes (their headers, and the zeros of the fixture and
    # of the file systems' tables, which a plain disk image needn't hold).
    # 5 GiB of memory: the guest's 4 and 1.
    BKST_INNER=1 HOT_C=90 "$WORK/cmp-run.sh" --reserve 6 5 "$here/check.sh" "$@"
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
# 4 GiB of memory (mageia10's check has 3): each luksFormat and open takes the
# guest's PBKDF memory, up to 1 GiB, beside the page cache.
VM_BOOT_TIMEOUT=300 vm_boot $GUEST "$PORT" "$S/vm" --snapshot --memory 4096 --cpus 2 \
    --disk "$S/stack.qcow2" --disk "$S/work.qcow2" ||
    { echo "FAIL harness: $GUEST didn't boot"; exit 2; }
T=60 vm_ssh "mkdir -p /root/bk"
for f in "$BIN/restic-bko" "$BIN/rustic-bko" "${BKO_TESTVM:-$WORK/testvm}/compare/fsmeta.py" "${BKO_TESTVM:-$WORK/testvm}/compare/rt-common.sh" \
         "${BKO_TESTVM:-$WORK/testvm}/compare/torture.sh" "$here/inner.sh" "$here/judge.py" "$here/../mageia10/fatattr.py" "$here/../mageia10/nracl.py"; do
    vm_put "$f" "/root/bk/$(basename "$f")" || { echo "FAIL harness: copying $f"; exit 2; }
done
vm_put "$here/../mageia10/judge.py" /root/bk/mageia10-judge.py || { echo "FAIL harness: copying mageia10's judge.py"; exit 2; }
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
