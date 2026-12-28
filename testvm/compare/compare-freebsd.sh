#!/usr/bin/env bash
# Whole-system backup and restore of a FreeBSD test guest with BackOtter's
# restic, and a boot of the result: the FreeBSD counterpart of compare.py.
#
# Usage: compare-freebsd.sh GUEST
#   e.g. compare-freebsd.sh freebsd15        (/ on ZFS)
#        compare-freebsd.sh freebsd15-ufs    (/ on UFS)
#        GUEST_DIR=DIR BKO_WORK=~/backotter-work compare-freebsd.sh midnightbsd41
#   GUEST_DIR: the guest's folder, for one outside vms/: an absolute path to a
#   folder named GUEST (its *.qcow2 and id_ed25519).
#   BKO_WORK: the work folder, when it isn't the one this testvm/ is in (a -wt
#   copy's): vms/ with the rescuer, restic/dist/ and compare-freebsd/ are its.
#
# A Linux host can't write UFS, and restic on Linux skips FreeBSD's ACLs and
# file flags, so the work happens in FreeBSD: the freebsd15-ufs guest stands
# in for a FreeBSD rescue system, with a throwaway overlay on GUEST's disk
# (src.qcow2) and a blank disk (dst.qcow2) attached; freebsd/rescue.sh does
# the rest there.  Then dst.qcow2 is booted on its own and checked over SSH
# with GUEST's key; no answer, or a check cut short, is exit 1.  In
# ~/backotter-work/compare-freebsd/GUEST/: src.qcow2,
# dst.qcow2, rescue.log, results/ (rescue.sh's), boot.log, boot-check.txt.
#
# restic is $RESTIC_BKO_FREEBSD, or else the newest FreeBSD build in
# ~/backotter-work/restic/dist/; it can be BackOtter's rustic instead.  With
# $RESTORE_BKO_FREEBSD, that one restores what $RESTIC_BKO_FREEBSD backed up
# (restic-bko and rustic-bko, the other way round too, read each other's).
# Runs as an ordinary user in the kvm group.

set -euo pipefail

RESCUE=freebsd15-ufs
RESCUE_PORT=2270
BOOT_PORT=2271

here=$(dirname "$(realpath "$0")")
testvm=$(dirname "$here")
work_base=${BKO_WORK:-$(dirname "$testvm")}
die() { echo "compare-freebsd: $*" >&2; exit 1; }
# shellcheck source=../vm-lib.sh
. "$testvm/vm-lib.sh"

