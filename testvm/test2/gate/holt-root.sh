#!/usr/bin/env bash
# GateTest2's gate:holt-root layer (testvm/test2/gate/layers.json): bko-holt's
# tests that only root can run, as root in a throwaway guest.  They set up loop
# devices, md, LUKS, LVM, btrfs, overlayfs and a ZFS pool on the running system,
# so gate:holt, which is m's and on the host, ignores them ("root only: ...",
# holt/tests/suite.rs) or skips them (ALSO, below).
#
# Usage (on a KVM host with the guest and the toolchain, as m, from a private
# copy, under ~/backotter-work/cmp-run.sh --reserve 2 4; t2lib/gate.py starts
# it so):
#   holt-root.sh --out DIR [--ram DIR] [--holt DIR]
#   holt-root.sh --list [--holt DIR]
#
#   --out DIR   the layer's results on this host (HOST_ROOT/runs/RUN/gate/holt-root):
#               info.txt; steps.tsv (STEP RC SECS NOTE); build.log; tests.tsv
#               (TARGET TEST: each must run and pass); packages.log; run-TARGET.log
#               and run-TARGET.err (the test binary's output and its standard
#               error, where a test that checks nothing says so); vm/serial.log and
#               vm/vm-run.log
#   --ram DIR   the reserved RAM directory (default /mnt/bko-ram/t2g-holtroot-PID):
#               the build, then the guest's disk writes; made here and removed at
#               the end, however the run ends
#   --holt DIR  the holt tree (default: the copy's, ../../../holt from here)
#   --list      print the test targets that have a root-only test (lib, or
#               tests/NAME.rs's NAME), one a line, and run nothing
#
# Steps:
#   build       cargo test --locked --offline --no-run of those targets, on
#               gate:holt's pinned toolchain, as m; the bko-holt that root_stack
#               drives is built with them.  The binaries then say which of their
#               ignored tests are root only
#   guest       debian13-zfs from vm-run --ram --memory 3072, on a free port of
#               127.0.0.1 (testvm/vm-lib.sh): its image is only read
#   packages    apt-get install -y, in the guest, of what the tests use and it
#               lacks (PKGS), from Debian's mirror
#   run-TARGET  the target's tests, one at a time, with BKO_HOLT_NEED_ROOT=1
#               (a test that isn't root, or lacks a tool, fails) and an ext4 file
#               system of their own as TMPDIR; it ends at 900 s
#
# The guest goes away with the run, whatever ends it: vm_halt powers it off, or
# stops its QEMU by the pid this script started.  t2lib/gate_judge_holt_root.py
# judges the outputs.
#
# Exit: 0 when it ran to its end (the outputs say how the tests went, and
# steps.tsv whether they were built); 2 when it refused (no toolchain, no guest,
# no holt tree); 3 when the guest or its network failed (it didn't boot, got no
# packages, or went away), which says nothing about holt: HARNESS.
#
#   CARGO   the cargo to use (default ~/.cargo/bin/cargo): rustup's proxy

set -u
here=$(cd "$(dirname "$0")" && pwd)
die() { echo "holt-root: $2" >&2; exit "$1"; }
log() { echo "$(date -u '+%H:%M:%S') holt-root: $*"; }

GUEST=debian13-zfs
PKGS="mdadm cryptsetup-bin lvm2 e2fsprogs xfsprogs btrfs-progs dosfstools fdisk zfsutils-linux"
# Not ignored, but skipped where they aren't root (gate_judge_holt.py's SKIPS_OK names them).
ALSO=(load::unflag::tests::kernel_flags_cleared_as_root)

out="" ram="" holt=$here/../../../holt list=""
while [[ $# -gt 0 ]]; do
    case $1 in
        --out) out=${2:-}; shift 2 ;;
        --ram) ram=${2:-}; shift 2 ;;
        --holt) holt=${2:-}; shift 2 ;;
        --list) list=1; shift ;;
        *) die 2 "usage: holt-root.sh --out DIR [--ram DIR] [--holt DIR] | --list [--holt DIR]" ;;
    esac
done
[[ -n $out || -n $list ]] || die 2 "no --out DIR"
[[ -f $holt/Cargo.toml ]] || die 2 "no holt tree at $holt"
holt=$(cd "$holt" && pwd)

