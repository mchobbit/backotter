#!/usr/bin/env bash
# Build the avlinux25luks test guest: AV Linux MX Edition 25.3.1 "Ease" (MX
# Linux 25 and Debian 13 underneath, systemd, a Liquorix kernel) laid out as its
# installer, minstall (gazelle-installer 26.11mx25), does "Regular install using
# the entire disk" with "Encrypt" and nothing else changed: GPT, a 256 MiB ESP
# at /boot/efi, a plain ext4 /boot, one LUKS2 volume with an ext4 / and /home in
# it; crypttab "luks-U UUID=U none luks,..." with no keyscript, the swap file
# /swap/swap, shim and Debian's signed GRUB in EFI/AVL-MXe with the NVRAM entry
# "AVL-MXe" (docs/design/av-linux.md).  It is installed as BackShot1 installs AV
# Linux on a testbed, by realworld/avlinux-bootstrap.sh on the rescue stick, in
# QEMU, through realworld/avlinux-bootstrap-qemu.sh's AVL_GUEST mode, onto the
# farm's virtio disk, but not adopted by BackShot1; then made a farm guest.
#
# It built avlinux25luks on Cinqcent on 2027-01-01, all its checks ok: the
# install took 427 s, the guest 13 GiB on disk.  HoltTest1 passed on it that day
# (run avl1, docs/design/av-linux.md).
#
# Usage: ./make-avlinux.sh NAME ISO TEST_IMG WORK_DIR
#   e.g. ./make-avlinux.sh avlinux25luks \
#            /bkoscratch/rebuild-inputs/avlinux2531/AVL_MXe-25.3.1-E-XFCE4_x64.iso \
#            ~/backotter-work/images/linux/test/IMG /bkoscratch/avlinux-wt/vms/avlinux25luks
#
# NAME is the guest, avlinux25luks: a private one, neither registered nor
# published; HoltTest1 reads it through HT_GUEST_DIR=WORK_DIR, whose last part
# must therefore be avlinux25luks.  ISO is AVL_MXe-25.3.1-E-XFCE4_x64.iso
# (avlinux-bootstrap.sh checks its pinned sha256).  TEST_IMG is a rescue image
# from "make-img.sh --test" (copied, never written).  stick/add-ssh-key.sh is
# taken from ADD_SSH_KEY, else ../stick, else ~/backotter-work/stick.  The
# scratch (the stick's copy, the fake backup drive with the ISO: ~8 GiB, an
# estimate) is in TMPDIR, the disk in WORK_DIR; the install VM has 8 GiB of RAM:
# `cmp-run.sh --reserve 11 12`, as the rehearsal.  The install reaches Debian's
# archive through QEMU's user network (openssh-server), so the host must too.
#
# The installer's first boot (from NVRAM, the passphrase typed blind at
# Plymouth's prompt, as in the rehearsal) runs the farm's setup:
#   - root and "tester" get one password (the bootstrap gives tester a random
#     one, whose /root/tester-password goes, and leaves root locked);
#   - GRUB_CMDLINE_LINUX_DEFAULT keeps the installer's "quiet threadirqs
#     splash" and gets "console=tty0 console=ttyS0,115200n8 plymouth.enable=0"
#     after it.  The kernel's console is on the serial port too, systemd starts
#     a getty there, and cryptroot asks on the last console=: "Please unlock
#     disk luks-U: ", which console-boot.py answers.  plymouth.enable=0 because
#     Plymouth would ask on the screen instead, where nothing on the farm looks.
#     It is a word of the command line only: Plymouth stays installed, in the
#     initramfs too.
# Nothing else changes: LightDM and the desktops, ConnMan, the ESP and the NVRAM
# entry stay as installed.  root's SSH key is the rehearsal's id_ed25519 (key
# only, as the bootstrap sets sshd); the host key the rehearsal's fresh one.
# The check boot boots it alone, as vm-run-options says, with --snapshot, and
# checks it.  No package is updated here.
#
# Results, in WORK_DIR:
#   NAME.qcow2            the guest's 32 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" taken after the check boot
#   console-passphrase    the LUKS passphrase (mode 600, no final newline)
#   uefi-vars.fd          its OVMF variable store, with the installer's entry
#                         "AVL-MXe" (\EFI\AVL-MXe\shimx64.efi) first in
#                         BootOrder.  A testbed boots through that entry, so the
#                         guest's every boot (ht1.sh's source and restored
#                         boots: GVARS) takes a copy of this store
#   vm-run-options        "--uefi --no-secure-boot --guest-vars uefi-vars.fd
#                         --disk-serials BKOAVLTEST --memory 4096": Secure Boot
#                         off, as the unsigned kernel needs; the install disk's
#                         serial, so that any by-id name the install recorded
#                         stays right
#   root-password         the password of root and of "tester" (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root
#   install.log           avlinux-bootstrap-qemu.sh's output; bootstrap.log,
#                         avlinux-bootstrap.sh's own; install-serial.log, the
#                         rescue stick's serial console; first-boot-serial.log,
#                         the installed disk's first boot; guest-setup.log
#   check-boot.txt, check-boot-serial.log
#
# On a failure, WORK_DIR/failed-<time>/ keeps the rest of the evidence
# (keep_evidence): the rehearsal's console and QEMU logs, its screenshots and
# facts, its OVMF variables (vars.fd), the check boot's vm-run.log, and the
# keys for the disk left in WORK_DIR (internal.qcow2 when the install
# failed).
#
# Needs: what avlinux-bootstrap-qemu.sh does (qemu-system-x86_64 with KVM, OVMF,
# qemu-img, mkfs.ext4, sfdisk, ssh, ssh-keygen, openssl, python3).  Runs as an
# ordinary user in the kvm group.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

