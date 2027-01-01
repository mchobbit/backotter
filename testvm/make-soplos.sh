#!/usr/bin/env bash
# REHEARSED: on 2027-01-01, on Copland, it built all six guests below with
# soplos-linux-tyron-2027.01.iso (sha256 653e55bd7186...), each in some 4 to 7
# minutes.  No restore of them has run yet.
#
# Build a private Soplos Linux test guest (docs/design/soplos-support.md,
# section 7), installed on the farm's virtio disk by Soplos's own installer,
# through realworld/soplos-bootstrap-qemu.sh's SOPLOS_GUEST mode.  Not a
# registered guest: it is in no spec.json and no store.
#
#   TEST_IMG=IMG SOPLOS_ISO=FILE SOPLOS_ISO_NAME=NAME SOPLOS_ISO_BYTES=N SOPLOS_ISO_SHA256=SUM \
#   WORK_DIR=DIR ./make-soplos.sh LOADER FIRMWARE PLAIN|LUKS
#
# LOADER is grub, systemd-boot or limine; FIRMWARE uefi or bios.  The six that
# are wanted: grub uefi PLAIN, grub uefi LUKS, grub bios PLAIN, systemd-boot
# uefi LUKS, limine uefi LUKS, limine bios PLAIN.  TEST_IMG is a rescue image
# from "make-img.sh --test"; the Soplos image's facts have no default.  The
# scratch is in TMPDIR, ADD_SSH_KEY as in the rehearsal.
#
# Results, in WORK_DIR (DISK is soplos-LOADER-FIRMWARE-plain|luks.qcow2; give
# WORK_DIR that name less .qcow2, as HoltTest's HT_GUEST_DIR wants it):
#   DISK                 40 GiB (sparse), snapshot "fresh-install" taken after
#                        the check boot
#   uefi-vars.fd         UEFI: its variable store, with the installer's entry
#   vm-run-options       how vm-run boots it
#   console-passphrase   LUKS: the passphrase (mode 600, no final newline)
#   root-password        of root and of "tester" (mode 600)
#   id_ed25519, .pub     logs in as root
#   install.log, bootstrap.log, check-boot.txt, *-serial.log
# A failure leaves WORK_DIR/failed-<time>/, with the rehearsal's logs, facts,
# keys and variables.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin
here=$(cd "$(dirname "$0")" && pwd)
die() { echo "make-soplos: $*" >&2; exit 1; }
[[ $# -eq 3 ]] || die "usage: TEST_IMG=IMG SOPLOS_ISO=FILE SOPLOS_ISO_NAME=NAME SOPLOS_ISO_BYTES=N SOPLOS_ISO_SHA256=SUM WORK_DIR=DIR $0 grub|systemd-boot|limine uefi|bios PLAIN|LUKS"
case $1-$2-$3 in
    grub-uefi-PLAIN|grub-uefi-LUKS|grub-bios-PLAIN|systemd-boot-uefi-LUKS|limine-uefi-LUKS|limine-bios-PLAIN) ;;
    *) die "$1 $2 $3 is none of the six guests" ;;
esac
for v in TEST_IMG SOPLOS_ISO SOPLOS_ISO_NAME SOPLOS_ISO_BYTES SOPLOS_ISO_SHA256 WORK_DIR; do
    [[ -n ${!v:-} ]] || die "$v isn't set; it has no default"
