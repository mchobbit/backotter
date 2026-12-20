#!/usr/bin/env bash
# The self-test of ht1-lib.sh's snap_hold and snap_save, and of ht1.sh's
# restored_journal: a restored boot without SSH leaves its journal behind;
# and of ht1.sh's port_note, what the guest's port said.
#
#   ht1-snap-test.sh                 a fake QEMU, no VM (any Linux host, any user)
#   sudo ht1-snap-test.sh IMAGE      and then IMAGE (a restored disk with a
#                                    persistent journal, as a FAILed case's
#                                    dst-0.qcow2) booted --snapshot as ht1.sh
#                                    boots it, its journal read back after
#                                    QEMU is gone (HT_SNAP_VM_OPTS: vm-run's
#                                    options for it, as its vm-run-options and
#                                    gvars give them: a SteamOS disk's
#                                    "--uefi --no-secure-boot --uefi-vars FILE
#                                    --disk-bus nvme --memory 4096", FILE copied
#                                    first, as vm-run writes it)
#
# It works in a directory of its own under /bkoscratch/bs2fix (HT_SNAP_DIR
# overrides), removed at the end.  One ok or FAIL line per check; exit 1 if
# any FAILs.
# (eval's checks expand when they run; key, n and HT_MOUNTED are restored_journal's.)
# shellcheck disable=SC2016,SC2034
set -uo pipefail
HERE=$(dirname "$(realpath "$0")")
T=$(dirname "$HERE")
IMAGE=${1:-}
TOP=${HT_SNAP_DIR:-/bkoscratch/bs2fix/ht1-snap-test.$$}
fails=0
chk() { local what=$1; shift; if "$@"; then echo "ok   $what"; else echo "FAIL $what"; fails=$((fails + 1)); fi; }
# shellcheck source=ht1-lib.sh
. "$HERE/ht1-lib.sh"
# ht1.sh's restored_journal, port_note and size_of, as they are there (ht1.sh itself runs a whole case).
eval "$(sed -n '/^restored_journal() {/,/^}/p; /^port_note() {/,/^}/p; /^size_of() {/p' "$HERE/ht1.sh")"
[[ $(type -t restored_journal) == function ]] || { echo "FAIL ht1.sh has no restored_journal"; exit 1; }
[[ $(type -t port_note) == function ]] || { echo "FAIL ht1.sh has no port_note"; exit 1; }
mkdir -p "$TOP" || exit 1
trap 'rm -rf "$TOP"' EXIT

# 1. A fake QEMU (a copy of sleep named qemu-system-x86_64, as ht1-lib-test.sh's)
# that holds R/tmp/vl.XXXXXX open after it is unlinked, as QEMU's -snapshot
# does, and another deleted file that isn't one.
R=$TOP/fake PORT=""
mkdir -p "$R/tmp" "$R/save" "$TOP/qbin"
cp "$(command -v sleep)" "$TOP/qbin/qemu-system-x86_64"
head -c 300000 /dev/urandom > "$R/tmp/vl.Ab3dE9"; cp "$R/tmp/vl.Ab3dE9" "$R/want"
echo other > "$R/tmp/other"
(exec 3<"$R/tmp/vl.Ab3dE9" 4<"$R/tmp/other"; TMPDIR=$R/tmp exec -a "qemu-system-x86_64 -drive file=$R/dst-0.qcow2" "$TOP/qbin/qemu-system-x86_64" 600) </dev/null >/dev/null 2>&1 &
q=$!
for _ in $(seq 50); do grep -q '^qemu-system' "/proc/$q/cmdline" 2>/dev/null && break; sleep 0.1; done
rm -f "$R/tmp/vl.Ab3dE9" "$R/tmp/other"
chk "ht_qemus finds the fake QEMU" test "$(ht_qemus "$R")" == "$q"
snap_hold "$R"
chk "snap_hold holds its one -snapshot file, not the other deleted file" test "${#SNAP_FDS[@]}" == 1
kill "$q"; wait "$q" 2>/dev/null
chk "the fake QEMU is gone" test -z "$(ht_qemus "$R")"
snap_save "$R/save"
chk "snap_save copies it after QEMU is gone" test "${SNAP_FILES[*]}" == "$R/save/snap-0.qcow2"
chk "  byte for byte" cmp -s "$R/want" "$R/save/snap-0.qcow2"
chk "  and closes what snap_hold opened" eval '! ls -l /proc/$$/fd | grep -q "vl\.Ab3dE9"'
chk "  SNAP_FDS emptied" test "${#SNAP_FDS[@]}" == 0

