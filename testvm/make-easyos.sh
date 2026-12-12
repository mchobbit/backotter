#!/usr/bin/env bash
# Make the HoltTest1 guest easyos (docs/design/easyos.md, "The easyos
# guest"): EasyOS 7.5.3 as easyos-bootstrap.sh installs it, from the disk
# the QEMU rehearsal left (easyos-bootstrap-qemu.sh's internal.qcow2:
# bootstrapped, booted three times, the marker /root/bko-persist), copied,
# never written.  The user's decision (2026-12-12): in one host's guest
# cache only (czerny's ~/backotter-work/vms/easyos), never in the vm-store
# (no vm-update, no vm-store publish).
#
#   make-easyos.sh INTERNAL_QCOW2 WORK_DIR [PORT]
#
# The rehearsal's keys went with its KEYS_DIR, so the copy is keyed as every
# farm guest is: an id_ed25519 of its own (root's authorized_keys) and a host
# key of its own (only its .pub kept).  The bootstrap wrote root's
# authorized_keys and the fixed host key into the session layer
# (.session/session1, the overlay's upper) as files of their own, so here
# their bytes are replaced in place, offline (vm-mount, its EasyOS tree):
# the same inodes, owners, modes and xattrs, no new entry, no whiteout, no
# copy-up, which is just what a write through the running overlay does to a
# file already in the upper.  (Running the bootstrap again would make
# another install, not the rehearsal's.)  Then one boot of the copy
# (--snapshot: nothing kept) must answer root's SSH with that key and that
# host key alone, and say EasyOS 7.5.3; EasyOS's own poweroff ends it.
#
# Results, in WORK_DIR (refused when WORK_DIR/easyos.qcow2 exists):
#   easyos.qcow2              the guest's disk: 32 GiB, NVMe (the rehearsal's
#                             and the A100's bus: EasyOS's tree path is
#                             /mnt/nvme0n1p2), standalone (no backing file)
#   id_ed25519, .pub          root's SSH key
#   ssh_host_ed25519_key.pub  the guest's host key
#   vm-run-options            --uefi --no-secure-boot --disk-bus nvme --memory 4096
#                             (Limine is unsigned: Secure Boot off, as the
#                             rehearsal's; a fresh store each boot, the
#                             removable path booting: EasyOS needs no entry)
#   make.log                  what was done, the source's SHA-256, the boot's facts
#
# Run as m (sudo -n for vm-mount and vm-umount) on the host, under a
# reservation (cmp-run.sh --reserve 1 5: the boot's 4 GiB, and its
# snapshot in TMPDIR, the RAM disk), with this copy's testvm/.  PORT
# (default a free one) is the boot's SSH port.
set -euo pipefail