[[ $# -eq 1 ]] || die "usage: $0 GUEST"
[[ $work_base == /* ]] || die "BKO_WORK=$work_base: an absolute path"
guest=$1
guest_dir=${GUEST_DIR:-$work_base/vms/$guest}
guest_dir=${guest_dir%/}
[[ $guest_dir == /* && ${guest_dir##*/} == "$guest" ]] || die "GUEST_DIR=$guest_dir: an absolute path to a folder named $guest"
image=$(ls "$guest_dir"/*.qcow2 2>/dev/null | head -n 1) || true
[[ -n $image ]] || die "no disk image in $guest_dir"
rescue_dir=$work_base/vms/$RESCUE
rescue_image=$(ls "$rescue_dir"/*.qcow2 2>/dev/null | head -n 1) || true
[[ -n $rescue_image ]] || die "no rescuer image in $rescue_dir (BKO_WORK names another work folder)"
restic=${RESTIC_BKO_FREEBSD:-$(ls -t "$work_base"/restic/dist/restic-backotter-*-freebsd-amd64 2>/dev/null | head -n 1 || true)}
[[ -x $restic ]] || die "no FreeBSD build of restic: set RESTIC_BKO_FREEBSD, or run build-backotter.sh"
restore_with=${RESTORE_BKO_FREEBSD:-$restic}
work=$work_base/compare-freebsd/$guest
mkdir -p "$work"
cd "$work"

# QEMU's user network accepts the TCP connection at once, so ssh's
# ConnectTimeout bounds the wait for the guest sshd's banner: 30 s
# (VM_SSH_CONNECT_TIMEOUT, as vm-lib.sh's vm_ssh), since FreeBSD's sshd
# (UseDNS yes) looks up 10.0.2.2 first and one lost DNS answer costs it 5 s.
ssh_to() {  # KEY PORT COMMAND...  (LIMIT: seconds, else as long as it takes)
    local key=$1 port=$2; shift 2
    ${LIMIT:+timeout "$LIMIT"} ssh -q -i "$key" -p "$port" -o BatchMode=yes -o StrictHostKeyChecking=no \
        -o UserKnownHostsFile=/dev/null -o ConnectTimeout="${VM_SSH_CONNECT_TIMEOUT:-30}" root@127.0.0.1 "$@"
}
# 5 s tries for the first minute (a try made before the guest's network is up
# waits out its whole ConnectTimeout), the full ConnectTimeout after, as
# vm_boot; about as long in all as 80 tries of 5 s and 3 s apart were.
wait_ssh() {  # KEY PORT, of the VM is_vm named: an answer from another on PORT is none
    local began=$SECONDS ct
    while (( SECONDS - began < 640 )); do
        ct=5; (( SECONDS - began < 60 )) || ct=${VM_SSH_CONNECT_TIMEOUT:-30}
        vm_owns_port && VM_SSH_CONNECT_TIMEOUT=$ct LIMIT=$((ct + 15)) ssh_to "$1" "$2" true 2>/dev/null && return 0
        kill -0 "$VM_PID" 2>/dev/null || return 1
        sleep 3
    done
    return 1
}
# The VM just started (PID) is vm-lib.sh's too: vm_owns_port, vm_sh and vm_halt, which
# powers it off, waits about a minute, and then stops its vm-run and QEMU by PID.
is_vm() { VM_PID=$1 VM_GUEST=$2 VM_PORT=$3 VM_KEY=$4; }   # PID GUEST PORT KEY
trap '[[ -n $VM_PID ]] && kill "$VM_PID" 2>/dev/null; true' EXIT

# --- The rescue system: back up, lay out, restore, compare ------------------------
rm -f src.qcow2 dst.qcow2
qemu-img create -q -f qcow2 -b "$image" -F qcow2 src.qcow2
qemu-img create -q -f qcow2 dst.qcow2 16G
echo "== rescue system ($RESCUE), with $guest as vtbd1 and a blank vtbd2"
SSH_PORT=$RESCUE_PORT "$testvm/vm-run" --ram --serial-log rescue-serial.log "$rescue_image" -- \
    -drive "file=$work/src.qcow2,if=virtio,format=qcow2" \
    -drive "file=$work/dst.qcow2,if=virtio,format=qcow2" </dev/null >/dev/null 2>&1 &
rkey=$rescue_dir/id_ed25519
is_vm $! $RESCUE $RESCUE_PORT "$rkey"
wait_ssh "$rkey" $RESCUE_PORT || die "the rescue system didn't come up; see $work/rescue-serial.log"
scp -q -i "$rkey" -P $RESCUE_PORT -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
    "$restic" "$restore_with" "$here"/freebsd/{rescue,torture,fsmeta}.sh root@127.0.0.1:/root/
ssh_to "$rkey" $RESCUE_PORT "sh /root/rescue.sh /root/$(basename "$restic") /root/$(basename "$restore_with")" 2>&1 |
    tee rescue.log
rm -rf results
scp -q -r -i "$rkey" -P $RESCUE_PORT -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
    root@127.0.0.1:/root/results .
vm_halt

# --- The restored disk, booted on its own ---------------------------------------
# By the guest's /bin/sh, on its stdin: root's login shell may be csh (MidnightBSD's is
# tcsh), which can't parse sh's syntax.  Its last line says that it ran to its end.
echo "== booting the restored disk"
SSH_PORT=$BOOT_PORT "$testvm/vm-run" --ram --serial-log boot.log dst.qcow2 </dev/null >/dev/null 2>&1 &
gkey=$guest_dir/id_ed25519
is_vm $! "$guest" $BOOT_PORT "$gkey"
CHECK_END="-- end of the check"
if wait_ssh "$gkey" $BOOT_PORT; then
    T=300 vm_sh '{
        echo "ssh: OK"; if [ "$(uname)" = MidnightBSD ]; then midnightbsd-version; else freebsd-version; fi; uname -n
        echo "-- file systems"; mount -p | grep -v devfs
        zpool list -H -o name,health 2>/dev/null; bectl list -H 2>/dev/null
        echo "-- base system files FreeBSD installs with schg"; ls -lo /lib/libc.so.* /libexec/ld-elf.so.1 | cut -c1-80
        echo "-- test files"; cd /root/bko-torture && ls -lo flag-* | awk "{print \$5, \$9}"
        getfacl acl-file acl-dir 2>&1 | grep -v "^#"
        lsextattr -q user xattrs; lsextattr -q system xattrs
        echo "-- errors in /var/log/messages"; grep -i "fail\|error" /var/log/messages | tail -n 5
        echo "'"$CHECK_END"'"
        } </dev/null' >boot-check.txt 2>&1 || true
else
    echo "ssh: no answer from the restored system; see $work/boot.log" >boot-check.txt
fi
vm_halt
cat boot-check.txt
[[ $(tail -n 1 boot-check.txt) == "$CHECK_END" ]] ||
    die "the restored system's check didn't run to its end ($work/boot-check.txt)"
