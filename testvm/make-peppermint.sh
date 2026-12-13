#!/usr/bin/env bash
# Build the peppermint test guest: Peppermint OS's Devuan edition (Devuan 6
# excalibur, Xfce, runit as init) laid out as its Calamares 3.3.14 does
# "Erase disk" with "Encrypt system" and runit ticked: GPT, a 300 MiB ESP
# (GPT name EFI) at /boot/efi, then one LUKS1 volume (GPT name root) holding
# an ext4 / with /boot in it, no swap; crypttab "luks-U UUID=U
# /crypto_keyfile.bin luks,keyscript=/bin/cat", the key file in the
# initramfs, GRUB_ENABLE_CRYPTODISK=y, shim and GRUB at the removable path
# EFI/BOOT only (pep-grub-tool's grub-install --removable: no NVRAM entry),
# so GRUB asks for the passphrase at every boot and nothing else does
# (docs/design/peppermint.md).  It is installed as BackShot1 installs
# Peppermint on the Thinkpad, by realworld/peppermint-bootstrap.sh on the
# rescue stick, in QEMU, through realworld/peppermint-bootstrap-qemu.sh's
# PEPPERMINT_GUEST mode, onto the farm's virtio disk; then made a farm guest.
#
# Usage: ./make-peppermint.sh NAME ISO TEST_IMG WORK_DIR
#   e.g. ./make-peppermint.sh peppermint /bkoscratch/rebuild-inputs/peppermint/peppermint_devuan-amd64.iso \
#            /bkoscratch/rebuild-inputs/peppermint-rescue/rescue-test.img vms/peppermint
#
# NAME is the guest, peppermint (Peppermint names no release: the ISO has no
# version, os-release no VERSION_ID).  ISO is peppermint_devuan-amd64.iso
# (peppermint-bootstrap.sh checks its pinned size and SHA-512).  TEST_IMG is
# a rescue image from "make-img.sh --test" (copied, never written).
# stick/add-ssh-key.sh is taken from ADD_SSH_KEY, else ../stick, else
# ~/backotter-work/stick (a rebuild's fixed copy of testvm/ has no stick/
# beside it).  The scratch (the stick's copy, the fake backup drive with the
# ISO: ~5 GiB) is in TMPDIR, the disk in WORK_DIR; the install VM has 8 GiB
# of RAM.  The install reaches Devuan's archive through QEMU's user network
# (cryptsetup-initramfs, runit-init, openssh-server), so the host must too.
#
# The installer's first boot (the disk alone, console-boot.py typing the
# passphrase at GRUB's prompt, which OVMF's console puts on the serial port)
# runs the farm's setup: root and "tester" one password (the bootstrap
# leaves root's locked and gives tester a random one, whose
# /root/tester-password goes), and the kernel's console on the serial port
# too: GRUB_CMDLINE_LINUX_DEFAULT keeps the installer's words ("quiet
# splash") and gets "console=tty0 console=ttyS0,115200n8" after them, so the
# serial log shows Linux and runit's stage 1, then getty-run's ttyS0 login
# prompt.  Nothing else changes: runit stays PID 1, lightdm and Xfce stay
# (runit has no text target to pick), the initramfs still opens the volume
# with /crypto_keyfile.bin, and GRUB still asks at every boot, which
# console-boot.py answers with console-passphrase (vm_boot, compare.py,
# vm-update, HoltTest).  root's SSH key is the rehearsal's id_ed25519 (key
# only, as the bootstrap sets sshd); the host key the rehearsal's fresh one.
# The check boot boots it alone, as vm-run-options says, with --snapshot, and
# checks it.  No package is updated here: vm-update's Linux.apt does that.
#
# Results, in WORK_DIR:
#   NAME.qcow2            the guest's 32 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" taken after the check boot
#   console-passphrase    the LUKS passphrase GRUB asks for (mode 600, no
#                         final newline)
#   vm-run-options        "--uefi --no-secure-boot --disk-serials BKOPEPTEST
#                         --memory 4096": Secure Boot off, as on the Thinkpad;
#                         a fresh variable store at each boot, as the
#                         installer made no NVRAM entry (the firmware's own
#                         entry for the disk finds EFI/BOOT/BOOTX64.EFI), so
#                         no uefi-vars.fd; the install disk's serial, so that
#                         any by-id name the install recorded (pep-grub-tool's
#                         grub-mkdevicemap) stays right
#   root-password         the password of root and of "tester" (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root
#   install.log           peppermint-bootstrap-qemu.sh's output; bootstrap.log,
#                         peppermint-bootstrap.sh's own; install-serial.log, the
#                         rescue stick's serial console; first-boot-serial.log,
#                         the installed disk's first boot; guest-setup.log
#   check-boot.txt, check-boot-serial.log
#
# Needs: what peppermint-bootstrap-qemu.sh does (qemu-system-x86_64 with KVM,
# OVMF, qemu-img, mkfs.xfs, sfdisk, ssh, ssh-keygen, openssl, python3).
# Runs as an ordinary user in the kvm group.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