ISO_NAME=AVL_MXe-25.3.1-E-XFCE4_x64.iso
BOOT_TIMEOUT=900
USERNAME=tester
# The farm's words after the installer's GRUB_CMDLINE_LINUX_DEFAULT.
KARGS="console=tty0 console=ttyS0,115200n8 plymouth.enable=0"
# --guest-vars: the installer's NVRAM entry, as a testbed boots it.
# --disk-serials: the disk keeps the serial it was installed with (as
# mx254luks, lmde7 and tuxedo do).
RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOAVLTEST --memory 4096"

here=$(dirname "$(realpath "$0")")
REHEARSAL=$here/realworld/avlinux-bootstrap-qemu.sh
die() { echo "make-avlinux: $*" >&2; exit 1; }

# setup_script HASH: the first boot's setup, run as root by bash -s (the
# password's hash in it, never on a command line).  The farm's words go once
# into /etc/default/grub's one GRUB_CMDLINE_LINUX_DEFAULT line, which
# minstall wrote in double quotes (a second run changes nothing).
setup_script() {
    printf 'HASH=%q KARGS=%q USERNAME=%q\n' "$1" "$KARGS" "$USERNAME"
    cat <<'SH'
set -euo pipefail
printf 'root:%s\n%s:%s\n' "$HASH" "$USERNAME" "$HASH" | chpasswd -e
unset HASH
rm -f /root/tester-password
f=/etc/default/grub
[ "$(grep -c '^GRUB_CMDLINE_LINUX_DEFAULT=' $f)" = 1 ] || { echo "not one GRUB_CMDLINE_LINUX_DEFAULT line in $f"; exit 1; }
cur=$(sed -n 's/^GRUB_CMDLINE_LINUX_DEFAULT="\(.*\)"$/\1/p' $f)
[ -n "$cur" ] || { echo "no GRUB_CMDLINE_LINUX_DEFAULT=\"...\" line in $f"; exit 1; }
case " $cur " in
    *" $KARGS "*) ;;
    *) sed -i "s|^GRUB_CMDLINE_LINUX_DEFAULT=\".*\"\$|GRUB_CMDLINE_LINUX_DEFAULT=\"$cur $KARGS\"|" $f ;;
esac
grep -E '^GRUB_' $f
update-grub 2>&1 | tail -n 3
grep -q -- "$KARGS" /boot/grub/grub.cfg || { echo "grub.cfg hasn't the serial console"; exit 1; }
! grep -qE '^[[:space:]]*(menuentry|submenu) .*\(on /dev/' /boot/grub/grub.cfg || { echo "grub.cfg names another system"; exit 1; }
id "$USERNAME"; hostname
SH
}

