#!/usr/bin/env bash
# Build the mageia10-luks test guest: Mageia 10 with / on LUKS2 (crypt_root)
# behind a plain ext4 /boot, unlocked by systemd in the initramfs (BackShot1's
# family S; docs/design/mageia.md, M7, the finishing plan's F11 route 1).  It
# is installed as BackShot1 installs Mageia on the A100, by
# realworld/mageia-bootstrap.sh --luks on the rescue stick, in QEMU, through
# realworld/mageia-bootstrap-qemu.sh's MAGEIA_GUEST mode; then made a guest
# like make-mageia.sh's mageia10.
#
# Usage: ./make-mageia-luks.sh NAME LIVE_ISO TEST_IMG WORK_DIR
#   e.g. ./make-mageia-luks.sh mageia10-luks /bkoscratch/rebuild-inputs/mageia10/Mageia-10-Live-Xfce-x86_64.iso \
#            /bkoscratch/rebuild-inputs/mageia10-rescue/rescue-test.img vms/mageia10-luks
#
# NAME is the guest, mageia10-luks.  LIVE_ISO is Mageia's Live Xfce ISO
# (mageia-bootstrap.sh checks its pinned SHA-512).  TEST_IMG is a rescue image
# from "make-img.sh --test" (copied, never written).  stick/add-ssh-key.sh is
# taken from ADD_SSH_KEY, else ../stick, else ~/backotter-work/stick (a
# rebuild's fixed copy of testvm/ has no stick/ beside it).  The scratch (the
# stick's copy, the fake backup drive with the ISO, urpmi's cache: ~12 GiB) is
# in TMPDIR, the disk in WORK_DIR; the install VM has 8 GiB of RAM.
#
# The first boot (on uefi-vars.fd itself, console-boot.py typing the
# passphrase at systemd's prompt on the serial console) gives root and
# "tester" one password (the bootstrap leaves root's locked) and makes the
# text boot of mageia10 (GRUB on the serial console too, multi-user.target).
# The check boot boots it alone, as vm-run-options says, with --snapshot, and
# checks it: the firmware's mageia entry, crypt_root from crypttab, the
# initramfs's systemd and crypt, no failed unit but lm_sensors and mdmonitor
# (which fail on every boot of DrakX's own install too).  No package is
# updated here: vm-update's Linux.urpmi does that.
#
# Results, in WORK_DIR:
#   NAME.qcow2            the guest's 32 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" taken after the check boot
#   console-passphrase    crypt_root's passphrase (mode 600, no final newline)
#   uefi-vars.fd          its OVMF variable store, with the mageia entry
#   vm-run-options        "--uefi --no-secure-boot --guest-vars uefi-vars.fd"
#   root-password         the password of root and of "tester" (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root
#   install.log           mageia-bootstrap-qemu.sh's output; bootstrap.log,
#                         mageia-bootstrap.sh's own; install-serial.log, the
#                         rescue stick's serial console
#   first-boot.txt, first-boot-serial.log; check-boot.txt, check-boot-serial.log
#
# Needs: what mageia-bootstrap-qemu.sh does (qemu-system-x86_64 with KVM,
# OVMF, qemu-img, mkfs.xfs, sfdisk, mtools, ssh), openssl, python3.  Runs as
# an ordinary user in the kvm group.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

ISO_NAME=Mageia-10-Live-Xfce-x86_64.iso
BOOT_TIMEOUT=900
USERNAME=tester

here=$(dirname "$(realpath "$0")")
die() { echo "make-mageia-luks: $*" >&2; exit 1; }

