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
#
# The display tests (docs/design/ui.md, "FreeBSD on Xorg (BSD step 3)"): the
# STEP `screen` stands for xpkgs, launcher, efidisk (bsd-guest.sh's),
# screen-bios and screen-uefi.  They want `pkgs build` before them.  The
# last two run here: bsd-screen.py drives the guest's keyboard, mouse and
# screen through QEMU (RAM_DIR/qmp.sock).  With any of the five the guest
# boots on an overlay file in RAM_DIR instead, RAM_DIR/disk.qcow2: first
# under BIOS (every step but screen-uefi), then, for screen-uefi, the same
# disk again under UEFI, with efidisk's boot disk beside it.  Out:
# RAM_DIR/out/screen-bios and screen-uefi (results.txt, screenshots, the logs).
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
steps=() bios=no uefi=no display=no
for s in "$@"; do
    case $s in
        screen) steps+=(xpkgs launcher efidisk) bios=yes uefi=yes display=yes ;;
        screen-bios) bios=yes display=yes ;;
        screen-uefi) uefi=yes display=yes ;;
        xpkgs | launcher | efidisk) steps+=("$s") display=yes ;;
        *) steps+=("$s") ;;
    esac
done
disk=$img boot=(--snapshot)
if [[ $display == yes ]]; then
    disk=$ram/disk.qcow2
    qemu-img create -q -f qcow2 -b "$img" -F qcow2 "$disk"
    echo "-qmp unix:$ram/qmp.sock,server=on,wait=off" >"$ram/qemu-bios"
    # USB input only, as a recent PC has: no PS/2 controller at all.
    echo "-qmp unix:$ram/qmp.sock,server=on,wait=off -machine i8042=off,vmport=off
        -device qemu-xhci,id=xhci -device usb-kbd,bus=xhci.0 -device usb-mouse,bus=xhci.0" >"$ram/qemu-uefi"
    boot=(--qemu-options "$ram/qemu-bios")
fi
# screen_step bios|uefi: bsd-screen.py on the guest that is up.
screen_step() {
    local v=PASS r=0
    echo "== screen-$1"
    python3 -I -B "$here/bsd-screen.py" "$1" --qmp "$ram/qmp.sock" --port "$port" --key "$key" \
        --out "$ram/out/screen-$1" || r=$?
    [[ $r == 0 ]] || { v="FAIL ($r)"; rc=1; }
    echo "screen-$1: $v" | tee -a "$ram/out/summary.txt"
}
echo "bsd-host: booting $guest ($disk, ${boot[*]}) on port $port"
VM_IMAGE=$disk VM_IMAGE_KEY=$key vm_boot "$guest" "$port" "$ram/out" "${boot[@]}" --cpus 4 --memory 4096
T=60 vm_ssh 'freebsd-version; uname -m'
tar -C "$tree" --exclude=target --exclude=__pycache__ -czf - \
    rescue holt/src/json.rs holt/src/bip39-english.txt holt/src/load/late.rs holt/src/load/exec.rs testvm/rescue rescue-gui |
    T=600 vm_ssh 'rm -rf /tmp/bko /tmp/bko-out && mkdir /tmp/bko && cd /tmp/bko && gzip -dc | tar -xf -'
rc=0
if [[ $display == no || ${#steps[@]} -gt 0 ]]; then
    T=${BSD_STEP_TIMEOUT:-5400} vm_ssh "sh /tmp/bko/rescue-gui/bsd-guest.sh ${steps[*]}" || rc=$?
    T=600 vm_ssh 'cd /tmp && tar -cf - bko-out' | tar -C "$ram/out" --strip-components=1 -xf - || true
fi
[[ $bios == no ]] || screen_step bios
if [[ " ${steps[*]} " == *" efidisk "* ]]; then
    T=300 vm_ssh 'cat /tmp/bko-efi.img' >"$ram/efi.img" || rc=1
fi
if [[ $uefi == yes ]]; then
    if [[ -s $ram/efi.img ]]; then
        vm_halt
        mkdir -p "$ram/out/uefi-boot"
        echo "bsd-host: booting $guest again, under UEFI"
        if VM_IMAGE=$disk VM_IMAGE_KEY=$key vm_boot "$guest" "$port" "$ram/out/uefi-boot" --qemu-options "$ram/qemu-uefi" \
            --uefi --no-secure-boot --disk "$ram/efi.img" --cpus 4 --memory 4096; then
            screen_step uefi
        else
            echo "screen-uefi: FAIL (no boot)" | tee -a "$ram/out/summary.txt"
            rc=1
        fi
    else
        echo "screen-uefi: FAIL (no efidisk step, or it failed)" | tee -a "$ram/out/summary.txt"
        rc=1
    fi
fi
if [[ ${BSD_HOLD:-} == 1 ]]; then
    echo "bsd-host: holding $guest on port $port until $ram/stop exists"
    until [[ -e $ram/stop ]]; do sleep 5; done
fi
exit "$rc"