ISO_NAME=peppermint_devuan-amd64.iso
BOOT_TIMEOUT=900
USERNAME=tester
# The farm's words after the installer's GRUB_CMDLINE_LINUX_DEFAULT.
KARGS="console=tty0 console=ttyS0,115200n8"
# --disk-serials: the disk keeps the serial it was installed with (as
# kubuntu2604 and aeon do).  No --guest-vars: the installer's grub-install
# --removable made no NVRAM entry, so a fresh store boots it as the Thinkpad's.
RUN_OPTIONS="--uefi --no-secure-boot --disk-serials BKOPEPTEST --memory 4096"

here=$(dirname "$(realpath "$0")")
die() { echo "make-peppermint: $*" >&2; exit 1; }

# setup_script HASH: the first boot's setup, run as root by bash -s (the
# password's hash in it, never on a command line).
setup_script() {
    printf 'HASH=%q KARGS=%q USERNAME=%q\n' "$1" "$KARGS" "$USERNAME"
    cat <<'SH'
set -euo pipefail
printf 'root:%s\n%s:%s\n' "$HASH" "$USERNAME" "$HASH" | chpasswd -e
unset HASH
rm -f /root/tester-password
f=/etc/default/grub
cur=$(sed -n 's/^GRUB_CMDLINE_LINUX_DEFAULT="\(.*\)"$/\1/p' $f)
[ -n "$cur" ] || { echo "no GRUB_CMDLINE_LINUX_DEFAULT=\"...\" line in $f"; exit 1; }
case " $cur " in
    *" $KARGS "*) ;;
    *) sed -i "s|^GRUB_CMDLINE_LINUX_DEFAULT=\".*\"\$|GRUB_CMDLINE_LINUX_DEFAULT=\"$cur $KARGS\"|" $f ;;
esac
grep -E '^GRUB_' $f
grep -qx GRUB_ENABLE_CRYPTODISK=y $f || { echo "$f lost GRUB_ENABLE_CRYPTODISK=y"; exit 1; }
update-grub 2>&1 | tail -n 3
grep -q -- "$KARGS" /boot/grub/grub.cfg || { echo "grub.cfg hasn't the serial console"; exit 1; }
grep -qE '^[[:space:]]*cryptomount -u ' /boot/grub/grub.cfg || { echo "grub.cfg has no cryptomount"; exit 1; }
! grep -qE '^[[:space:]]*(menuentry|submenu) .*\(on /dev/' /boot/grub/grub.cfg || { echo "grub.cfg names another system"; exit 1; }
id "$USERNAME"; hostname
SH
}