ROOT_ONLY='^ *#\[ignore = "root only: '
targets=$(grep -rq "$ROOT_ONLY" "$holt/src" && echo lib
          for f in "$holt"/tests/*.rs; do grep -q "$ROOT_ONLY" "$f" 2>/dev/null && basename "$f" .rs; done)
if [[ -n $list ]]; then echo "$targets"; exit 0; fi
[[ -n $targets ]] || die 2 "no test in $holt is ignored as \"root only: ...\""

tc=${HOLT_RUST_TOOLCHAIN:-1.94.1}        # gate:holt's
cargo=${CARGO:-$HOME/.cargo/bin/cargo}
unset RUSTUP_TOOLCHAIN RUSTC RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER RUSTFLAGS CARGO_ENCODED_RUSTFLAGS \
    CARGO_BUILD_RUSTC CARGO_BUILD_RUSTC_WRAPPER CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER
export RUSTUP_AUTO_INSTALL=0
tc_cargo=$("$cargo" "+$tc" -V 2>/dev/null) || die 2 "no Rust $tc (HOLT_RUST_TOOLCHAIN) through rustup's $cargo"
WORK=$HOME/backotter-work
[[ -f $WORK/vms/$GUEST/$GUEST.qcow2 ]] || die 2 "no guest $GUEST here ($WORK/vms/$GUEST)"
[[ -n $ram ]] || ram=/mnt/bko-ram/t2g-holtroot-$$
# One new directory right under /mnt/bko-ram (the EXIT trap removes it): no "..", no
# deeper path, no dot name such as .reserve.
[[ $ram =~ ^/mnt/bko-ram/[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || die 2 "--ram must be one directory name under /mnt/bko-ram (RAM only): $ram"
mountpoint -q /mnt/bko-ram || die 2 "no /mnt/bko-ram"
[[ ! -e $ram ]] || die 2 "$ram is there already: another run's"

mkdir -p "$out" || die 2 "can't make $out"
rm -rf "$out"/{info.txt,steps.tsv,tests.tsv,build.log,packages.log,vm} "$out"/run-*
mkdir -p "$ram/target" "$ram/tmp" "$ram/vm" "$ram/bin" || die 2 "can't make $ram"
export TMPDIR=$ram/tmp RAM_DIR=$ram/vm PYTHONDONTWRITEBYTECODE=1
unset VM_IMAGE VM_IMAGE_KEY VM_CONSOLE_KEY VM_USER
# shellcheck source=../../vm-lib.sh
. "$here/../../vm-lib.sh"
sampler=""
cleanup() {
    trap '' INT TERM HUP     # the stop's second signal must not cut this short
    vm_halt
    [[ -z $sampler ]] || kill "$sampler" 2>/dev/null
    echo "ram_peak_kib=$(cat "$ram/.peak" 2>/dev/null || echo 0)" >>"$out/info.txt"
    rm -rf "$ram"
}
trap cleanup EXIT
trap 'trap "" INT TERM HUP; exit 130' INT TERM HUP
# The RAM directory's peak, every second (allocated blocks, as tmpfs spends them).
( peak=0; while :; do
      k=$(du -sk "$ram" 2>/dev/null | cut -f1)
      [[ ${k:-0} -gt $peak ]] && { peak=$k; echo "$peak" >"$ram/.peak.new" && mv -f "$ram/.peak.new" "$ram/.peak"; }
      sleep 1
  done ) &
sampler=$!
{
    echo "holt=$holt"
    echo "commit=$(head -n 1 "$holt/../COMMIT" 2>/dev/null)"
    echo "toolchain=$tc"
    echo "cargo=$tc_cargo"
    echo "targets=$(echo $targets)"
    echo "host=$(hostname -s)"
    echo "ram=$ram"
} >"$out/info.txt"
t0=0
start() { log "start $1"; t0=$(date +%s); }
end() {  # STEP RC [NOTE]
    printf '%s\t%s\t%s\t%s\n' "$1" "$2" "$(($(date +%s) - t0))" "${3:-}" >>"$out/steps.tsv"
    log "end $1: exit $2, $(($(date +%s) - t0))s"
}

start build
what=()       # (not T, nor WORK: vm-lib.sh's)
for t in $targets; do if [[ $t == lib ]]; then what+=(--lib); else what+=(--test "$t"); fi; done
(cd "$holt" && CARGO_TARGET_DIR=$ram/target CARGO_TERM_COLOR=never CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=false \
    "$cargo" "+$tc" test --locked --offline --no-run --message-format=json-render-diagnostics "${what[@]}") \
    >"$ram/build.json" 2>"$out/build.log" </dev/null
rc=$?
end build "$rc"
[[ $rc -eq 0 ]] || exit 0       # (the judge's: holt's tests don't build)
while IFS=$'\t' read -r name _ path; do
    case $name in
        lib-*) cp "$path" "$ram/bin/lib" ;;
        test-*) cp "$path" "$ram/bin/${name#test-}" ;;
        bin-bko-holt-program) cp "$path" "$ram/bin/bko-holt" ;;
    esac
done < <(python3 -I "$here/../../holttest1d/holt_e2.py" artifacts "$ram/build.json")
for t in $targets bko-holt; do [[ -x $ram/bin/$t ]] || die 2 "cargo built no $t (holt_e2.py artifacts)"; done
rm -rf "$ram/target" "$ram/build.json"

# What must run: named without --ignored, the ignored tests only print their reasons.
for t in $targets; do
    names=$("$ram/bin/$t" --ignored --list 2>/dev/null | sed -n 's/: test$//p')
    [[ -n $names ]] && "$ram/bin/$t" --exact $names 2>/dev/null </dev/null |
        awk -v t="$t" '$1 == "test" && index($0, " ... ignored, root only: ") { print t "\t" $2 }' >"$ram/names"
    [[ -s $ram/names ]] || die 2 "$t has a root-only test, and its binary names none"
    cat "$ram/names" >>"$out/tests.tsv"
    rm -f "$ram/names"
done
for t in "${ALSO[@]}"; do printf 'lib\t%s\n' "$t" >>"$out/tests.tsv"; done

start guest
port=$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
VM_BOOT_TIMEOUT=300 vm_boot "$GUEST" "$port" "$out/vm" --ram --memory 3072 || die 3 "the guest $GUEST didn't boot"
end guest 0 "port $port"
start packages
T=900 vm_sh "export DEBIAN_FRONTEND=noninteractive LC_ALL=C.UTF-8
need=''
for p in $PKGS; do
    [ \"\$(dpkg-query -W -f='\${db:Status-Status}' \$p 2>/dev/null)\" = installed ] || need=\"\$need \$p\"
done
echo \"to install:\$need\"
[ -n \"\$need\" ] || exit 0
# The guest is thrown away before it boots again: no new initramfs.
f=/etc/initramfs-tools/update-initramfs.conf
[ ! -f \$f ] || sed -i 's/^update_initramfs=.*/update_initramfs=no/' \$f
opts='-q -o Acquire::Retries=3 -o Acquire::http::Timeout=30'
apt-get update \$opts -o APT::Update::Error-Mode=any </dev/null &&
    apt-get install -y \$opts --no-install-recommends \$need </dev/null" >"$out/packages.log" 2>&1
rc=$?
end packages "$rc" "$(sed -n 's/^to install: *//p' "$out/packages.log" | head -n 1)"
[[ $rc -eq 0 ]] || die 3 "the guest got no packages (its network, or Debian's mirror): $(grep '^E: ' "$out/packages.log" | tail -n 1 | cut -c1-110)"
echo "guest=$GUEST: $(vm_ssh 'uname -r; dpkg-query -W -f="zfsutils-linux \${Version}" zfsutils-linux' 2>/dev/null | paste -sd ' ' -)" >>"$out/info.txt"

vm_ssh 'mkdir -p /root/t /mnt/t && truncate -s 2G /root/t/tmp.img && mkfs.ext4 -q -F /root/t/tmp.img && mount -o loop /root/t/tmp.img /mnt/t' ||
    die 3 "the guest took no file system for the tests"
for t in $targets bko-holt; do vm_put "$ram/bin/$t" "/root/t/$t" || die 3 "the guest didn't take $t"; done
for t in $targets; do
    names=$(awk -F'\t' -v t="$t" '$1 == t { printf " %s", $2 }' "$out/tests.tsv")
    [[ -n $names ]] || continue
    start "run-$t"
    T=960 vm_ssh "cd / && PATH=/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C.UTF-8 TMPDIR=/mnt/t BKO_HOLT_BIN=/root/t/bko-holt BKO_HOLT_NEED_ROOT=1 timeout -k 10 900 /root/t/$t --include-ignored --test-threads 1 --exact$names" \
        >"$out/run-$t.log" 2>"$out/run-$t.err" </dev/null
    rc=$?
    end "run-$t" "$rc"
    # (255 is ssh's own; a test binary's is 0 or 101)
    [[ $rc -eq 0 ]] || { [[ $rc -ne 255 ]] && T=60 vm_ssh true 2>/dev/null; } || die 3 "the guest went away in run-$t (exit $rc)"
done
log "done; results in $out"
exit 0
