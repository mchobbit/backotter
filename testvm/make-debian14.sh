#!/usr/bin/env bash
# Build the debian14 test guest: Debian 14 "forky" (testing) laid out as d-i
# does it with manual partitioning and encrypted volumes: GPT, a 512 MiB ESP
# at /boot/efi, a plain ext4 /boot, LUKS2 volumes holding an XFS /, a btrfs
# /home and the ZFS data pool tank (/tank), a 4 GiB plain swap; crypttab's
# root line "none" (cryptroot asks for the passphrase in the initramfs, the
# only prompt), /home's and tank's volumes opened after the root by key files
# on it (/etc/cryptsetup-keys.d); shim and GRUB in EFI/debian with the NVRAM
# entry "debian" and no EFI/BOOT copy (docs/design/debian14.md).  It is
# installed as BackShot1 installs Debian 14, by realworld/debian14-bootstrap.sh
# on the rescue stick, in QEMU, through realworld/debian14-bootstrap-qemu.sh's
# DEBIAN14_GUEST mode, onto the farm's virtio disk; then made a farm guest.
#
# Usage: ./make-debian14.sh NAME ISO TEST_IMG WORK_DIR
#   e.g. ./make-debian14.sh debian14 /bkoscratch/debian14-wt/inputs/debian-testing-amd64-netinst.iso \
#            /bkoscratch/debian14-wt/inputs/rescue-test.img /bkoscratch/debian14-wt/vms/debian14
#
# NAME is the guest, debian14.  ISO is debian-testing-amd64-netinst.iso, the
# weekly build debian14-bootstrap.sh pins (DEBIAN14_ISO_SHA256=SUM, in the
# environment, takes another; it is passed on).  TEST_IMG is a rescue image
# from "make-img.sh --test" (copied, never written).  stick/add-ssh-key.sh is
# taken from ADD_SSH_KEY, else ../stick, else ~/backotter-work/stick (a
# rebuild's fixed copy of testvm/ has no stick/ beside it).  The scratch (the
# stick's copy, the fake backup drive with the 1 GiB ISO) is in TMPDIR, the
# disk in WORK_DIR; the install VM has 8 GiB of RAM.  The install reaches
# deb.debian.org through QEMU's user network, so the host must too.
#
# The installer's first boot (the passphrase typed blind on the keyboard
# through QEMU's monitor at the initramfs's prompt, which GRUB's stock
# command line puts on the screen only, as the rehearsal types it) runs the
# farm's setup: root and "tester" one password (the bootstrap leaves root's
# locked and gives tester a random one, whose /root/tester-password goes),
# and the kernel's console on the serial port too: GRUB_CMDLINE_LINUX_DEFAULT
# keeps d-i's "quiet" and gets "console=tty0 console=ttyS0,115200n8" after
# it, then update-grub.  The last console= is /dev/console, where
# cryptroot's askpass asks (no Plymouth: the setup stops if it is
# installed), so console-boot.py types console-passphrase at "Please unlock
# disk vda3_crypt:" on every later boot (vm_boot, compare.py, vm-update,
# HoltTest: ht1.sh takes console-passphrase first, and with it
# console-boot.py, not the keyboard; askpass reads /dev/console, so a key
# typed on tty0 would no longer reach it).  Nothing else changes: the
# initramfs still opens only the root's volume, /home and tank still open
# by their key files.  root's SSH key is the rehearsal's id_ed25519 (key
# only, as the bootstrap sets sshd); the host key the rehearsal's fresh one.
# The check boot boots it alone, as vm-run-options says, with --snapshot,
# and checks it.  No package is updated here: vm-update's Linux.apt does
# that (the zfs-dkms module is rebuilt for each new kernel there).
#
# Results, in WORK_DIR:
#   NAME.qcow2            the guest's 32 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" taken after the check boot
#   console-passphrase    the LUKS passphrase the initramfs asks for (mode
#                         600, no final newline); it opens all three volumes
#   uefi-vars.fd          its OVMF variable store, with grub-install's
#                         "debian" entry (\EFI\debian\shimx64.efi): d-i makes
#                         no EFI/BOOT copy, so a fresh store wouldn't boot it
#   vm-run-options        "--uefi --no-secure-boot --guest-vars uefi-vars.fd
#                         --disk-serials BKODEB14TEST --memory 4096": Secure
#                         Boot off, as on the A100 (zfs-dkms's module isn't
#                         signed by a key the firmware knows); the install
#                         disk's serial
#   root-password         the password of root and of "tester" (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root
#   install.log           debian14-bootstrap-qemu.sh's output; bootstrap.log,
#                         debian14-bootstrap.sh's own; install-serial.log, the
#                         rescue stick's serial console; first-boot-serial.log
#                         and first-boot-*.png (the screen), the installed
#                         disk's first boot; guest-setup.log
#   check-boot.txt, check-boot-serial.log
#
# The install VM's network card is in vm-run's PCI slot (2), so the
# interface the bootstrap writes in /etc/network/interfaces (ifupdown, the
# rescue's name for it: enp0s2) is the one the farm's boots have.
#
# Needs: what debian14-bootstrap-qemu.sh does (qemu-system-x86_64 with KVM,
# OVMF, qemu-img, mkfs.xfs, sfdisk, ssh, ssh-keygen, openssl, python3).
# Runs as an ordinary user in the kvm group.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