# check_script: the check boot's checks, run as root by bash -s; first its
# facts, then what isn't known to be right or wrong ("note").  All in one
# function, so that bash has read its whole input before anything in it could.
check_script() {
    printf 'NAME=%q KARGS=%q USERNAME=%q\n' "$name" "$KARGS" "$USERNAME"
    cat <<'SH'
fail=0
t() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }
src() { readlink -f "$(findmnt -no SOURCE "$1")"; }
hash_of() { getent shadow "$1" | cut -d: -f2; }
entry() { efibootmgr -v | grep "^Boot$(efibootmgr | sed -n 's/^BootCurrent: //p')"; }
checks() {
    state=$(systemctl is-system-running --wait); failed=$(systemctl --failed --no-legend --plain | sed 's/ .*//')
    U=$(cryptsetup luksUUID /dev/vda3)
    echo "root volume: luks-$U"
    uname -r; cat /proc/cmdline; efibootmgr -v | grep -Ev '^ +(dp|data):'
    findmnt -R /; swapon --show; cat /etc/fstab /etc/crypttab; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL
    find /boot/efi -type f | sort; df -B1 / /boot /boot/efi
    echo "note  failed units:" ${failed:-none}
    echo "note  swap:" $(swapon --show=NAME --noheadings)
    t "the boot is over, says systemd: $state" 'case $state in running|degraded) true ;; *) false ;; esac'
    t "hostname $NAME" '[ "$(hostname)" = "$NAME" ]'
    t "lsb-release says AV Linux, os-release Debian 13" \
        'grep -qx DISTRIB_ID=AVL_MXe /etc/lsb-release && grep -qx ID=debian /etc/os-release && grep -qx "VERSION_ID=\"13\"" /etc/os-release'
    # The kernel puts its own CONFIG_CMDLINE before GRUB's words.
    t "GRUB's words on the command line: the installer's, then the farm's" \
        'grep -qxE "([^ ]+ +)*BOOT_IMAGE=/vmlinuz-[^ ]+ root=UUID=[0-9a-f-]{36} ro quiet threadirqs splash $KARGS ?" /proc/cmdline'
    t "/ is ext4 on the LUKS2 volume of vda3, /home in it, /boot on vda2, the ESP on vda1" \
        '[ "$(findmnt -no FSTYPE /) $(findmnt -no TARGET --target /home)" = "ext4 /" ] && cryptsetup luksDump /dev/vda3 | grep -qE "^Version:[[:space:]]+2\$" &&
         [ "$(src /)" = "$(readlink -f "/dev/mapper/luks-$U")" ] && [ "$(src /boot) $(src /boot/efi)" = "/dev/vda2 /dev/vda1" ]'
    t "crypttab: the installer's one line, no keyscript" '[ "$(cat /etc/crypttab)" = "luks-$U UUID=$U none luks,no-read-workqueue,no-write-workqueue,discard" ]'
    t "the swap file is on" 'swapon --show=NAME --noheadings | grep -qx /swap/swap'
    t "the display manager, ConnMan and cron are active, no plymouthd" \
        'systemctl is-active -q display-manager.service && systemctl is-active -q connman.service && systemctl is-active -q cron.service && ! ps -eo comm= | grep -qx plymouthd'
    t "the firmware booted \\EFI\\AVL-MXe\\shimx64.efi" 'entry | grep -qi "EFI.AVL-MXe.shimx64.efi"'
    t "sshd is enabled; root and $USERNAME have one password" \
        'systemctl is-enabled -q ssh.service && case $(hash_of root) in "\$6\$"*) true ;; *) false ;; esac && [ "$(hash_of root)" = "$(hash_of "$USERNAME")" ]'
    t "no /root/tester-password, nothing of BackShot1's" '[ ! -e /root/tester-password ] && [ ! -e /etc/backshot1 ] && [ ! -e /usr/local/lib/backshot1 ]'
}
checks </dev/null 2>&1; exit $fail
SH
}