die() { echo "make-easyos: $*" >&2; exit 1; }
[[ $# -ge 2 && $# -le 3 ]] || die "usage: make-easyos.sh INTERNAL_QCOW2 WORK_DIR [PORT]"
src=$(realpath "$1") dir=$2 port=${3:-}
T=$(dirname "$(realpath "$0")")
for t in qemu-img qemu-system-x86_64 ssh ssh-keygen sha256sum python3; do command -v $t >/dev/null || die "needs $t"; done
[[ -f $src ]] || die "no $src"
info=$(qemu-img info --output=json "$src") || die "qemu-img can't read $src (a VM running on it?)"
python3 -I -c 'import json, sys; d = json.load(sys.stdin); sys.exit(0 if d["format"] == "qcow2" and "backing-filename" not in d and d["virtual-size"] == 32 << 30 else 1)' <<<"$info" ||
    die "$src isn't a standalone 32 GiB qcow2 (the rehearsal's internal.qcow2)"
mkdir -p "$dir"
cd "$dir"
[[ ! -e easyos.qcow2 ]] || die "$dir/easyos.qcow2 already exists; move it away to make it again"
log=$PWD/make.log
exec > >(tee -a "$log") 2>&1
echo "== $(date -u +%FT%TZ) make-easyos.sh $src"

work=$(mktemp -d "${TMPDIR:-/tmp}/make-easyos.XXXXXX")
mp=$work/mnt qemu_pid=""
cleanup() {
    [[ -z $qemu_pid ]] || kill "$qemu_pid" 2>/dev/null || true
    if mountpoint -q "$mp" 2>/dev/null; then sudo -n "$T/vm-umount" "$mp" >/dev/null 2>&1 || true; fi
    rm -rf "$work"
    rm -f "$PWD/easyos.qcow2.part"
}
trap cleanup EXIT

echo "the source: $(sha256sum <"$src" | cut -d' ' -f1)  $src"
cp --sparse=always "$src" easyos.qcow2.part
umask 077
[[ -e id_ed25519 ]] || ssh-keygen -q -t ed25519 -N '' -C "root@easyos test guest" -f id_ed25519
ssh-keygen -q -t ed25519 -N '' -C easyos -f "$work/hostkey"
cp "$work/hostkey.pub" ssh_host_ed25519_key.pub
umask 022
chmod 644 id_ed25519.pub ssh_host_ed25519_key.pub

echo "== the keys, into the session layer (in place)"
mkdir -m 700 "$mp"
VM_MOUNT_EASYOS_WKG=nvme0n1p2 sudo -n --preserve-env=VM_MOUNT_EASYOS_WKG "$T/vm-mount" "$PWD/easyos.qcow2.part" "$mp" || die "vm-mount of the copy"
u=$(sudo -n sh -c 'ls -d "$1"/mnt/nvme0n1p2/*/.session/session1' sh "$mp") || die "no .session/session1 in the copy's working partition"
[[ $(grep -c . <<<"$u") == 1 ]] || die "more than one .session/session1: $u"
# Each must be a regular file of root's already, in the upper (the bootstrap's).
for f in etc/ssh/ssh_host_ed25519_key:600 etc/ssh/ssh_host_ed25519_key.pub:644 root/.ssh/authorized_keys:600; do
    p=$u/${f%%:*}
    got=$(sudo -n stat -c '%F %a %u:%g' "$p" 2>/dev/null) || die "the session layer has no /${f%%:*} (the bootstrap writes it)"
    [[ $got == "regular file ${f##*:} 0:0" ]] || die "/${f%%:*} in the session layer is $got, not a regular file ${f##*:} root:root"
    echo "    /${f%%:*}: $got, inode $(sudo -n stat -c %i "$p")"
done
sudo -n sh -c 'cat "$1" > "$2"' sh "$work/hostkey" "$u/etc/ssh/ssh_host_ed25519_key"
sudo -n sh -c 'cat "$1" > "$2"' sh "$work/hostkey.pub" "$u/etc/ssh/ssh_host_ed25519_key.pub"
sudo -n sh -c 'cat "$1" > "$2"' sh "$PWD/id_ed25519.pub" "$u/root/.ssh/authorized_keys"
if ! sudo -n cmp -s "$work/hostkey" "$u/etc/ssh/ssh_host_ed25519_key" || ! sudo -n cmp -s id_ed25519.pub "$u/root/.ssh/authorized_keys"; then
    die "the keys didn't land"
fi
for f in etc/ssh/ssh_host_ed25519_key etc/ssh/ssh_host_ed25519_key.pub root/.ssh/authorized_keys; do
    echo "    /$f now: $(sudo -n stat -c '%F %a %u:%g, inode %i' "$u/$f")"
done
sync
sudo -n "$T/vm-umount" "$mp" || die "vm-umount of the copy"

echo "--uefi --no-secure-boot --disk-bus nvme --memory 4096" > vm-run-options

echo "== a boot of the copy (--snapshot), root's SSH with the new keys"
[[ -n $port ]] || port=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
echo "[127.0.0.1]:$port $(cut -d' ' -f1,2 ssh_host_ed25519_key.pub)" > "$work/known_hosts"
gssh=(ssh -q -i id_ed25519 -p "$port" -o BatchMode=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile="$work/known_hosts"
      -o HostKeyAlgorithms=ssh-ed25519 -o ConnectTimeout=5 root@127.0.0.1)
read -ra opts < vm-run-options
t0=$SECONDS
SSH_PORT=$port "$T/vm-run" --snapshot --serial-log "$work/serial.log" "${opts[@]}" "$PWD/easyos.qcow2.part" </dev/null >"$work/vm-run.log" 2>&1 &
qemu_pid=$!
up=""
while ((SECONDS - t0 < 600)); do
    kill -0 "$qemu_pid" 2>/dev/null || { tail -n 5 "$work/vm-run.log"; die "the VM ended before SSH answered"; }
    timeout 15 "${gssh[@]}" true </dev/null 2>/dev/null && { up=$((SECONDS - t0)); break; }
    sleep 2
done
[[ -n $up ]] || die "no SSH with the new key and host key in 600 s"
echo "    SSH $up s after power-on, the host key the new one"
facts=$(timeout 60 "${gssh[@]}" '. /etc/DISTRO_SPECS; echo "$DISTRO_NAME_NORMAL $DISTRO_VERSION"; uname -r; awk "\$2 == \"/\"" /proc/mounts | tail -n 1; cat /root/bko-persist' </dev/null) ||
    die "the facts over SSH"
while IFS= read -r l; do echo "    $l"; done <<<"$facts"
[[ $(head -n 1 <<<"$facts") == "EasyOS 7.5.3" ]] || die "not EasyOS 7.5.3"
timeout 60 "${gssh[@]}" poweroff </dev/null >/dev/null 2>&1 || true
for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
kill -0 "$qemu_pid" 2>/dev/null && die "EasyOS's poweroff didn't end the VM in 120 s"
wait "$qemu_pid" 2>/dev/null || true
qemu_pid=""
mv easyos.qcow2.part easyos.qcow2
echo "== done: $PWD/easyos.qcow2 ($(du -h easyos.qcow2 | cut -f1) on disk), $(sha256sum <easyos.qcow2 | cut -d' ' -f1)"
