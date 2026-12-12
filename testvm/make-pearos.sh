#!/usr/bin/env bash
# Build the pearos2611 test guest: pearOS NiceC0re 2026.11 laid out as
# pearOS's own installer (Calamares 3.4.2, kpmcore 26.08.3) does "Erase
# disk" with "Encrypt system": GPT, a 300 MiB ESP (GPT name EFI) at
# /boot/efi, then LUKS1 luks-<UUID> (GPT name root) holding ext4 /, with
# /boot inside it, no swap; GRUB (EFI/pearOS_NiceC0re, cryptodisk) asks for
# the passphrase before Linux and the initramfs's encrypt hook opens the
# volume with /crypto_keyfile.bin, its second key slot; crypttab
# "luks-U UUID=U none luks", mkinitcpio, linux-cachyos-lts, KDE Plasma,
# systemd (docs/design/pearos.md).  It is installed as BackShot1 installs
# pearOS on the A100, by realworld/pearos-bootstrap.sh on the rescue stick,
# in QEMU, through realworld/pearos-bootstrap-qemu.sh's PEAROS_GUEST mode,
# onto the farm's virtio disk; then made a farm guest.
#
# Usage: ./make-pearos.sh NAME ISO TEST_IMG WORK_DIR
#   e.g. ./make-pearos.sh pearos2611 /bkoscratch/rebuild-inputs/pearos2611/pearOS-NiceC0re-2026.11-x86_64.iso \
#            /bkoscratch/rebuild-inputs/pearos2611-rescue/rescue-test.img vms/pearos2611
#
# NAME is the guest, pearos2611.  ISO is pearOS-NiceC0re-2026.11-x86_64.iso
# (pearos-bootstrap.sh checks its pinned sha256; there is no signature).
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written).  stick/add-ssh-key.sh is taken from ADD_SSH_KEY, else ../stick,
# else ~/backotter-work/stick (a rebuild's fixed copy of testvm/ has no
# stick/ beside it).  The scratch (the stick's copy, the fake backup drive
# with the ISO: ~6 GiB) is in TMPDIR, the disk in WORK_DIR (~10 GiB of a
# 32 GiB qcow2); the install VM has 8 GiB of RAM.  The install needs the
# network (QEMU's user network): chwd-install fetches packages, as the
# installer's own run does, and tolerates their absence.
#
# The installer's first boot (the passphrase typed at GRUB's prompt on the
# serial console by console-boot.py, as the rehearsal types it; SDDM logs
# "default" in to Plasma by itself, pearOS's own) runs the farm's setup:
# root gets a password (the image leaves root's empty; the bootstrap gives
# root only authorized_keys), the text boot (multi-user.target: no Plasma
# autologin, no first-login setup at the later boots), and the kernel's
# console on the serial port too: GRUB_CMDLINE_LINUX_DEFAULT keeps the
# installer's words and gets "console=ttyS0,115200n8 console=tty0" after
# them.  tty0 is the last console=, so /dev/console stays the screen: the
# initramfs's encrypt hook, which opens the volume with the key file and
# asks nothing, would ask there, where nothing types, so a key slot lost
# (bko-holt 8da7317e's case: the restored A100 asked twice) stops the boot
# instead of being typed past.  GRUB's own prompt is on OVMF's console,
# which the serial port carries, so console-boot.py types console-passphrase
# at "Enter passphrase for hd0,gpt2 (...)" on every later boot (vm_boot,
# compare.py, vm-update, HoltTest).  root's SSH key is the rehearsal's
# id_ed25519 (key only: the image's sshd_config says PermitRootLogin
# prohibit-password); the host key the rehearsal's fresh one.  Everything
# else stays as the installer leaves it, stock: "default" (password
# "pearos", NOPASSWD sudo), sshd's password logins, tty1's root autologin,
# the live session's units (reflector, choose-mirror, cloud-init, ...).
# The check boot boots it alone, as vm-run-options says, with --snapshot,
# and checks it.  No package is updated here: vm-update's Linux.pacman does
# that.
#
# Results, in WORK_DIR:
#   NAME.qcow2            the guest's 32 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" taken after the check boot
#   console-passphrase    the LUKS passphrase (mode 600, no final newline)
#   uefi-vars.fd          its OVMF variable store, with grub-install's
#                         pearOS_NiceC0re entry (\EFI\pearOS_NiceC0re\grubx64.efi;
#                         EFI/boot/bootx64.efi is the same GRUB, the
#                         installer's fallback copy)
#   vm-run-options        "--uefi --no-secure-boot --guest-vars uefi-vars.fd
#                         --memory 4096"
#   root-password         root's password (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root
#   install.log           pearos-bootstrap-qemu.sh's output; bootstrap.log,
#                         pearos-bootstrap.sh's own; install-serial.log, the
#                         rescue stick's serial console; first-boot-serial.log,
#                         the first boot's; guest-setup.log
#   check-boot.txt, check-boot-serial.log
#
# Needs: what pearos-bootstrap-qemu.sh does (qemu-system-x86_64 with KVM,
# OVMF, qemu-img, mkfs.xfs, sfdisk, ssh, ssh-keygen, openssl, python3).
# Runs as an ordinary user in the kvm group.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

