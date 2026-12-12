#!/usr/bin/env bash
# Build the parrot7 test guest: Parrot OS 7.5 "echo" (KDE "home") laid out
# as Parrot's own installer (Calamares 3.3.14) does "Erase disk" with
# "Encrypt system": GPT, a 300 MiB FAT32 ESP at 2 MiB (/boot/efi), then a
# LUKS1 container (aes-xts-plain64, sha256, 512-bit key) holding a btrfs
# with @ (/) and @home, /boot inside it; /crypto_keyfile.bin in a second key
# slot and in the initramfs (crypttab "luks-U UUID=U /crypto_keyfile.bin
# luks,discard,keyscript=/bin/cat"), initramfs-tools, GRUB 2.14 without shim
# in EFI/Parrot with its NVRAM entry and GRUB_ENABLE_CRYPTODISK=y, so GRUB
# asks for the passphrase on every boot and the initramfs doesn't; /boot
# NOCOW (chattr +C +m, an empty btrfs compression property), lightdm and
# KDE Plasma, systemd (docs/design/parrot.md).  It is installed as
# BackShot1 installs Parrot on the A100, by realworld/parrot-bootstrap.sh on
# the rescue stick, in QEMU, through realworld/parrot-bootstrap-qemu.sh's
# PARROT_GUEST mode, onto the farm's virtio disk; then made a farm guest.
#
# HoltTest1's guest only, for now (the user's choice, 2026-12-12, on branch
# os/parrot): built on one host and kept there, unpublished (no vm-store
# publish, no vm-update, not in any host's ~/backotter-work/vms), and not
# registered in Test2.  ht1.sh reads it with HT_GUEST_DIR=WORK_DIR
# (docs/design/parrot.md, "The parrot7 guest").
#
# Usage: ./make-parrot.sh NAME ISO TEST_IMG WORK_DIR
#   e.g. ./make-parrot.sh parrot7 /bkoscratch/rebuild-inputs/parrot7/Parrot-home-7.5_amd64.iso \
#            ~/backotter-work/images/linux/test/backotter-live-linux-dev.20261212.cf9c247-amd64.img \
#            /bkoscratch/parrot-wt/vms/parrot7
#
# NAME is the guest, parrot7 (WORK_DIR's own name must be NAME: ht1.sh's
# HT_GUEST_DIR is a folder named after its guest).  ISO is
# Parrot-home-7.5_amd64.iso (parrot-bootstrap.sh checks its pinned sha256).
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written).  stick/add-ssh-key.sh is taken from ADD_SSH_KEY, else ../stick,
# else ~/backotter-work/stick (a rebuild's fixed copy of testvm/ has no
# stick/ beside it).  The scratch (the stick's copy, 1.2 GiB, and the fake
# backup drive with the 3.3 GiB ISO: ~6 GiB) is in TMPDIR, the disk in
# WORK_DIR (~11 GiB of its 32 GiB); the install VM has 8 GiB of RAM, the
# guest 4 GiB.  The install fetches openssh-server from deb.parrotsec.io, so
# QEMU's user network must reach the internet.
#
# The installer's first boot (the passphrase typed at GRUB's prompt, which
# OVMF's console carries on the serial port, by console-boot.py, as the
# rehearsal types it) runs the farm's setup: root and "tester" one password
# (the bootstrap leaves root's locked and gives tester a random one, whose
# /root/tester-password goes), the text boot (multi-user.target; lightdm
# stays installed and enabled, as the installer left it), and the kernel's
# console on the serial port too: GRUB_CMDLINE_LINUX_DEFAULT keeps the
# installer's words and gets "console=tty0 console=ttyS0,115200n8
# plymouth.enable=0" after them, as kubuntu2604's, so that a passphrase
# prompt of the initramfs (there should be none: it opens the root with the
# key file) would show where console-boot.py and HoltTest look.  GRUB still
# asks on every boot (vm_boot, compare.py, HoltTest type console-passphrase
# there).  root's SSH key is the rehearsal's id_ed25519 (key only, as the
# bootstrap sets sshd); the host key the rehearsal's fresh one.  The check
# boot boots it alone, as vm-run-options says, with --snapshot, and checks
# it.  No package is updated here.
#
# Results, in WORK_DIR:
#   NAME.qcow2            the guest's 32 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" taken after the check boot
#   console-passphrase    the LUKS passphrase (mode 600, no final newline)
#   uefi-vars.fd          its OVMF variable store, with grub-install's
#                         Parrot entry (\EFI\Parrot\grubx64.efi; there is no
#                         EFI/BOOT fallback, as the installer leaves it)
#   vm-run-options        "--uefi --no-secure-boot --guest-vars uefi-vars.fd
#                         --disk-serials BKOPARTEST --memory 4096" (the disk
#                         keeps the serial it was installed with, so its
#                         by-id names are the install's, as kubuntu2604's)
#   root-password         the password of root and of "tester" (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root
#   install.log           parrot-bootstrap-qemu.sh's output; bootstrap.log,
#                         parrot-bootstrap.sh's own; install-serial.log, the
#                         rescue stick's serial console; install-parrot-
#                         serial.log, the first boot's; guest-setup.log
#   check-boot.txt, check-boot-serial.log
#
# Run it as m on a KVM host from `testvm/pick-host --reserve 8 12`, under
# `cmp-run.sh --reserve 8 12` with WEAR_TAG=parrot:guest and TMPDIR in
# /mnt/bko-ram (the rehearsal's figures: QEMU's 8 GiB and its overhead; the
# scratch above in RAM; WORK_DIR on /bkoscratch).
#
# Needs: what parrot-bootstrap-qemu.sh does (qemu-system-x86_64 with KVM,
# OVMF, qemu-img, mkfs.xfs, sfdisk, ssh, openssl, python3).  Runs as an
# ordinary user in the kvm group.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

