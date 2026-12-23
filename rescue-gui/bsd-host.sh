#!/usr/bin/env bash
# On a KVM farm host, under cmp-run.sh --reserve (bsd-test.sh starts it):
# boot freebsd15's Rust build image on a throwaway --snapshot overlay in
# the RAM dir, copy the tree in, run bsd-guest.sh there, bring its output
# back, power the guest off.
#
#   bsd-host.sh RAM_DIR [STEP ...]
#
# The tree is the repo-shaped copy this script sits in (bsd-test.sh's
# ~/backotter-work/rescue-gui-bsd-wt-TAG, one per run).  Out: RAM_DIR/out (summary.txt,
# each step's log, pkgs.txt, shots/, flow-shots/, the guest's serial log).
# The guest's overlay is in RAM_DIR (vm-run's TMPDIR); the cached image is
# only read.  BSD_GUEST (default freebsd15) names another FreeBSD build
# guest with a -rust image in vms-bko-build (freebsd14).  BSD_HOLD=1 keeps
# the guest up after the steps until RAM_DIR/stop exists (for working in
# it by hand: its port is in RAM_DIR/port).  Its own pid is in
# RAM_DIR/host.pid: bsd-test.sh, interrupted, sends it TERM, and the EXIT
# trap powers the guest off.
set -euo pipefail
ram=${1:?usage: bsd-host.sh RAM_DIR [STEP ...]}
shift
here=$(cd "$(dirname "$0")" && pwd)
tree=$(dirname "$here")
WORK=$HOME/backotter-work
guest=${BSD_GUEST:-freebsd15}
img=$WORK/vms-bko-build/$guest-rust.qcow2 key=$WORK/vms-bko-build/$guest.id_ed25519
[[ -f $img && -f $key ]] || { echo "bsd-host: no $img or $key on $(uname -n)" >&2; exit 2; }
# shellcheck source=../testvm/vm-lib.sh
. "$WORK/testvm/vm-lib.sh"
mkdir -p "$ram/out"
echo $$ >"$ram/host.pid"
export TMPDIR=$ram
# A free port for the guest's ssh (vm_boot refuses one that is taken).
port=
for p in $(seq 2960 2999); do
    [[ -n $(ss -Hltn "sport = :$p" 2>/dev/null) ]] || { port=$p; break; }
done
[[ -n $port ]] || { echo "bsd-host: no free port in 2960-2999" >&2; exit 1; }
echo "$port" >"$ram/port"
trap vm_halt EXIT
echo "bsd-host: booting $guest ($img, -snapshot) on port $port"
VM_IMAGE=$img VM_IMAGE_KEY=$key vm_boot "$guest" "$port" "$ram/out" --snapshot --cpus 4 --memory 4096
T=60 vm_ssh 'freebsd-version; uname -m'
tar -C "$tree" --exclude=target --exclude=__pycache__ -czf - \
    rescue holt/src/json.rs holt/src/bip39-english.txt testvm/rescue rescue-gui |
    T=600 vm_ssh 'rm -rf /tmp/bko /tmp/bko-out && mkdir /tmp/bko && cd /tmp/bko && gzip -dc | tar -xf -'
rc=0
T=${BSD_STEP_TIMEOUT:-5400} vm_ssh "sh /tmp/bko/rescue-gui/bsd-guest.sh $*" || rc=$?
T=600 vm_ssh 'cd /tmp && tar -cf - bko-out' | tar -C "$ram/out" --strip-components=1 -xf - || true
if [[ ${BSD_HOLD:-} == 1 ]]; then
    echo "bsd-host: holding $guest on port $port until $ram/stop exists"
    until [[ -e $ram/stop ]]; do sleep 5; done
fi
exit "$rc"