ISO_NAME=pearOS-NiceC0re-2026.11-x86_64.iso
BOOT_TIMEOUT=900
# The farm's words after the installer's GRUB_CMDLINE_LINUX_DEFAULT: the
# kernel's messages on ttyS0 too, /dev/console the screen (tty0 last).
KARGS="console=ttyS0,115200n8 console=tty0"
RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --memory 4096"
# Units that fail on every boot of pearOS's own install (pearos.md,
# "Rehearsal": bootsound.service, rehearsals 2 and 3 and the A100).
FAILED_OK="bootsound.service"

here=$(dirname "$(realpath "$0")")
die() { echo "make-pearos: $*" >&2; exit 1; }

# setup_script HASH: the first boot's setup, run as root by bash -s (the
# password's hash in it, never on a command line).
setup_script() {
    printf 'HASH=%q KARGS=%q\n' "$1" "$KARGS"
    cat <<'SH'
set -euo pipefail
printf 'root:%s\n' "$HASH" | chpasswd -e
unset HASH
f=/etc/default/grub
cur=$(sed -n "s/^GRUB_CMDLINE_LINUX_DEFAULT='\(.*\)'\$/\1/p" $f)
[ -n "$cur" ] || { echo "no GRUB_CMDLINE_LINUX_DEFAULT='...' line in $f"; exit 1; }
case " $cur " in
    *" $KARGS "*) ;;
    *) sed -i "s|^GRUB_CMDLINE_LINUX_DEFAULT='.*'\$|GRUB_CMDLINE_LINUX_DEFAULT='$cur $KARGS'|" $f ;;
esac
grep -E '^GRUB_' $f
grub-mkconfig -o /boot/grub/grub.cfg 2>&1 | tail -n 3
grep -q -- "$KARGS" /boot/grub/grub.cfg || { echo "grub.cfg hasn't the serial console"; exit 1; }
grep -qE '^[[:space:]]*cryptomount -u ' /boot/grub/grub.cfg || { echo "grub.cfg doesn't open the volume (cryptomount -u)"; exit 1; }
! grep -qE '^[[:space:]]*(menuentry|submenu) .*\(on /dev/' /boot/grub/grub.cfg || { echo "grub.cfg names another system"; exit 1; }
systemctl set-default multi-user.target
echo "default: $(systemctl get-default)"
hostname
SH
}