[[ $# -eq 4 ]] || die "usage: $0 NAME ISO TEST_IMG WORK_DIR"
name=$1
[[ $name == avlinux25luks ]] || die "NAME is avlinux25luks, not '$name'"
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
for t in qemu-system-x86_64 qemu-img mkfs.ext4 sfdisk openssl python3 ssh ssh-keygen; do
    command -v $t >/dev/null || die "needs $t"
done
DISK=$name.qcow2
mkdir -p "$4"
cd "$4"
wdir=$(pwd)
[[ -e $DISK ]] && die "$4/$DISK already exists; move it away to rebuild"

work=$(mktemp -d)
qemu_pid=""
# keep_evidence: a failure's state into WORK_DIR/failed-<time>/ (the farm's
# failures go to /bkoscratch, CLAUDE.md), before the work dir goes: the
# rehearsal's logs, facts and screens, its OVMF variables, the
# check boot's vm-run.log, and the keys (the passphrase and SSH key, mode
# 600, for the disk left in WORK_DIR); never the stick's copy, the drive with
# the ISO, the sockets or setup.sh.
keep_evidence() {
    local d f
    d=$wdir/failed-$(date +%Y%m%dT%H%M%S)
    mkdir -p "$d"
    for f in "$work"/avlinux/*.log "$work"/avlinux/*.txt "$work"/avlinux/*.png "$work"/avlinux/vars.fd "$work"/vm-run.log; do
        if [[ -f $f ]]; then cp -p "$f" "$d/"; fi
    done
    for f in disk-passphrase id_ed25519 id_ed25519.pub; do
        if [[ -f $work/avlinux/keys/$f ]]; then install -m 600 "$work/avlinux/keys/$f" "$d/$f"; fi
    done
    echo "make-avlinux: the failure's logs, screens and NVRAM are in $d" >&2
}
cleanup() {
    local rc=$?
    # (|| :, for set -e: a check boot's VM that is gone already fails the kill,
    # which would end this trap here, the evidence not kept and $work left.)
    [[ -z $qemu_pid ]] || kill "$qemu_pid" 2>/dev/null || :
    if ((rc != 0)); then keep_evidence || :; fi
    chmod -R u+w "$work"; rm -rf "$work"
}
trap cleanup EXIT

free_port() { python3 -c 'import socket; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", 0)); s.listen(); print(s.getsockname()[1])'; }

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
AVL_GUEST=$name AVL_GUEST_SETUP=$work/setup.sh DISK_DIR=$wdir ADD_SSH_KEY=$add_key \
    bash "$REHEARSAL" "$img" "$iso" - "$work/avlinux" "$(free_port)" \
    </dev/null >install.log 2>&1 || rc=$?
echo "The install took $(( $(date +%s) - t0 )) s (exit $rc)"
cp "$work/avlinux/bootstrap.log" bootstrap.log 2>/dev/null || :
cp "$work/avlinux/console-rescue.log" install-serial.log 2>/dev/null || :
cp "$work/avlinux/console-avlinux.log" first-boot-serial.log 2>/dev/null || :
cp "$work/avlinux/guest-setup.log" guest-setup.log 2>/dev/null || :
[[ $rc == 0 && $(tail -n 1 install.log) == INSTALLED ]] || {
    tail -n 20 install.log >&2
    die "the install failed (exit $rc); see install.log, bootstrap.log, install-serial.log, first-boot-serial.log and guest-setup.log"
}
mv internal.qcow2 "$DISK"
cp "$work/avlinux/vars.fd" uefi-vars.fd
install -m 600 "$work/avlinux/keys/disk-passphrase" console-passphrase
install -m 600 "$work/avlinux/keys/id_ed25519" id_ed25519
install -m 644 "$work/avlinux/keys/id_ed25519.pub" id_ed25519.pub
rm -rf "$work/avlinux"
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
check_script | timeout 900 "${ssh_root[@]}" 'bash -s' >check-boot.txt ||
    { cat check-boot.txt >&2; die "the check boot isn't right; see check-boot.txt"; }
grep -E '^(ok|FAIL|note)  ' check-boot.txt
# The prompts: the initramfs's on the serial port, where console-boot.py
# answered it, and none of GRUB's, whose /boot is plain.
root_vol=$(sed -n 's/^root volume: \(luks-[0-9a-f-]\{36\}\)$/\1/p' check-boot.txt)
[[ -n $root_vol ]] || die "check-boot.txt doesn't name the volume"
n=$({ grep -aoE "Please unlock disk $root_vol" check-boot-serial.log || true; } | wc -l)
((n > 0)) || die "the initramfs's passphrase prompt never showed on the serial console; see $wdir/check-boot-serial.log"
((n == 1)) || echo "note: the initramfs asked $n times (see $wdir/check-boot-serial.log)"
! grep -aqi 'enter passphrase for' check-boot-serial.log ||
    die "GRUB asked for a passphrase (/boot is plain: it should not); see $wdir/check-boot-serial.log"
echo "ok    the initramfs asked for the passphrase on the serial port"
# The getty on ttyS0 (systemd's, for the console= on the command line).
for _ in $(seq 30); do grep -aqE "(^|[^[:alnum:]])$name login:" check-boot-serial.log && break; sleep 2; done
grep -aqE "(^|[^[:alnum:]])$name login:" check-boot-serial.log ||
    die "no login prompt on ttyS0 in the serial console; see $wdir/check-boot-serial.log"
timeout 60 "${ssh_root[@]}" 'sync; systemctl poweroff' </dev/null 2>/dev/null || :
for _ in $(seq 90); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 2; done
kill "$qemu_pid" 2>/dev/null && die "the guest did not power off"
wait "$qemu_pid" 2>/dev/null || :
qemu_pid=""
# The passphrase in no log kept here (read by path, never a command line).
leaks=$(grep -laF -f console-passphrase ./*.log ./*.txt || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"
# ht1.sh's GV_ENTRY: the store has an entry on a disk partition, which the
# source's and the restored disk's boots must come through.
if command -v virt-fw-vars >/dev/null; then
    virt-fw-vars -i uefi-vars.fd --print 2>/dev/null | grep -qE '^Boot[0-9A-F]{4} .*devpath=Partition\(' ||
        die "uefi-vars.fd has no boot entry on a disk partition (virt-fw-vars --print)"
else
    echo "note: no virt-fw-vars here; uefi-vars.fd's entries not read back (check-boot.txt has efibootmgr's)"
fi

qemu-img snapshot -c fresh-install "$DISK"
echo "Done: $wdir/$DISK ($(du -h "$DISK" | cut -f1) on disk), snapshot \"fresh-install\""