ISO_NAME=Parrot-home-7.5_amd64.iso
BOOT_TIMEOUT=900
USERNAME=tester
# The farm's words after the installer's GRUB_CMDLINE_LINUX_DEFAULT.
KARGS="console=tty0 console=ttyS0,115200n8 plymouth.enable=0"
# --disk-serials: the disk keeps the serial it was installed with.
RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOPARTEST --memory 4096"

here=$(dirname "$(realpath "$0")")
die() { echo "make-parrot: $*" >&2; exit 1; }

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
cur=$(sed -n "s/^GRUB_CMDLINE_LINUX_DEFAULT='\(.*\)'\$/\1/p" $f)
[ -n "$cur" ] || { echo "no GRUB_CMDLINE_LINUX_DEFAULT='...' line in $f"; exit 1; }
case " $cur " in
    *" $KARGS "*) ;;
    *) sed -i "s|^GRUB_CMDLINE_LINUX_DEFAULT='.*'\$|GRUB_CMDLINE_LINUX_DEFAULT='$cur $KARGS'|" $f ;;
esac
grep -E '^GRUB_' $f
update-grub 2>&1 | tail -n 3
grep -q -- "$KARGS" /boot/grub/grub.cfg || { echo "grub.cfg hasn't the serial console"; exit 1; }
! grep -qE '^[[:space:]]*(menuentry|submenu) .*\(on /dev/' /boot/grub/grub.cfg || { echo "grub.cfg names another system"; exit 1; }
systemctl set-default multi-user.target
echo "default: $(systemctl get-default)"
id "$USERNAME"; hostname
SH
}

# CHECK: the check boot's checks, run as root by bash -s.  The boot may be
# degraded by Parrot's stock cpupower-gui.service alone, and only where the
# CPU has no cpufreq driver, as QEMU's hasn't (docs/design/parrot.md, "Stock
# oddities kept as they are").
CHECK=$(cat <<'SH'
exec 2>&1; fail=0
t() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }
s=$(systemctl is-system-running --wait); f=$(systemctl --failed --no-legend --plain | awk '{print $1}')
cf=none; [ -d /sys/devices/system/cpu/cpu0/cpufreq ] && cf=present
left=$f; [ "$cf" = present ] || left=$(printf '%s\n' "$f" | grep -vx 'cpupower-gui.service' || true)
r=$(findmnt -no SOURCE / | sed 's/\[.*//'); d=$(cryptsetup status "$r" | sed -n 's/^ *device: *//p'); u=$(cryptsetup luksUUID "$d")
echo "state: $s"; echo "failed: $f"; echo "cpufreq: $cf"; uname -r; cat /proc/cmdline; efibootmgr -v | grep -Ev "^ +(dp|data):"
findmnt -R /; swapon --show; grep -v "^#" /etc/fstab; grep -v "^#" /etc/crypttab; lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL
cryptsetup luksDump "$d" | grep -E "^(Version|Cipher|Hash|MK bits)|^Key Slot"; lsattr -d /boot
t "the boot finished, no unit failed (cpupower-gui.service excused only without cpufreq)" '{ [ "$s" = running ] || [ "$s" = degraded ]; } && [ -z "$left" ]'
t "hostname parrot7" '[ "$(hostname)" = parrot7 ]'
t "multi-user.target is the default" '[ "$(systemctl get-default)" = multi-user.target ]'
t "the command line: the installer's, then the serial console" 'grep -qE "(^| )cryptdevice=UUID=$u:luks-$u root=/dev/mapper/luks-$u( [^ ]+)* console=tty0 console=ttyS0,115200n8 plymouth.enable=0( |$)" /proc/cmdline'
t "/ is @ and /home @home on /dev/mapper/luks-<UUID>" 'for m in /:/@ /home:/@home; do findmnt -no OPTIONS ${m%%:*} | tr , "\n" | grep -qx subvol=${m#*:} && [ "$(findmnt -no SOURCE ${m%%:*} | sed "s/\[.*//")" = /dev/mapper/luks-$u ] || exit 1; done'
t "LUKS1, two key slots, /crypto_keyfile.bin opens it" '[ "$(cryptsetup luksDump "$d" | sed -n "s/^Version:[[:space:]]*//p")" = 1 ] && [ "$(cryptsetup luksDump "$d" | grep -c "^Key Slot [0-7]: ENABLED")" = 2 ] && cryptsetup open --test-passphrase --key-file /crypto_keyfile.bin "$d"'
t "crypttab: the installer's line" 'grep -v "^#" /etc/crypttab | grep -qE "^luks-$u +UUID=$u +/crypto_keyfile.bin +luks,discard,keyscript=/bin/cat\$"'
t "the firmware booted \EFI\Parrot\grubx64.efi" 'efibootmgr -v | grep -E "^Boot$(efibootmgr | sed -n "s/^BootCurrent: //p")" | grep -qi "EFI.Parrot.grubx64.efi"'
t "/boot NOCOW and no-compress (C, m)" 'lsattr -d /boot | cut -d" " -f1 | grep -q C && lsattr -d /boot | cut -d" " -f1 | grep -q m'
t "sshd is enabled; root and tester have a password" 'systemctl is-enabled -q ssh.service && passwd -S root | grep -q " P " && passwd -S tester | grep -q " P "'
t "no /root/tester-password" '[ ! -e /root/tester-password ]'
exit $fail
SH
)

