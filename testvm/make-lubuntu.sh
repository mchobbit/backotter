#!/usr/bin/env bash
# Build the lubuntu2604 test guest: Lubuntu 26.04.1 LTS laid out as
# Lubuntu's own installer (Calamares 3.3.14) does "Erase disk" with "Encrypt
# system" and the default ext4: GPT, a 300 MiB ESP, a 4 GiB ext4 /boot
# (lubuntu_boot, not encrypted), then LUKS2 (argon2id) holding ext4 /
# (lubuntu_2604) with a 512 MiB /swapfile; crypttab "luks-U UUID=U none",
# dracut's initramfs (systemd, systemd-cryptsetup), shim and GRUB
# (EFI/ubuntu), LXQt, SDDM, systemd (docs/design/lubuntu.md).  It is
# installed as BackShot1 installs Lubuntu on the A100, by
# realworld/lubuntu-bootstrap.sh on the rescue stick, in QEMU, through
# realworld/lubuntu-bootstrap-qemu.sh's LUBUNTU_GUEST mode, onto the farm's
# virtio disk; then made a farm guest.
#
# Usage: ./make-lubuntu.sh NAME ISO TEST_IMG WORK_DIR
#   e.g. ./make-lubuntu.sh lubuntu2604 /bkoscratch/rebuild-inputs/lubuntu2604/lubuntu-26.04.1-desktop-amd64.iso \
#            /bkoscratch/rebuild-inputs/lubuntu2604-rescue/rescue-test.img vms/lubuntu2604
#
# NAME is the guest, lubuntu2604.  ISO is lubuntu-26.04.1-desktop-amd64.iso
# (lubuntu-bootstrap.sh checks its pinned sha256).  TEST_IMG is a rescue
# image from "make-img.sh --test" (copied, never written).
# stick/add-ssh-key.sh is taken from ADD_SSH_KEY, else ../stick, else
# ~/backotter-work/stick (a rebuild's fixed copy of testvm/ has no stick/
# beside it).  The scratch (the stick's copy, the fake backup drive with the
# ISO: ~7 GiB) is in TMPDIR, the disk in WORK_DIR; the install VM has 8 GiB
# of RAM.
#
# The installer's first boot (the passphrase typed behind Plymouth through
# QEMU's monitor, as the rehearsal types it) runs the farm's setup: root and
# "tester" one password (the bootstrap leaves root's locked and gives tester
# a random one, whose /root/tester-password goes), the text boot
# (multi-user.target), and the kernel's console on the serial port too:
# GRUB_CMDLINE_LINUX_DEFAULT keeps the installer's words ('quiet
# rd.luks.uuid=<UUID> splash') and gets "console=tty0 console=ttyS0,115200n8
# plymouth.enable=0 rd.plymouth=0" after them.  Lubuntu's initramfs is
# dracut's, not initramfs-tools': systemd-cryptsetup asks through systemd's
# password agents.  With Plymouth off (plymouth.enable=0 for plymouth's own
# plymouth-start.service, rd.plymouth=0 for dracut's plymouth module: the
# words mageia10-luks's guest takes, its dracut being the same systemd
# kind) no Plymouth agent answers, and systemd-ask-password-console asks on
# /dev/console, the last console=, ttyS0: "Please enter passphrase for disk
# ...", where console-boot.py types console-passphrase on every later boot
# (vm_boot, compare.py, vm-update, HoltTest), as KDE Linux's guest is
# asked on ttyS0 with plymouth.enable=0.  The setup stops if the initrd has
# no systemd-ask-password-console unit.  root's SSH key is the rehearsal's
# id_ed25519 (key only, as the bootstrap sets sshd); the host key the
# rehearsal's fresh one.  The check boot boots it alone, as vm-run-options
# says, with --snapshot, and checks it (the prompt on ttyS0 included).  No
# package is updated here: vm-update's Linux.apt does that.
#
# Results, in WORK_DIR:
#   NAME.qcow2            the guest's 32 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" taken after the check boot
#   console-passphrase    the LUKS passphrase (mode 600, no final newline)
#   uefi-vars.fd          its OVMF variable store, with grub-install's
#                         ubuntu entry (\EFI\ubuntu\shimx64.efi; the
#                         fallback EFI/BOOT/BOOTX64.EFI is GRUB, as the
#                         installer's installEFIFallback leaves it)
#   vm-run-options        "--uefi --no-secure-boot --guest-vars uefi-vars.fd
#                         --disk-serials BKOLUBTEST --memory 4096" (the install
#                         disk's serial: the bootstrap recorded the ESP as
#                         /dev/disk/by-id/virtio-BKOLUBTEST-part1 in debconf's
#                         grub-efi/install_devices, which every grub-efi or
#                         shim-signed upgrade mounts)
#   root-password         the password of root and of "tester" (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root
#   install.log           lubuntu-bootstrap-qemu.sh's output; bootstrap.log,
#                         lubuntu-bootstrap.sh's own; install-serial.log, the
#                         rescue stick's serial console; guest-setup.log
#   check-boot.txt, check-boot-serial.log
#
# Needs: what lubuntu-bootstrap-qemu.sh does (qemu-system-x86_64 with KVM,
# OVMF, qemu-img, mkfs.xfs, sfdisk, ssh, openssl, python3).  Runs as an
# ordinary user in the kvm group.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