done
[[ -f $TEST_IMG && -f $SOPLOS_ISO ]] || die "no $TEST_IMG or $SOPLOS_ISO"
[[ ${SOPLOS_ISO##*/} == "$SOPLOS_ISO_NAME" ]] || die "the image is ${SOPLOS_ISO##*/}, not $SOPLOS_ISO_NAME"
img=$(realpath "$TEST_IMG") iso=$(realpath "$SOPLOS_ISO")
DISK=soplos-$1-$2-$(tr A-Z a-z <<<"$3").qcow2
mkdir -p "$WORK_DIR"
cd "$WORK_DIR"
wdir=$(pwd)
[[ ! -e $DISK ]] || die "$wdir/$DISK already exists; move it away to rebuild"

work=$(mktemp -d)
qemu_pid=""
cleanup() {
    local rc=$? d
    [[ -z $qemu_pid ]] || kill "$qemu_pid" 2>/dev/null || :
    if ((rc != 0)); then
        d=$wdir/failed-$(date +%Y%m%dT%H%M%S)
        mkdir -m 700 "$d"
        cp -p "$work"/*.log "$work"/sq/*.log "$work"/sq/*.txt "$work"/sq/vars.fd "$d/" 2>/dev/null || :
        cp -rp "$work/sq/keys" "$d/" 2>/dev/null || :
        echo "make-soplos: the failure's logs and keys are in $d" >&2
    fi
    rm -rf "$work"
}
trap cleanup EXIT
free_port() { python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'; }

echo "Installing through the rescue stick; its output goes to $wdir/install.log"
rc=0
SOPLOS_GUEST=1 DISK_DIR=$wdir bash "$here/realworld/soplos-bootstrap-qemu.sh" "$img" "$iso" "$work/sq" "$@" "$(free_port)" </dev/null >install.log 2>&1 || rc=$?
cp "$work/sq/bootstrap.log" bootstrap.log 2>/dev/null || :
cp "$work/sq/console-first.log" first-boot-serial.log 2>/dev/null || :
[[ $rc == 0 && $(tail -n 1 install.log) == INSTALLED ]] || { tail -n 20 install.log >&2; die "the install failed (exit $rc)"; }
mv internal.qcow2 "$DISK"
install -m 600 "$work/sq/keys/id_ed25519" id_ed25519
install -m 644 "$work/sq/keys/id_ed25519.pub" id_ed25519.pub
install -m 600 "$work/sq/keys/tester-password" root-password
options="--q35"
if [[ $2 == uefi ]]; then
    cp "$work/sq/vars.fd" uefi-vars.fd
    options="--uefi --no-secure-boot --guest-vars uefi-vars.fd"
fi
echo "$options --disk-serials BKOSOPTEST --memory 4096" >vm-run-options
wrap=()
if [[ $3 == LUKS ]]; then
    install -m 600 "$work/sq/keys/disk-passphrase" console-passphrase
    wrap=(python3 "$here/console-boot.py" check-boot-serial.log console-passphrase --)
fi

echo "Check boot by vm-run (--snapshot), its console in $wdir/check-boot-serial.log"
sport=$(free_port)
ssh_root=(ssh -q -i id_ed25519 -p "$sport" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null
    -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=30 root@127.0.0.1)
read -ra opts <vm-run-options
out=$work/vm-run.log
[[ $3 == LUKS ]] || out=check-boot-serial.log
SSH_PORT=$sport ${wrap[@]+"${wrap[@]}"} "$here/vm-run" "${opts[@]}" --snapshot "$DISK" </dev/null >"$out" 2>&1 &
qemu_pid=$!
up=no end=$((SECONDS + 900))
while ((SECONDS < end)); do
    kill -0 "$qemu_pid" 2>/dev/null || break
    timeout 30 "${ssh_root[@]}" true </dev/null 2>/dev/null && { up=yes; break; }
    sleep 5
done
[[ $up == yes ]] || die "the guest never answered on SSH; see check-boot-serial.log"
# The image's two units of VirtualBox fail on any other machine (soplos-bootstrap-qemu.sh, boot).
timeout 600 "${ssh_root[@]}" 'exec 2>&1; s=$(systemctl is-system-running --wait); f=$(systemctl --failed --no-legend --plain)
    echo "state: $s"; echo "failed: $f"; uname -r; cat /proc/cmdline; findmnt -R /; lsblk -f; find /boot -type f | sort
    case $s in running|degraded) ;; *) exit 1 ;; esac
    ! echo "$f" | grep -vE "^(vboxadd(-service)?\.service .*)?$" && grep -qx ID=soplos /etc/os-release && [ ! -e /root/tester-password ]' </dev/null >check-boot.txt ||
    { cat check-boot.txt >&2; die "the check boot isn't right"; }
timeout 60 "${ssh_root[@]}" 'sync; systemctl poweroff' </dev/null 2>/dev/null || :
for _ in $(seq 60); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 2; done
kill "$qemu_pid" 2>/dev/null && die "the guest didn't power off"
wait "$qemu_pid" 2>/dev/null || :
qemu_pid=""
if [[ $3 == LUKS ]]; then
    ! grep -laF -f console-passphrase ./*.log ./*.txt || die "the passphrase is in a log (named above)"
fi
qemu-img snapshot -c fresh-install "$DISK"
echo "Done: $wdir/$DISK, snapshot \"fresh-install\""