[[ $# -eq 4 ]] || die "usage: $0 NAME ISO TEST_IMG WORK_DIR"
name=$1
[[ $name == parrot7 ]] || die "NAME is parrot7, not '$name'"
[[ $(basename "$4") == "$name" ]] || die "WORK_DIR's name should be $name (ht1.sh's HT_GUEST_DIR is a folder named after its guest), not $(basename "$4")"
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
for t in qemu-system-x86_64 qemu-img mkfs.xfs sfdisk openssl python3 ssh; do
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
PARROT_GUEST=$name PARROT_GUEST_SETUP=$work/setup.sh DISK_DIR=$wdir ADD_SSH_KEY=$add_key \
    bash "$here/realworld/parrot-bootstrap-qemu.sh" "$img" "$iso" "$work/pq" "$(free_port)" \
    </dev/null >install.log 2>&1 || rc=$?
echo "The install took $(( $(date +%s) - t0 )) s (exit $rc)"
cp "$work/pq/bootstrap.log" bootstrap.log 2>/dev/null || :
cp "$work/pq/console-rescue.log" install-serial.log 2>/dev/null || :
cp "$work/pq/console-parrot.log" install-parrot-serial.log 2>/dev/null || :
cp "$work/pq/guest-setup.log" guest-setup.log 2>/dev/null || :
[[ $rc == 0 && $(tail -n 1 install.log) == INSTALLED ]] || {
    tail -n 20 install.log >&2
    die "the install failed (exit $rc); see install.log, bootstrap.log, install-serial.log, install-parrot-serial.log and guest-setup.log"
}
mv internal.qcow2 "$DISK"
cp "$work/pq/vars.fd" uefi-vars.fd
install -m 600 "$work/pq/keys/disk-passphrase" console-passphrase
install -m 600 "$work/pq/keys/id_ed25519" id_ed25519
install -m 644 "$work/pq/keys/id_ed25519.pub" id_ed25519.pub
rm -rf "$work/pq"
echo "$RUN_OPTIONS" >vm-run-options

# --- The check boot -----------------------------------------------------------------
# vm-run in the background on a free SSH port, its serial console through
# console-boot.py (which types the passphrase at GRUB's prompt), until root
# answers on SSH (else die).
echo "Check boot, alone (vm-run-options, --snapshot); the console goes to $wdir/check-boot-serial.log"
sport=$(free_port)
ssh_root=(ssh -q -i id_ed25519 -p "$sport" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null
    -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=30 root@127.0.0.1)
read -ra opts <vm-run-options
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
# GRUB asked once; the initramfs (its prompt now on ttyS0 too) never did.
[[ $(grep -aci 'enter passphrase for' check-boot-serial.log) == 1 ]] ||
    die "GRUB's passphrase prompt didn't show on the serial console exactly once; see $wdir/check-boot-serial.log"
! grep -aqi 'please unlock disk' check-boot-serial.log ||
    die "the initramfs asked for the passphrase too (the key file didn't open the root); see $wdir/check-boot-serial.log"
timeout 600 "${ssh_root[@]}" 'bash -s' <<<"$CHECK" >check-boot.txt || { cat check-boot.txt >&2; die "the check boot isn't right; see check-boot.txt"; }
grep -E '^(ok|FAIL)  ' check-boot.txt
timeout 60 "${ssh_root[@]}" 'sync; systemctl poweroff' </dev/null 2>/dev/null || :
for _ in $(seq 60); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 2; done
kill "$qemu_pid" 2>/dev/null && die "the guest did not power off"
wait "$qemu_pid" 2>/dev/null || :
qemu_pid=""
# The passphrase in no log kept here (read by path, never a command line).
leaks=$(grep -laF -f console-passphrase ./*.log ./*.txt || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"

qemu-img snapshot -c fresh-install "$DISK"
echo "Done: $wdir/$DISK ($(du -h "$DISK" | cut -f1) on disk), snapshot \"fresh-install\""