ISO_NAME=debian-testing-amd64-netinst.iso
BOOT_TIMEOUT=900
USERNAME=tester
# The farm's words after d-i's GRUB_CMDLINE_LINUX_DEFAULT.
KARGS="console=tty0 console=ttyS0,115200n8"
# --guest-vars: grub-install's NVRAM entry is the only way to EFI/debian.
# --disk-serials: the disk keeps the serial it was installed with (as
# kubuntu2604 and peppermint do).
RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKODEB14TEST --memory 4096"
# partman-crypto's mapping names on the guest's vda.
RMAP=vda3_crypt HMAP=vda4_crypt TMAP=vda5_crypt

here=$(dirname "$(realpath "$0")")
die() { echo "make-debian14: $*" >&2; exit 1; }

# setup_script HASH: the first boot's setup, run as root by bash -s (the
# password's hash in it, never on a command line).
setup_script() {
    printf 'HASH=%q KARGS=%q USERNAME=%q\n' "$1" "$KARGS" "$USERNAME"
    cat <<'SH'
set -euo pipefail
printf 'root:%s\n%s:%s\n' "$HASH" "$USERNAME" "$HASH" | chpasswd -e
unset HASH
rm -f /root/tester-password
# With Plymouth, cryptroot would ask through it, not on the serial console.
case $(dpkg-query -W -f '${db:Status-Status}' plymouth 2>/dev/null || true) in
    installed) echo "plymouth is installed: the initramfs's prompt wouldn't be on ttyS0"; exit 1 ;;
esac
f=/etc/default/grub
cur=$(sed -n 's/^GRUB_CMDLINE_LINUX_DEFAULT="\(.*\)"$/\1/p' $f)
[ -n "$cur" ] || { echo "no GRUB_CMDLINE_LINUX_DEFAULT=\"...\" line in $f"; exit 1; }
case " $cur " in
    *" $KARGS "*) ;;
    *) sed -i "s|^GRUB_CMDLINE_LINUX_DEFAULT=\".*\"\$|GRUB_CMDLINE_LINUX_DEFAULT=\"$cur $KARGS\"|" $f ;;
esac
grep -E '^GRUB_' $f
update-grub 2>&1 | tail -n 3
grep -q -- "$KARGS" /boot/grub/grub.cfg || { echo "grub.cfg hasn't the serial console"; exit 1; }
! grep -q cryptomount /boot/grub/grub.cfg || { echo "grub.cfg has a cryptomount (/boot is plain)"; exit 1; }
! grep -qE '^[[:space:]]*(menuentry|submenu) .*\(on /dev/' /boot/grub/grub.cfg || { echo "grub.cfg names another system"; exit 1; }
id "$USERNAME"; hostname
SH
}