[[ $# -eq 4 ]] || die "usage: $0 NAME LIVE_ISO TEST_IMG WORK_DIR"
name=$1
[[ $name == mageia10-luks ]] || die "NAME is mageia10-luks, not '$name'"
[[ -f $2 ]] || die "no such ISO: $2"
[[ ${2##*/} == "$ISO_NAME" ]] || die "the ISO should be $ISO_NAME, not ${2##*/}"
[[ -f $3 ]] || die "no such rescue image: $3"
iso_dir=$(cd "$(dirname "$2")" && pwd) img=$(realpath "$3")
add_key=${ADD_SSH_KEY:-}
if [[ -z $add_key ]]; then
    home=$(getent passwd "$(id -u)" | cut -d: -f6) || home=""
    for f in "$here/../stick/add-ssh-key.sh" "$home/backotter-work/stick/add-ssh-key.sh"; do
        [[ -f $f ]] && { add_key=$f; break; }
    done
fi
[[ -n $add_key && -f $add_key ]] || die "no stick/add-ssh-key.sh (ADD_SSH_KEY names it)"
for t in qemu-system-x86_64 qemu-img mkfs.xfs sfdisk mcopy openssl python3 ssh; do
    command -v $t >/dev/null || die "needs $t"
done
DISK=$name.qcow2
mkdir -p "$4"
cd "$4"
wdir=$(pwd)
[[ -e $DISK ]] && die "$4/$DISK already exists; move it away to rebuild"

work=$(mktemp -d)
qemu_pid=""
cleanup() {
    [[ -n $qemu_pid ]] && kill "$qemu_pid" 2>/dev/null
    chmod -R u+w "$work"; rm -rf "$work"
}
trap cleanup EXIT

free_port() { python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'; }

# --- Install --------------------------------------------------------------------------
echo "Installing through the rescue stick; its output goes to $wdir/install.log"
t0=$(date +%s)
rc=0
MAGEIA_GUEST=$name DISK_DIR=$wdir ADD_SSH_KEY=$add_key \
    bash "$here/realworld/mageia-bootstrap-qemu.sh" --luks "$img" "$iso_dir" "$work/mgq" "$(free_port)" \
    </dev/null >install.log 2>&1 || rc=$?
echo "The install took $(( $(date +%s) - t0 )) s (exit $rc)"
cp "$work/mgq/bootstrap.log" bootstrap.log 2>/dev/null || :
cp "$work/mgq/console-rescue.log" install-serial.log 2>/dev/null || :
[[ $rc == 0 && $(tail -n 1 install.log) == INSTALLED ]] || {
    tail -n 20 install.log >&2
    die "the install failed (exit $rc); see install.log, bootstrap.log and install-serial.log"
}
mv internal.qcow2 "$DISK"
cp "$work/mgq/vars.fd" uefi-vars.fd
install -m 600 "$work/mgq/keys/disk-passphrase" console-passphrase
install -m 600 "$work/mgq/keys/id_ed25519" id_ed25519
install -m 644 "$work/mgq/keys/id_ed25519.pub" id_ed25519.pub
rm -rf "$work/mgq"
umask 077
password=$(openssl rand -base64 18)
printf '%s\n' "$password" >root-password
hash=$(printf '%s' "$password" | openssl passwd -6 -stdin)
umask 022
echo "--uefi --no-secure-boot --guest-vars uefi-vars.fd" >vm-run-options

# --- Boots --------------------------------------------------------------------------
# boot LOG OPTS...: vm-run in the background on a free SSH port, its serial
# console through console-boot.py, until root answers on SSH (else die).
boot() {
    local log=$1; shift
    sport=$(free_port)
    ssh_root=(ssh -q -i id_ed25519 -p "$sport" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null
        -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=30 root@127.0.0.1)
    rm -f "$log"
    SSH_PORT=$sport setsid python3 "$here/console-boot.py" "$log" console-passphrase -- \
        "$here/vm-run" "$@" "$DISK" </dev/null >"$work/vm-run.log" 2>&1 &
    qemu_pid=$!
    local up=no end=$((SECONDS + BOOT_TIMEOUT))
    while ((SECONDS < end)); do
        kill -0 "$qemu_pid" 2>/dev/null || break
        timeout 30 "${ssh_root[@]}" true </dev/null 2>/dev/null && { up=yes; break; }
        sleep 5
    done
    [[ $up == yes ]] || { cat "$work/vm-run.log" >&2; die "the guest never answered on SSH; see $wdir/$log"; }
    grep -aqi 'enter passphrase for disk' "$log" || die "systemd's passphrase prompt never showed on the serial console; see $wdir/$log"
}
off() {
    "${ssh_root[@]}" 'sync; systemctl poweroff' </dev/null 2>/dev/null || :
    for _ in $(seq 60); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 2; done
    kill "$qemu_pid" 2>/dev/null && die "the guest did not power off"
    wait "$qemu_pid" 2>/dev/null || :
    qemu_pid=""
}

echo "First boot, on uefi-vars.fd; the console goes to $wdir/first-boot-serial.log"
boot first-boot-serial.log --uefi --no-secure-boot --guest-vars uefi-vars.fd --discard
# The passwords as hashes on stdin: in no command line, and no quality check.
"${ssh_root[@]}" "useradd -m -c $USERNAME -s /bin/bash $USERNAME && chpasswd -e" \
    < <(printf 'root:%s\n%s:%s\n' "$hash" "$USERNAME" "$hash") || die "couldn't set root's and $USERNAME's password"
# The text boot, as mageia/post-install.sh makes mageia10's.  (The kernel's
# serial console came with the install.)
# As the command, not on stdin, which something in it could read.
setup=$(cat <<'SH'
set -ex
f=/etc/default/grub
sed -i -e '/^GRUB_TERMINAL/d' -e '/^GRUB_SERIAL_COMMAND/d' $f
printf '%s\n' 'GRUB_TERMINAL="console serial"' 'GRUB_SERIAL_COMMAND="serial --unit=0 --speed=115200"' >>$f
cat $f
grub2-mkconfig -o /boot/grub2/grub.cfg
systemctl set-default multi-user.target
id tester; hostname; rpm -qa | wc -l; ip -br addr; cat /etc/shorewall/interfaces
cat /boot/grub2/install.sh; cat /etc/urpmi/urpmi.cfg; systemctl --failed --no-legend || :
SH
)
"${ssh_root[@]}" "$setup" </dev/null >first-boot.txt 2>&1 || die "the first boot's setup failed; see first-boot.txt"
off

echo "Check boot, alone (vm-run-options, --snapshot); the console goes to $wdir/check-boot-serial.log"
read -ra opts <vm-run-options
boot check-boot-serial.log "${opts[@]}" --snapshot
# shellcheck disable=SC2016  # run in the guest
"${ssh_root[@]}" 'set -x; exec 2>&1; systemctl is-system-running --wait; systemctl --failed --no-legend --plain
    uname -r; cat /proc/cmdline; hostname; efibootmgr -v
    findmnt -nvo SOURCE,FSTYPE /; findmnt -nvo SOURCE,FSTYPE /boot; findmnt -nvo SOURCE,FSTYPE /boot/EFI
    cryptsetup status crypt_root; cat /etc/crypttab; lsinitrd -m /boot/initrd-$(uname -r).img
    systemctl get-default; urpmq --list-media active; sed -nE "s/^((root|tester):.{3}).*/\1/p" /etc/shadow' </dev/null >check-boot.txt || :
off
# The passphrase in no log kept here (read by path, never a command line).
leaks=$(grep -laF -f console-passphrase ./*.log ./*.txt || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"
python3 -I "$here/mageia/check_luks_boot.py" check-boot.txt || die "the check boot isn't right; see check-boot.txt"

qemu-img snapshot -c fresh-install "$DISK"
echo "Done: $wdir/$DISK ($(du -h "$DISK" | cut -f1) on disk), snapshot \"fresh-install\""