[[ $# -eq 4 ]] || die "usage: $0 NAME ISO TEST_IMG WORK_DIR"
name=$1
[[ $name == pearos2611 ]] || die "NAME is pearos2611, not '$name'"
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
PEAROS_GUEST=$name PEAROS_GUEST_SETUP=$work/setup.sh DISK_DIR=$wdir ADD_SSH_KEY=$add_key \
    bash "$here/realworld/pearos-bootstrap-qemu.sh" "$img" "$iso" "$work/pq" "$(free_port)" \
    </dev/null >install.log 2>&1 || rc=$?
echo "The install took $(( $(date +%s) - t0 )) s (exit $rc)"
cp "$work/pq/bootstrap.log" bootstrap.log 2>/dev/null || :
cp "$work/pq/console-rescue.log" install-serial.log 2>/dev/null || :
cp "$work/pq/console-pearos.log" first-boot-serial.log 2>/dev/null || :
cp "$work/pq/guest-setup.log" guest-setup.log 2>/dev/null || :
[[ $rc == 0 && $(tail -n 1 install.log) == INSTALLED ]] || {
    tail -n 20 install.log >&2
    die "the install failed (exit $rc); see install.log, bootstrap.log, install-serial.log, first-boot-serial.log and guest-setup.log"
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
# console-boot.py, until root answers on SSH (else die).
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
[[ $up == yes ]] || { cat "$work/vm-run.log" >&2; die "the guest never answered on SSH; see $wdir/check-boot-serial.log (did the initramfs ask, on the screen?)"; }
grep -aqi 'enter passphrase for hd' check-boot-serial.log ||
    die "GRUB's passphrase prompt never showed on the serial console; see $wdir/check-boot-serial.log"
! grep -aqiE 'enter passphrase for /dev/|please unlock disk|a password is required' check-boot-serial.log ||
    die "something after GRUB asked for the passphrase on the serial console; see $wdir/check-boot-serial.log"
# shellcheck disable=SC2016  # run in the guest
timeout 600 "${ssh_root[@]}" "FAILED_OK='$FAILED_OK'; "'exec 2>&1; fail=0
    t() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }
    s=$(systemctl is-system-running --wait); f=$(systemctl --failed --no-legend --plain | cut -d" " -f1 | sort | paste -sd" " -)
    echo "state: $s"; echo "failed: $f"; uname -r; cat /proc/cmdline; efibootmgr -v | grep -Ev "^ +(dp|data):"
    findmnt -R /; swapon --show; grep -v "^#" /etc/fstab; grep -v "^#" /etc/crypttab; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL
    d=$(cryptsetup status "$(findmnt -no SOURCE /)" | sed -n "s/^ *device: *//p")
    t "the boot finished, no unit failed but $FAILED_OK" "[ \"\$s\" = running ] && [ -z \"\$f\" ] || { [ \"\$s\" = degraded ] && [ \"\$f\" = \"\$FAILED_OK\" ]; }"
    t "hostname pearos2611" "[ \"\$(hostname)\" = pearos2611 ]"
    t "multi-user.target is the default" "[ \"\$(systemctl get-default)\" = multi-user.target ]"
    t "the command line: the installer'"'"'s, then the serial console" "grep -qE \"cryptdevice=UUID=[0-9a-f-]{36}:luks-[0-9a-f-]{36} root=/dev/mapper/luks-[0-9a-f-]{36} splash loglevel=3 console=ttyS0,115200n8 console=tty0( |\\\$)\" /proc/cmdline"
    t "/ is ext4 on /dev/mapper/luks-<UUID>, /boot/efi vfat, no swap" "[ \"\$(findmnt -no FSTYPE /)\" = ext4 ] && findmnt -no SOURCE / | grep -qE \"^/dev/mapper/luks-[0-9a-f-]{36}\\\$\" && [ \"\$(findmnt -no FSTYPE /boot/efi)\" = vfat ] && [ -z \"\$(swapon --show --noheadings)\" ]"
    t "the volume ($d) is LUKS1 with two key slots, one /crypto_keyfile.bin" "[ -b \"\$d\" ] && [ \"\$(cryptsetup luksDump \"\$d\" | sed -n \"s/^Version:[[:space:]]*//p\")\" = 1 ] && [ \"\$(cryptsetup luksDump \"\$d\" | grep -c \"^Key Slot [0-7]: ENABLED\")\" = 2 ] && cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin \"\$d\""
    t "crypttab: the installer'"'"'s line" "grep -v \"^#\" /etc/crypttab | grep -qE \"^luks-([0-9a-f-]{36}) +UUID=\\1 +none +luks\\\$\""
    t "mkinitcpio.conf: the encrypt hook, FILES=(/crypto_keyfile.bin)" "grep -qE \"^HOOKS=\\(.* encrypt .*\\)\\\$\" /etc/mkinitcpio.conf && grep -qx \"FILES=(/crypto_keyfile.bin)\" /etc/mkinitcpio.conf"
    t "the firmware booted \\EFI\\pearOS_NiceC0re\\grubx64.efi" "efibootmgr -v | grep -E \"^Boot\$(efibootmgr | sed -n \"s/^BootCurrent: //p\")\" | grep -qi EFI.pearOS_NiceC0re.grubx64.efi"
    t "sshd is enabled; root has a password" "systemctl is-enabled -q sshd.service && passwd -S root | grep -q \" P \""
    exit $fail' </dev/null >check-boot.txt || { cat check-boot.txt >&2; die "the check boot isn't right; see check-boot.txt"; }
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
