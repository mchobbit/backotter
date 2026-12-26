#!/usr/bin/env bash
# Build the deepin25 test guest: deepin 25.3.0 (deepin-desktop-community-
# 25.3.0-amd64.iso, immutable: Roota and _dde_data, deepin-immutable-ctl's
# deployments; docs/design/deepin.md) as deepin's own installer backend lays
# out its "full disk encryption": GPT, p1 ESP, p2 ext4 /boot, p3 LUKS2
# ("System", deepin's usec-full-crypt token) holding one VG with the LVs SWAP,
# Roota and _dde_data; shim and GRUB in EFI/deepin with the installer's NVRAM
# entry; usec-askpass asking for the passphrase through Plymouth, on the
# screen (not the serial console).  It is installed as BackShot1 installs
# deepin on x13, by realworld/deepin-bootstrap.sh --luks on the rescue stick,
# in QEMU, through realworld/deepin-bootstrap-qemu.sh, onto an 80 GiB NVMe
# disk (serial BKODEEPINTEST), which checks the install, its settled boot and
# a third boot past deepin-immutable-cleanup.service; its GUEST_OUT folder,
# the disk as that third boot left it, is the guest.  This wrapper adds only
# the farm's vm-run-options and the fresh-install snapshot: nothing in the
# guest is changed (no text boot, no root password: root logs in by the key;
# lightdm stays the default target), so it is the system x13's BackShot1 run
# restored (docs/design/deepin.md "The run on x13").
#
# Usage: ./make-deepin.sh NAME ISO TEST_IMG WORK_DIR
#   e.g. ./make-deepin.sh deepin25 /bkoscratch/rebuild-inputs/deepin25/deepin-desktop-community-25.3.0-amd64.iso \
#            /bkoscratch/rebuild-inputs/deepin25-rescue/rescue-test.img vms/deepin25
#
# NAME is the guest, deepin25 (osrel.rs takes deepin 25 only).  ISO is
# deepin-desktop-community-25.3.0-amd64.iso (deepin-bootstrap.sh checks its
# pinned sha256).  TEST_IMG is a rescue image from "make-img.sh --test"
# (copied, never written; the guest of 2026-12-14 was installed from
# backotter-live-linux-dev.20261212.cf9c247-amd64.img).  stick/add-ssh-key.sh
# is taken from ADD_SSH_KEY, else ../stick, else ~/backotter-work/stick (a
# rebuild's fixed copy of testvm/ has no stick/ beside it).  The scratch (the
# stick's copy, the fake mybig512 with the 7.2 GB ISO: ~9 GiB) is in TMPDIR;
# the install's NVMe disk (~18 GiB used) and the guest's copy of it (another
# ~18 GiB, the install's then deleted) in WORK_DIR; the install VM has 8 GiB
# of RAM.  The install reaches the network through QEMU's user network
# (openssh-server's debs), so the host must too.  Some 35 minutes.
#
# Results, in WORK_DIR:
#   NAME.qcow2            the guest's 80 GiB NVMe disk (sparse), with a qcow2
#                         snapshot "fresh-install"
#   luks-passphrase       the LUKS passphrase (24 lower-case letters and
#                         digits, mode 600, no final newline), typed on the
#                         keyboard through QEMU's monitor by
#                         omarchy/type-luks-passphrase.py (ht1.sh, compare.py,
#                         vm-update), as usec-askpass asks on the screen
#   uefi-vars.fd          the install's OVMF variable store, with deepin's
#                         entry for \EFI\deepin\shimx64.efi: every boot comes
#                         through it, as x13's (ht1.sh's GVARS)
#   vm-run-options        "--uefi --no-secure-boot --guest-vars uefi-vars.fd
#                         --disk-bus nvme --disk-serials BKODEEPINTEST --vga
#                         virtio --memory 4096": Secure Boot off (the install's
#                         firmware has Secure Boot with an empty store, so off
#                         too, and ht1.sh boots a guest's own store only with
#                         --no-secure-boot); the install's NVMe disk and
#                         serial; its graphics card (on another, dde-daemon
#                         writes grub.cfg and its themes again: deepin.md run
#                         c3, bs1-qemu.py's guest_vga)
#   id_ed25519, .pub      SSH key that logs in as root
#   install.log           deepin-bootstrap-qemu.sh's output; bootstrap.log,
#                         deepin-bootstrap.sh's own; console-*.log, the boots'
#                         serial consoles; facts-*.log, state-*.log
#
# On a failure, WORK_DIR/failed-<time>/ keeps the rehearsal's logs, facts and
# screens; its NVMe disk stays in WORK_DIR (internal.qcow2).
#
# Needs: what deepin-bootstrap-qemu.sh does (qemu-system-x86_64 with KVM,
# OVMF with OVMF_CODE_4M.secboot.fd, qemu-img, mkfs.xfs, sfdisk, ssh,
# ssh-keygen, openssl, python3).  Runs as an ordinary user in the kvm group.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

ISO_NAME=deepin-desktop-community-25.3.0-amd64.iso
RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-bus nvme --disk-serials BKODEEPINTEST --vga virtio --memory 4096"

