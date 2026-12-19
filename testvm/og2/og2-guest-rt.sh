#!/usr/bin/env bash
# OtterGrind2 S3 [bb]'s guest runner (docs/design/ottergrind2.md §4.3): one hostile tree's round
# trips in a guest, each direction in a fresh throwaway boot (`vm-run --snapshot`: every disk
# write thrown away when QEMU exits, §2.31), on vm-lib.sh.  Not run-guest-rt.sh: that one runs
# the fixed OS/roundtrip.sh tree and logs to the shared ~/backotter-work/rt/GUEST (§2.27); this
# one runs og2-plant's tree and writes only into JOBDIR.
#
# Usage: og2-guest-rt.sh GUEST PORT JOBDIR
#   GUEST   the guest (WORK/vms/GUEST), which JOBDIR/rt.env must name too
#   PORT    its SSH port, of og2's 3600-3619, claimed by the caller (og2lib/guestrt.py holds
#           bs2lib's ports.claim flock while this runs)
#   JOBDIR  written by og2lib/guestrt.py: rt.env (below), tree.json, inner.env; each direction's
#           output lands in JOBDIR/DIRECTION/ (out/: the guest's /root/og2/out; vm/: serial and
#           vm-run logs; run.log; status)
#
# rt.env (bash, values quoted by guestrt.py): GUEST_VM, DIRECTIONS ("restic-restic rustic-rustic
# restic-rustic rustic-restic", BACKUP-RESTORE), RESTIC and RUSTIC (the round's binaries for the
# guest's OS, by absolute path: §4 "Tools by absolute path"; a wrapper plant's wrapper, made for
# the guest, with RESTIC_REAL or RUSTIC_REAL the round binary it runs), PLANTER (og2-plant built
# for the guest's OS), INNER (s3/inner.sh), RT_COMMON (compare/rt-common.sh), FSMETA (or empty),
# NBTOOLS (a dir of NetBSD's tools for AlpineBSD, or empty), DISK (the Linux units' extra disk,
# made on the host, or empty), MEMORY (MB), RT_TIMEOUT (s, inner.sh's bound).
#
# Each direction: boot (`vm_boot GUEST PORT ... --snapshot`), VM_PID written to JOBDIR/vm.pid
# (the caller adds it to KEEP/pids: og2-host's stop ends that session), copy in (vm_put: cat over
# ssh), `sh inner.sh BACKUP RESTORE`, the guest's out/ back by tar, vm_halt.  status: 0 ran,
# 10 the boot failed, 11 a copy failed, 12 out/ didn't come back.  Exit 0 (each direction's
# verdict is in its status and out/), 2 bad usage.  INT and TERM halt the guest first.
#
# Needs: what vm-lib.sh needs (qemu-system-x86_64 with KVM, testvm/vm-run, ssh, timeout, ss), tar.

set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
testvm=$(cd "$here/.." && pwd)
WORK=${BKO_WORK:-$HOME/backotter-work}
die() { echo "og2-guest-rt: $*" >&2; exit 2; }
# shellcheck source=../vm-lib.sh
. "$testvm/vm-lib.sh"

[[ $# -eq 3 ]] || { sed -n '8,16p' "$0" >&2; exit 2; }
guest=$1 port=$2 jobdir=$3
[[ $port =~ ^36(0[0-9]|1[0-9])$ ]] || die "port $port is not one of og2's 3600-3619"
[[ -f $jobdir/rt.env && -f $jobdir/tree.json && -f $jobdir/inner.env ]] || die "no rt.env, tree.json or inner.env in $jobdir"
# shellcheck source=/dev/null
. "$jobdir/rt.env"
[[ $GUEST_VM == "$guest" ]] || die "rt.env is for $GUEST_VM, not $guest"
for f in "$RESTIC" "$RUSTIC" "$PLANTER" "$INNER" "$RT_COMMON"; do
    [[ $f == /* && -f $f ]] || die "$f: not an absolute path to a file"
done

trap 'vm_halt' EXIT
trap 'vm_halt; exit 130' INT TERM

put_tool() {  # NAME PATH REAL: the tool (or its wrapper, with the real one beside it)
    if [[ -n $3 ]]; then
        vm_put "$3" "/root/og2/$1.real" || return 1
    fi
    vm_put "$2" "/root/og2/$1"
}

one() {  # BACKUP-RESTORE DIR: its status
    local b=${1%-*} r=${1#*-} d=$2 opts=(--snapshot --memory "${MEMORY:-2048}")
    [[ -n ${DISK:-} ]] && opts+=(--disk "$DISK")
    vm_boot "$guest" "$port" "$d/vm" "${opts[@]}" || return 10
    echo "$VM_PID" >"$jobdir/vm.pid"
    T=120 vm_ssh 'rm -rf /root/og2 && mkdir -p /root/og2/out' || return 11
    put_tool restic-bko "$RESTIC" "${RESTIC_REAL:-}" || return 11
    put_tool rustic-bko "$RUSTIC" "${RUSTIC_REAL:-}" || return 11
    vm_put "$PLANTER" /root/og2/og2-plant || return 11
    vm_put "$INNER" /root/og2/inner.sh 644 || return 11
    vm_put "$RT_COMMON" /root/og2/rt-common.sh 644 || return 11
    vm_put "$jobdir/tree.json" /root/og2/tree.json 644 || return 11
    vm_put "$jobdir/inner.env" /root/og2/inner.env 644 || return 11
    if [[ -n ${FSMETA:-} ]]; then vm_put "$FSMETA" /root/og2/fsmeta.py 644 || return 11; fi
    if [[ -n ${NBTOOLS:-} ]]; then
        tar -C "$NBTOOLS" -cf - . | T=600 vm_ssh 'mkdir -p /root/og2/nbtools && cd /root/og2/nbtools && tar -xf -' ||
            return 11
    fi
    T=120 vm_ssh '/root/og2/restic-bko version; /root/og2/rustic-bko --version' >"$d/out/versions.txt" 2>&1
    T=${RT_TIMEOUT:-1800} vm_ssh "cd /root/og2 && sh ./inner.sh $b $r >out/inner.log 2>&1; echo \$? >out/inner.rc"
    T=600 vm_ssh 'cd /root/og2/out && tar -cf - .' | tar -C "$d/out" -xf - || return 12
    return 0
}

for dir in $DIRECTIONS; do
    case $dir in restic-restic|rustic-rustic|restic-rustic|rustic-restic) ;; *) die "no such direction: $dir" ;; esac
    d=$jobdir/$dir
    rm -rf "$d" && mkdir -p "$d/out"
    echo "== $guest $dir" >&2
    one "$dir" "$d" >"$d/run.log" 2>&1
    echo $? >"$d/status"
    vm_halt
    rm -f "$jobdir/vm.pid"
done
exit 0