ISO_NAME=lubuntu-26.04.1-desktop-amd64.iso
BOOT_TIMEOUT=900
USERNAME=tester
# The farm's words after the installer's GRUB_CMDLINE_LINUX_DEFAULT: the
# serial console last (/dev/console, where systemd's console agent asks),
# Plymouth off in the system and in dracut's initramfs.
KARGS="console=tty0 console=ttyS0,115200n8 plymouth.enable=0 rd.plymouth=0"
# --disk-serials: the disk keeps the serial it was installed with (as
# kubuntu2604's, aeon's and truenas's do), so debconf's
# grub-efi/install_devices, the ESP's by-id name virtio-BKOLUBTEST-part1,
# exists on every farm boot.
RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOLUBTEST --memory 4096"

here=$(dirname "$(realpath "$0")")
die() { echo "make-lubuntu: $*" >&2; exit 1; }

# setup_script HASH: the first boot's setup, run as root by bash -s (the
# password's hash in it, never on a command line).
setup_script() {
    printf 'HASH=%q KARGS=%q USERNAME=%q\n' "$1" "$KARGS" "$USERNAME"
    cat <<'SH'
set -euo pipefail
printf 'root:%s\n%s:%s\n' "$HASH" "$USERNAME" "$HASH" | chpasswd -e
unset HASH
rm -f /root/tester-password
# dracut's initrd must hold systemd's console agent: with Plymouth off it is
# what asks for the passphrase on ttyS0.
# (Listed first: grep -q on lsinitrd's pipe, under pipefail, could fail it.)
i=/boot/initrd.img-$(uname -r)
mods=$(lsinitrd -m "$i") list=$(lsinitrd "$i")
echo "initrd modules: $(tr '\n' ' ' <<<"$mods")"
grep -E 'systemd-(tty-)?ask-password-(console|agent|plymouth)' <<<"$list" || :
grep -q 'systemd-ask-password-console\.path' <<<"$list" &&
    grep -q 'systemd-ask-password-console\.service' <<<"$list" &&
    grep -q 'systemd-tty-ask-password-agent' <<<"$list" ||
    { echo "$i has no systemd-ask-password-console: with Plymouth off nothing would ask on ttyS0"; exit 1; }
unset mods list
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

[[ $# -eq 4 ]] || die "usage: $0 NAME ISO TEST_IMG WORK_DIR"
name=$1
[[ $name == lubuntu2604 ]] || die "NAME is lubuntu2604, not '$name'"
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
LUBUNTU_GUEST=$name LUBUNTU_GUEST_SETUP=$work/setup.sh DISK_DIR=$wdir ADD_SSH_KEY=$add_key \
    bash "$here/realworld/lubuntu-bootstrap-qemu.sh" "$img" "$iso" "$work/kq" "$(free_port)" \
    </dev/null >install.log 2>&1 || rc=$?
echo "The install took $(( $(date +%s) - t0 )) s (exit $rc)"
cp "$work/kq/bootstrap.log" bootstrap.log 2>/dev/null || :
cp "$work/kq/console-rescue.log" install-serial.log 2>/dev/null || :
cp "$work/kq/guest-setup.log" guest-setup.log 2>/dev/null || :
[[ $rc == 0 && $(tail -n 1 install.log) == INSTALLED ]] || {
    tail -n 20 install.log >&2
    die "the install failed (exit $rc); see install.log, bootstrap.log, install-serial.log and guest-setup.log"
}
mv internal.qcow2 "$DISK"
cp "$work/kq/vars.fd" uefi-vars.fd
install -m 600 "$work/kq/keys/disk-passphrase" console-passphrase
install -m 600 "$work/kq/keys/id_ed25519" id_ed25519
install -m 644 "$work/kq/keys/id_ed25519.pub" id_ed25519.pub
rm -rf "$work/kq"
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
[[ $up == yes ]] || { cat "$work/vm-run.log" >&2; die "the guest never answered on SSH; see $wdir/check-boot-serial.log"; }
grep -aqi 'enter passphrase for disk' check-boot-serial.log ||
    die "systemd-cryptsetup's passphrase prompt never showed on the serial console; see $wdir/check-boot-serial.log"
# shellcheck disable=SC2016  # run in the guest
timeout 600 "${ssh_root[@]}" 'exec 2>&1; fail=0
    t() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }
    s=$(systemctl is-system-running --wait); f=$(systemctl --failed --no-legend --plain)
    echo "state: $s"; echo "failed: $f"; uname -r; cat /proc/cmdline; efibootmgr -v | grep -Ev "^ +(dp|data):"
    findmnt -R /; swapon --show; grep -v "^#" /etc/fstab; grep -v "^#" /etc/crypttab; lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL
    t "the boot finished, no unit failed" "[ \"\$s\" = running ] && [ -z \"\$f\" ]"
    t "hostname lubuntu2604" "[ \"\$(hostname)\" = lubuntu2604 ]"
    t "multi-user.target is the default" "[ \"\$(systemctl get-default)\" = multi-user.target ]"
    t "the command line: the installer'"'"'s, then the serial console, Plymouth off" "grep -qE \"rd\\.luks\\.uuid=[0-9a-f-]{36} splash console=tty0 console=ttyS0,115200n8 plymouth\\.enable=0 rd\\.plymouth=0( |\$)\" /proc/cmdline"
    t "/ is ext4 on /dev/mapper/luks-<UUID>, /boot ext4, /boot/efi vfat" "[ \"\$(findmnt -no FSTYPE /)\" = ext4 ] && findmnt -no SOURCE / | grep -qxE \"/dev/mapper/luks-[0-9a-f-]{36}\" && [ \"\$(findmnt -no FSTYPE /boot)\" = ext4 ] && [ \"\$(findmnt -no FSTYPE /boot/efi)\" = vfat ]"
    t "the swap is /swapfile" "[ \"\$(swapon --show=NAME --noheadings)\" = /swapfile ]"
    t "crypttab: the installer'"'"'s line" "grep -v \"^#\" /etc/crypttab | grep -qE \"^luks-([0-9a-f-]{36}) +UUID=\\1 +none \$\""
    t "the running initrd is dracut'"'"'s, with systemd" "lsinitrd -m /boot/initrd.img-\$(uname -r) | grep -qx systemd"
    t "the firmware booted \\EFI\\ubuntu\\shimx64.efi" "efibootmgr -v | grep -E \"^Boot\$(efibootmgr | sed -n \"s/^BootCurrent: //p\")\" | grep -qi EFI.ubuntu.shimx64.efi"
    t "sshd is enabled; root and tester have a password" "systemctl is-enabled -q ssh.service && passwd -S root | grep -q \" P \" && passwd -S tester | grep -q \" P \""
    t "no /root/tester-password" "[ ! -e /root/tester-password ]"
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