[[ $# -eq 4 ]] || die "usage: $0 NAME ISO TEST_IMG WORK_DIR"
name=$1
[[ $name == peppermint ]] || die "NAME is peppermint, not '$name'"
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

work=$(mktemp -d)
qemu_pid=""
cleanup() {
    [[ -n $qemu_pid ]] && kill "$qemu_pid" 2>/dev/null
    chmod -R u+w "$work"; rm -rf "$work"
}
trap cleanup EXIT

free_port() { python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'; }

umask 077
password=$(openssl rand -base64 18)
printf '%s\n' "$password" >root-password
hash=$(printf '%s' "$password" | openssl passwd -6 -stdin)
setup_script "$hash" >"$work/setup.sh"
umask 022

# --- Install, and the first boot's setup ---------------------------------------------
echo "Installing through the rescue stick; its output goes to $wdir/install.log"
t0=$(date +%s)
rc=0
PEPPERMINT_GUEST=$name PEPPERMINT_GUEST_SETUP=$work/setup.sh DISK_DIR=$wdir ADD_SSH_KEY=$add_key \
    bash "$here/realworld/peppermint-bootstrap-qemu.sh" "$img" "$iso" "$work/pq" "$(free_port)" \
    </dev/null >install.log 2>&1 || rc=$?
echo "The install took $(( $(date +%s) - t0 )) s (exit $rc)"
cp "$work/pq/bootstrap.log" bootstrap.log 2>/dev/null || :
cp "$work/pq/console-rescue.log" install-serial.log 2>/dev/null || :
cp "$work/pq/console-peppermint.log" first-boot-serial.log 2>/dev/null || :
cp "$work/pq/guest-setup.log" guest-setup.log 2>/dev/null || :
[[ $rc == 0 && $(tail -n 1 install.log) == INSTALLED ]] || {
    tail -n 20 install.log >&2
    die "the install failed (exit $rc); see install.log, bootstrap.log, install-serial.log, first-boot-serial.log and guest-setup.log"
}
mv internal.qcow2 "$DISK"
install -m 600 "$work/pq/keys/disk-passphrase" console-passphrase
install -m 600 "$work/pq/keys/id_ed25519" id_ed25519
install -m 644 "$work/pq/keys/id_ed25519.pub" id_ed25519.pub
rm -rf "$work/pq"
echo "$RUN_OPTIONS" >vm-run-options

# --- The check boot -----------------------------------------------------------------
# vm-run in the background on a free SSH port, its serial console through
# console-boot.py, until root answers on SSH (else die).
echo "Check boot, alone (vm-run-options, --snapshot); the console goes to $wdir/check-boot-serial.log"
sport=$(free_port)
ssh_root=(ssh -q -i id_ed25519 -p "$sport" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null
    -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=30 root@127.0.0.1)
read -ra opts <vm-run-options
t0=$SECONDS
SSH_PORT=$sport setsid python3 "$here/console-boot.py" check-boot-serial.log console-passphrase -- \
    "$here/vm-run" "${opts[@]}" --snapshot "$DISK" </dev/null >"$work/vm-run.log" 2>&1 &
qemu_pid=$!
up=no end=$((SECONDS + BOOT_TIMEOUT))
while ((SECONDS < end)); do
    kill -0 "$qemu_pid" 2>/dev/null || break
    timeout 30 "${ssh_root[@]}" true </dev/null 2>/dev/null && { up=yes; break; }
    sleep 5
done
[[ $up == yes ]] || { cat "$work/vm-run.log" >&2; die "the guest never answered on SSH; see $wdir/check-boot-serial.log"; }
echo "root's SSH answered $((SECONDS - t0)) s after power-on"
grep -aqi 'enter passphrase for' check-boot-serial.log ||
    die "GRUB's passphrase prompt never showed on the serial console; see $wdir/check-boot-serial.log"
# The login prompt can come a moment after sshd's.
for _ in $(seq 30); do grep -aqE "(^|[^[:alnum:]])$name login:" check-boot-serial.log && break; sleep 2; done
grep -aqE "(^|[^[:alnum:]])$name login:" check-boot-serial.log ||
    die "no login prompt on ttyS0 in the serial console; see $wdir/check-boot-serial.log"
# shellcheck disable=SC2016  # run in the guest
timeout 600 "${ssh_root[@]}" 'exec 2>&1; fail=0
    t() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }
    mountpoint -q /sys/firmware/efi/efivars || mount -t efivarfs efivarfs /sys/firmware/efi/efivars
    uname -r; cat /proc/cmdline; cat /proc/1/comm; efibootmgr -v | grep -Ev "^ +(dp|data):"
    findmnt -R /; swapon --show; grep -v "^#" /etc/fstab; grep -v "^#" /etc/crypttab; lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL
    sv status /etc/service/* 2>&1
    t "PID 1 is runit" "[ \"\$(cat /proc/1/comm)\" = runit ]"
    t "hostname peppermint" "[ \"\$(hostname)\" = peppermint ]"
    t "the command line: the installer'"'"'s words, then the serial console; no cryptdevice=" "grep -qE \"quiet splash console=tty0 console=ttyS0,115200n8( |\\\$)\" /proc/cmdline && ! grep -q cryptdevice= /proc/cmdline"
    t "/ is ext4 on /dev/mapper/luks-<UUID> of vda2 (LUKS1), the ESP vda1 at /boot/efi" "[ \"\$(findmnt -no FSTYPE /)\" = ext4 ] && [ \"\$(findmnt -no SOURCE /)\" = /dev/mapper/luks-\$(cryptsetup luksUUID /dev/vda2) ] && cryptsetup luksDump /dev/vda2 | grep -qE \"^Version:\\s*1\\\$\" && [ \"\$(findmnt -no SOURCE /boot/efi)\" = /dev/vda1 ]"
    t "crypttab: the installer'"'"'s line, the key file in it" "grep -v \"^#\" /etc/crypttab | grep -qE \"^luks-([0-9a-f-]{36}) +UUID=\\1 +/crypto_keyfile.bin +luks,keyscript=/bin/cat\\\$\""
    t "the firmware booted its own entry for the disk (EFI/BOOT), no NVRAM entry of Peppermint'"'"'s" "efibootmgr -v | grep -E \"^Boot\$(efibootmgr | sed -n \"s/^BootCurrent: //p\")\" | grep -qE \"UEFI Misc Device|auto_created_boot_option\" && ! efibootmgr -v | grep -E \"^Boot[0-9A-F]{4}\" | grep -qiE \"peppermint|debian\""
    t "ssh runs and is linked in runit'"'"'s default runlevel" "sv status ssh | grep -q \"^run:\" && [ \"\$(readlink /etc/runit/runsvdir/default/ssh)\" = /etc/sv/ssh ]"
    t "root and tester have a password" "passwd -S root | grep -q \" P \" && passwd -S tester | grep -q \" P \""
    t "no /root/tester-password" "[ ! -e /root/tester-password ]"
    exit $fail' </dev/null >check-boot.txt || { cat check-boot.txt >&2; die "the check boot isn't right; see check-boot.txt"; }
grep -E '^(ok|FAIL)  ' check-boot.txt
timeout 60 "${ssh_root[@]}" 'sync; poweroff' </dev/null 2>/dev/null || :
for _ in $(seq 60); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 2; done
kill "$qemu_pid" 2>/dev/null && die "the guest did not power off"
wait "$qemu_pid" 2>/dev/null || :
qemu_pid=""
# The passphrase in no log kept here (read by path, never a command line).
leaks=$(grep -laF -f console-passphrase ./*.log ./*.txt || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"

qemu-img snapshot -c fresh-install "$DISK"
echo "Done: $wdir/$DISK ($(du -h "$DISK" | cut -f1) on disk), snapshot \"fresh-install\""