here=$(dirname "$(realpath "$0")")
die() { echo "make-deepin: $*" >&2; exit 1; }

[[ $# -eq 4 ]] || die "usage: $0 NAME ISO TEST_IMG WORK_DIR"
name=$1
[[ $name == deepin25 ]] || die "NAME is deepin25, not '$name'"
[[ -f $2 ]] || die "no such ISO: $2"
[[ ${2##*/} == "$ISO_NAME" ]] || die "the ISO should be $ISO_NAME, not ${2##*/}"
[[ -f $3 ]] || die "no such rescue image: $3"
iso=$(realpath "$2") img=$(realpath "$3")
add_key=${ADD_SSH_KEY:-}
if [[ -z $add_key ]]; then
    home=$(getent passwd "$(id -u)" | cut -d: -f6) || home=""
    for f in "$here/../stick/add-ssh-key.sh" "$home/backotter-work/stick/add-ssh-key.sh"; do
        [[ -f $f ]] && { add_key=$f; break; }
    done
fi
[[ -n $add_key && -f $add_key ]] || die "no stick/add-ssh-key.sh (ADD_SSH_KEY names it)"
for t in qemu-system-x86_64 qemu-img mkfs.xfs sfdisk openssl python3 ssh ssh-keygen; do
    command -v $t >/dev/null || die "needs $t"
done
DISK=$name.qcow2
mkdir -p "$4"
cd "$4"
wdir=$(pwd)
[[ -e $DISK ]] && die "$4/$DISK already exists; move it away to rebuild"
out=$wdir/guest-out/$name
[[ ! -e $wdir/guest-out ]] || die "$wdir/guest-out is left from an earlier build; move it away first"

work=$(mktemp -d)
keep_evidence() {
    local d f
    d=$wdir/failed-$(date +%Y%m%dT%H%M%S)
    mkdir -p "$d"
    for f in "$work"/dq/*.log "$work"/dq/*.txt "$work"/dq/*.png; do
        if [[ -f $f ]]; then cp -p "$f" "$d/"; fi
    done
    echo "make-deepin: the failure's logs and screens are in $d" >&2
}
cleanup() {
    local rc=$?
    if ((rc != 0)); then keep_evidence || :; fi
    chmod -R u+w "$work"; rm -rf "$work"
}
trap cleanup EXIT

free_port() { python3 -c 'import socket; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", 0)); s.listen(); print(s.getsockname()[1])'; }

# --- Install, its three boots, the guest's folder -----------------------------------
# No experiments (EXPERIMENTS=""): they run on copies and change nothing of
# the guest's folder, which is the disk as the third ("later") boot left it.
echo "Installing through the rescue stick; its output goes to $wdir/install.log"
t0=$(date +%s)
rc=0
EXPERIMENTS="" GUEST_OUT=$out DISK_DIR=$wdir ADD_SSH_KEY=$add_key \
    bash "$here/realworld/deepin-bootstrap-qemu.sh" "$img" "$iso" "$work/dq" "$(free_port)" \
    </dev/null >install.log 2>&1 || rc=$?
echo "The install took $(( $(date +%s) - t0 )) s (exit $rc)"
for f in "$work"/dq/bootstrap.log "$work"/dq/console-*.log "$work"/dq/facts-*.log "$work"/dq/state-*.log; do
    if [[ -f $f ]]; then cp -p "$f" .; fi
done
[[ $rc == 0 && $(tail -n 1 install.log) == PASS ]] || {
    tail -n 20 install.log >&2
    die "the install failed (exit $rc); see install.log, bootstrap.log and console-*.log"
}
for f in "$name.qcow2" uefi-vars.fd id_ed25519 id_ed25519.pub luks-passphrase; do
    [[ -f $out/$f ]] || die "the guest's folder $out has no $f"
done
mv "$out/$name.qcow2" "$DISK"
mv "$out/uefi-vars.fd" "$out/id_ed25519" "$out/id_ed25519.pub" "$out/luks-passphrase" .
rm -f "$out/vm-run-options"
rmdir "$out" "$wdir/guest-out"
echo "$RUN_OPTIONS" >vm-run-options
# The passphrase in no log kept here (read by path, never a command line).
leaks=$(grep -laF -f luks-passphrase ./*.log || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"
# ht1.sh's GV_ENTRY: the store has an entry on a disk partition, which the
# source's and the restored disk's boots must come through.
if command -v virt-fw-vars >/dev/null; then
    virt-fw-vars -i uefi-vars.fd --print 2>/dev/null | grep -qE '^Boot[0-9A-F]{4} .*devpath=Partition\(' ||
        die "uefi-vars.fd has no boot entry on a disk partition (virt-fw-vars --print)"
else
    echo "note: no virt-fw-vars here; uefi-vars.fd's entries not read back"
fi

qemu-img snapshot -c fresh-install "$DISK"
echo "Done: $wdir/$DISK ($(du -h "$DISK" | cut -f1) on disk), snapshot \"fresh-install\""