[[ $# -eq 4 ]] || die "usage: $0 NAME ISO TEST_IMG WORK_DIR"
name=$1
[[ $name == debian14 ]] || die "NAME is debian14, not '$name'"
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
DEBIAN14_GUEST=$name DEBIAN14_GUEST_SETUP=$work/setup.sh DISK_DIR=$wdir ADD_SSH_KEY=$add_key \
    bash "$here/realworld/debian14-bootstrap-qemu.sh" "$img" "$iso" "$work/dq" "$(free_port)" \
    </dev/null >install.log 2>&1 || rc=$?
echo "The install took $(( $(date +%s) - t0 )) s (exit $rc)"
cp "$work/dq/bootstrap.log" bootstrap.log 2>/dev/null || :
cp "$work/dq/console-rescue.log" install-serial.log 2>/dev/null || :
cp "$work/dq/console-debian14.log" first-boot-serial.log 2>/dev/null || :
cp "$work/dq/typer-debian14.log" first-boot-typer.log 2>/dev/null || :
for f in "$work"/dq/screen-debian14-*.png; do
    if [[ -f $f ]]; then cp "$f" "first-boot-${f##*/screen-debian14-}"; fi
done
cp "$work/dq/guest-setup.log" guest-setup.log 2>/dev/null || :
[[ $rc == 0 && $(tail -n 1 install.log) == INSTALLED ]] || {
    tail -n 20 install.log >&2
    die "the install failed (exit $rc); see install.log, bootstrap.log, install-serial.log, first-boot-*.png and guest-setup.log"
}
mv internal.qcow2 "$DISK"
cp "$work/dq/vars.fd" uefi-vars.fd
install -m 600 "$work/dq/keys/disk-passphrase" console-passphrase
install -m 600 "$work/dq/keys/id_ed25519" id_ed25519
install -m 644 "$work/dq/keys/id_ed25519.pub" id_ed25519.pub
rm -rf "$work/dq"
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
grep -aqi "please unlock disk $RMAP" check-boot-serial.log ||
    die "cryptroot's passphrase prompt never showed on the serial console; see $wdir/check-boot-serial.log"
# The login prompt (systemd's serial-getty on ttyS0) can come a moment after sshd's.
for _ in $(seq 30); do grep -aqE "(^|[^[:alnum:]])$name login:" check-boot-serial.log && break; sleep 2; done
grep -aqE "(^|[^[:alnum:]])$name login:" check-boot-serial.log ||
    die "no login prompt on ttyS0 in the serial console; see $wdir/check-boot-serial.log"
# shellcheck disable=SC2016  # run in the guest
timeout 600 "${ssh_root[@]}" 'exec 2>&1; fail=0
    t() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }
    s=$(systemctl is-system-running --wait); f=$(systemctl --failed --no-legend --plain)
    echo "state: $s"; echo "failed: $f"; uname -r; cat /proc/cmdline; efibootmgr -v | grep -Ev "^ +(dp|data):"
    findmnt -R /; swapon --show; grep -v "^#" /etc/fstab; grep -v "^#" /etc/crypttab; lsblk -o NAME,SIZE,FSTYPE,LABEL; zpool status -P tank
    t "the boot finished, no unit failed" "[ \"\$s\" = running ] && [ -z \"\$f\" ]"
    t "hostname debian14" "[ \"\$(hostname)\" = debian14 ]"
    t "the command line: d-i'"'"'s quiet, then the serial console" "grep -qE \" ro quiet console=tty0 console=ttyS0,115200n8( |\\\$)\" /proc/cmdline"
    t "/ XFS on /dev/mapper/'"$RMAP"', /home btrfs on '"$HMAP"', the pool tank ONLINE on '"$TMAP"' at /tank" "[ \"\$(findmnt -no FSTYPE,SOURCE / | tr -s \" \")\" = \"xfs /dev/mapper/'"$RMAP"'\" ] && [ \"\$(findmnt -no FSTYPE,SOURCE /home | tr -s \" \")\" = \"btrfs /dev/mapper/'"$HMAP"'\" ] && [ \"\$(findmnt -no FSTYPE /tank)\" = zfs ] && zpool status -P tank | grep -qE \"^[[:space:]]+/dev/mapper/'"$TMAP"'[[:space:]]+ONLINE\""
    t "crypttab: the root'"'"'s line none, /home'"'"'s and tank'"'"'s their key files" "[ \"\$(grep -cv \"^#\" /etc/crypttab)\" = 3 ] && grep -qE \"^'"$RMAP"' UUID=\\S+ none luks,discard\\\$\" /etc/crypttab && grep -qE \"^'"$HMAP"' UUID=\\S+ /etc/cryptsetup-keys.d/'"$HMAP"'.key luks,discard\\\$\" /etc/crypttab && grep -qE \"^'"$TMAP"' UUID=\\S+ /etc/cryptsetup-keys.d/'"$TMAP"'.key luks,discard\\\$\" /etc/crypttab"
    t "the firmware booted \\EFI\\debian\\shimx64.efi" "efibootmgr -v | grep -E \"^Boot\$(efibootmgr | sed -n \"s/^BootCurrent: //p\")\" | grep -qi EFI.debian.shimx64.efi"
    t "zfs-dkms'"'"'s module is loaded" "modinfo -n zfs | grep -q /updates/dkms/ && [ -d /sys/module/zfs ]"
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