# 2. port_note on a port nothing listens on, one closed at once, one silent,
# and one with an sshd's banner (python3 listeners on free ports).
pn_serve() {  # MODE: a listener (close, silent, banner) for one connection; its port on stdout
    python3 -I -c '
import socket, sys, time
s = socket.socket(); s.bind(("127.0.0.1", 0)); s.listen(1)
print(s.getsockname()[1], flush=True)
c, _ = s.accept()
if sys.argv[1] == "banner": c.sendall(b"SSH-2.0-OpenSSH_10.4\r\n"); time.sleep(5)
if sys.argv[1] == "silent": time.sleep(20)
c.close()' "$1" > "$TOP/pn-$1" &
    for _ in $(seq 50); do [[ -s $TOP/pn-$1 ]] && break; sleep 0.1; done
    cat "$TOP/pn-$1"
}
free=$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
chk "port_note: nothing on the port is QEMU's forward gone" eval '[[ $(port_note "$free") == "port $free: no connection ("*"): QEMU'"'"'s forward is gone" ]]'
p=$(pn_serve close); chk "port_note: closed at once is nothing on the guest's port 22" eval '[[ $(port_note "$p") == "port $p: connected, closed with no banner: nothing in the guest took port 22" ]]'
p=$(pn_serve silent); chk "port_note: silent is a guest that doesn't answer" eval '[[ $(port_note "$p") == "port $p: connected, no SSH banner in 15 s: the guest or its network doesn'"'"'t answer" ]]'
p=$(pn_serve banner); chk "port_note: a banner is an sshd that refused the key" eval '[[ $(port_note "$p") == "port $p: the guest'"'"'s sshd answered (SSH-2.0-OpenSSH_10.4): SSH with the key failed" ]]'
chk "port_note: not a port is not probed" eval '[[ $(port_note x) == "port x: not probed" ]]'
wait

# 3. IMAGE booted as ht1.sh's phase_verify boots a restored disk (vm-run
# --snapshot, TMPDIR=R/tmp), taken down unanswered, its journal read back.
if [[ -n $IMAGE ]]; then
    R=$TOP/real PORT=${HT_SNAP_PORT:-2798} n=1 key=() DST_MP=$TOP/real/mnt HT_MOUNTED=""
    mkdir -p "$R/tmp" "$R/logs" "$DST_MP"
    qemu-img create -q -f qcow2 -F qcow2 -b "$(realpath "$IMAGE")" "$R/dst-0.qcow2"
    dst=("$R/dst-0.qcow2")
    read -ra vopts <<<"${HT_SNAP_VM_OPTS:-}"
    TMPDIR=$R/tmp SSH_PORT=$PORT setsid -f "$T/vm-run" --serial-log "$R/logs/restored-serial.log" --snapshot "${vopts[@]}" "${dst[0]}" </dev/null >"$R/logs/restored-serial.log.vm-run" 2>&1
    for _ in $(seq 180); do grep -aq 'login:' "$R/logs/restored-serial.log" 2>/dev/null && break; sleep 1; done
    sleep 60   # (the guest writes its dirty pages back after 30 s: the journal reaches the disk)
    chk "the restored disk's boot reached a login prompt" grep -aq 'login:' "$R/logs/restored-serial.log"
    snap_hold "$R"
    chk "snap_hold holds QEMU's -snapshot file" test "${#SNAP_FDS[@]}" -ge 1
    # shellcheck disable=SC2046  # PIDs
    kill $(ht_qemus "$R") 2>/dev/null
    for _ in $(seq 30); do [[ -n $(ht_qemus "$R") ]] || break; sleep 1; done
    chk "QEMU ended on TERM" test -z "$(ht_qemus "$R")"
    restored_journal
    chk "restored_journal's note names the journal of the console's boot ($RJ_NOTE)" test "$RJ_NOTE" == logs/restored-journal.txt
    # (SteamOS's journal has no NetworkManager lines: the kernel's NIC rename then.)
    chk "  that boot's journal: systemd started, NetworkManager (or the NIC's rename) too" eval 'grep -q "systemd\[1\]: Startup finished\|systemd\[1\]: Reached target" "$R/logs/restored-journal.txt" && grep -qE "NetworkManager|kernel: .*: renamed from eth0" "$R/logs/restored-journal.txt"'
    chk "  unmounted after (HT_MOUNTED empty, nothing at DST_MP)" eval '[[ -z $HT_MOUNTED ]] && ! mountpoint -q "$DST_MP"'
    chk "  its copies removed" test ! -e "$R/tmp/restored-boot"
    chk "the restored disk unwritten" eval '[[ $(qemu-img info --output=json "${dst[0]}" | python3 -c "import json,sys; print(json.load(sys.stdin)[\"actual-size\"])") -lt 1000000 ]]'
fi
echo "$fails failed"
((fails == 0))
