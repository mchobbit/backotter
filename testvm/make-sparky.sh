#!/usr/bin/env bash
# Build the sparky test guest: SparkyLinux 8.4 "Seven Sisters" (Debian 13
# base, Xfce, systemd) laid out as its Calamares 3.3.14 does "Erase disk"
# with "Encrypt system": GPT, a 300 MiB ESP (GPT name EFI) at /boot/efi, then
# one LUKS1 volume (GPT name root) holding an ext4 / with /boot in it, no
# swap; crypttab "luks-U UUID=U /crypto_keyfile.bin
# luks,discard,keyscript=/bin/cat", the key file in the initramfs,
# GRUB_ENABLE_CRYPTODISK=y, shim and Debian's signed GRUB in EFI/Sparky with
# grub-install's NVRAM entry "Sparky", a copy of that directory in
# EFI/debian and GRUB at the fallback EFI/boot/bootx64.efi; so GRUB asks for
# the passphrase at every boot and nothing else does (docs/design/sparky.md).
# It is installed as BackShot1 installs SparkyLinux on the A100, by
# realworld/sparky-bootstrap.sh on the rescue stick, in QEMU, through
# realworld/sparky-bootstrap-qemu.sh's SPARKY_GUEST mode, onto the farm's
# virtio disk; then made a farm guest.
#
# Usage: ./make-sparky.sh NAME ISO TEST_IMG WORK_DIR
#   e.g. ./make-sparky.sh sparky /bkoscratch/rebuild-inputs/sparky-8.4/sparkylinux-8.4-x86_64-xfce.iso \
#            ~/backotter-work/images/linux/test/IMG vms/sparky
#
# NAME is the guest, sparky (osrel.rs takes every SparkyLinux 8).  ISO is
# sparkylinux-8.4-x86_64-xfce.iso (sparky-bootstrap.sh checks its pinned
# sha256).  TEST_IMG is a rescue image from "make-img.sh --test" (copied,
# never written).  stick/add-ssh-key.sh is taken from ADD_SSH_KEY, else
# ../stick, else ~/backotter-work/stick (a rebuild's fixed copy of testvm/
# has no stick/ beside it).  The scratch (the stick's copy, the fake backup
# drive with the ISO: ~5 GiB) is in TMPDIR, the disk in WORK_DIR; the install
# VM has 8 GiB of RAM.  The install reaches Debian's archive through QEMU's
# user network (openssh-server), so the host must too.
#
# The installer's first boot (from NVRAM, console-boot.py typing the
# passphrase at GRUB's prompt, as the rehearsal types it) runs the farm's
# setup: root and "tester" one password (the bootstrap gives both a random
# one, whose /root/tester-password goes), and the kernel's console on the
# serial port too: GRUB_CMDLINE_LINUX_DEFAULT keeps the installer's words and
# gets "console=tty0 console=ttyS0,115200n8" after them.  GRUB's own prompt
# needs no change: it is on OVMF's console, which the serial port carries.
# The kernel's words are for what comes after it: cryptroot asks on the last
# console=, so if the key file no longer opened the volume, "Please unlock
# disk" would be in the serial log, which is where ht1.sh looks to tell that
# the initramfs asked nothing.  Nothing else changes: lightdm's autologin and
# Xfce stay, as do GRUB's other settings, the ESP and the NVRAM entry;
# console-boot.py types console-passphrase at GRUB on every later boot
# (vm_boot, compare.py, vm-update, HoltTest).  root's SSH key is the
# rehearsal's id_ed25519 (key only, as the bootstrap sets sshd); the host
# key the rehearsal's fresh one.  The check boot boots it alone, as
# vm-run-options says, with --snapshot, and checks it.  No package is updated
# here: vm-update's Linux.apt does that.
#
# Results, in WORK_DIR:
#   NAME.qcow2            the guest's 32 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" taken after the check boot
#   console-passphrase    the LUKS passphrase GRUB asks for (mode 600, no
#                         final newline)
#   uefi-vars.fd          its OVMF variable store, with grub-install's entry
#                         "Sparky" (\EFI\Sparky\shimx64.efi) first in
#                         BootOrder.  The A100 boots through that entry, not
#                         through the fallback, so the guest's every boot
#                         (ht1.sh's source and restored boots: GVARS) takes a
#                         copy of this store
#   vm-run-options        "--uefi --no-secure-boot --guest-vars uefi-vars.fd
#                         --disk-serials BKOSPKTEST --memory 4096": Secure Boot
#                         off, as on the A100; the install disk's serial, so
#                         that any by-id name the install recorded stays right
#   root-password         the password of root and of "tester" (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root
#   install.log           sparky-bootstrap-qemu.sh's output; bootstrap.log,
#                         sparky-bootstrap.sh's own; install-serial.log, the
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
# Needs: what sparky-bootstrap-qemu.sh does (qemu-system-x86_64 with KVM,
# OVMF, qemu-img, mkfs.xfs, sfdisk, ssh, ssh-keygen, openssl, python3).
# Runs as an ordinary user in the kvm group.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

ISO_NAME=sparkylinux-8.4-x86_64-xfce.iso
BOOT_TIMEOUT=900
USERNAME=tester
# The farm's words after the installer's GRUB_CMDLINE_LINUX_DEFAULT.
KARGS="console=tty0 console=ttyS0,115200n8"
# --guest-vars: the installer's NVRAM entry, as the A100 boots it.
# --disk-serials: the disk keeps the serial it was installed with (as
# kubuntu2604, peppermint and tuxedo do).
RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOSPKTEST --memory 4096"

here=$(dirname "$(realpath "$0")")
die() { echo "make-sparky: $*" >&2; exit 1; }

# setup_script HASH: the first boot's setup, run as root by bash -s (the
# password's hash in it, never on a command line).  The farm's words go once
# into /etc/default/grub's one GRUB_CMDLINE_LINUX_DEFAULT line, which the
# grubcfg module wrote in single quotes (a second run changes nothing).
setup_script() {
    printf 'HASH=%q KARGS=%q USERNAME=%q\n' "$1" "$KARGS" "$USERNAME"
    cat <<'SH'
set -euo pipefail
printf 'root:%s\n%s:%s\n' "$HASH" "$USERNAME" "$HASH" | chpasswd -e
unset HASH
rm -f /root/tester-password
f=/etc/default/grub
[ "$(grep -c '^GRUB_CMDLINE_LINUX_DEFAULT=' $f)" = 1 ] || { echo "not one GRUB_CMDLINE_LINUX_DEFAULT line in $f"; exit 1; }
cur=$(sed -n "s/^GRUB_CMDLINE_LINUX_DEFAULT='\(.*\)'\$/\1/p" $f)
[ -n "$cur" ] || { echo "no GRUB_CMDLINE_LINUX_DEFAULT='...' line in $f"; exit 1; }
case " $cur " in
    *" $KARGS "*) ;;
    *) sed -i "s|^GRUB_CMDLINE_LINUX_DEFAULT='.*'\$|GRUB_CMDLINE_LINUX_DEFAULT='$cur $KARGS'|" $f ;;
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
[[ $name == sparky ]] || die "NAME is sparky, not '$name'"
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
# keep_evidence: a failure's state into WORK_DIR/failed-<time>/ (the farm's
# failures go to /bkoscratch, CLAUDE.md), before the work dir goes: the
# rehearsal's logs, facts and screens, its OVMF variables, the
# check boot's vm-run.log, and the keys (the passphrase and SSH key, mode
# 600, for the disk left in WORK_DIR); never the stick's copy, the fake
# mybig512 with the ISO, the sockets or setup.sh.
keep_evidence() {
    local d f
    d=$wdir/failed-$(date +%Y%m%dT%H%M%S)
    mkdir -p "$d"
    for f in "$work"/sq/*.log "$work"/sq/*.txt "$work"/sq/*.png "$work"/sq/vars.fd "$work"/vm-run.log; do
        if [[ -f $f ]]; then cp -p "$f" "$d/"; fi
    done
    for f in disk-passphrase id_ed25519 id_ed25519.pub; do
        if [[ -f $work/sq/keys/$f ]]; then install -m 600 "$work/sq/keys/$f" "$d/$f"; fi
    done
    echo "make-sparky: the failure's logs, screens and NVRAM are in $d" >&2
}
cleanup() {
    local rc=$?
    # (|| :, for set -e: a check boot's VM that is gone already fails the kill,
    # which ended this trap here, the evidence not kept and $work left.)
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
SPARKY_GUEST=$name SPARKY_GUEST_SETUP=$work/setup.sh DISK_DIR=$wdir ADD_SSH_KEY=$add_key \
    bash "$here/realworld/sparky-bootstrap-qemu.sh" "$img" "$iso" "$work/sq" "$(free_port)" \
    </dev/null >install.log 2>&1 || rc=$?
echo "The install took $(( $(date +%s) - t0 )) s (exit $rc)"
cp "$work/sq/bootstrap.log" bootstrap.log 2>/dev/null || :
cp "$work/sq/console-rescue.log" install-serial.log 2>/dev/null || :
cp "$work/sq/console-sparky.log" first-boot-serial.log 2>/dev/null || :
cp "$work/sq/guest-setup.log" guest-setup.log 2>/dev/null || :
[[ $rc == 0 && $(tail -n 1 install.log) == INSTALLED ]] || {
    tail -n 20 install.log >&2
    die "the install failed (exit $rc); see install.log, bootstrap.log, install-serial.log, first-boot-serial.log and guest-setup.log"
}
mv internal.qcow2 "$DISK"
cp "$work/sq/vars.fd" uefi-vars.fd
install -m 600 "$work/sq/keys/disk-passphrase" console-passphrase
install -m 600 "$work/sq/keys/id_ed25519" id_ed25519
install -m 644 "$work/sq/keys/id_ed25519.pub" id_ed25519.pub
rm -rf "$work/sq"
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
# shellcheck disable=SC2016  # run in the guest
timeout 600 "${ssh_root[@]}" 'exec 2>&1; fail=0
    t() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }
    s=$(systemctl is-system-running --wait); f=$(systemctl --failed --no-legend --plain)
    echo "state: $s"; echo "failed: $f"; uname -r; cat /proc/cmdline; efibootmgr -v | grep -Ev "^ +(dp|data):"
    findmnt -R /; swapon --show; cat /etc/fstab /etc/crypttab; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL
    find /boot/efi -type f | sort; df -B1 / /boot/efi
    t "the boot finished, no unit failed" "[ \"\$s\" = running ] && [ -z \"\$f\" ]"
    t "hostname sparky" "[ \"\$(hostname)\" = sparky ]"
    t "os-release says SparkyLinux 8" "grep -qx ID=sparky /etc/os-release && grep -qE \"^VERSION_ID=.?8[.]\" /etc/os-release"
    t "the command line: the installer words, then the serial console" "grep -qE \"quiet cryptdevice=UUID=([0-9a-f-]{36}):luks-\\\\1 root=/dev/mapper/luks-\\\\1 splash console=tty0 console=ttyS0,115200n8( |\\\$)\" /proc/cmdline"
    t "/ is ext4 on /dev/mapper/luks-<UUID> of vda2 (LUKS1), the ESP vda1 at /boot/efi" "[ \"\$(findmnt -no FSTYPE /)\" = ext4 ] && [ \"\$(findmnt -no SOURCE /)\" = /dev/mapper/luks-\$(cryptsetup luksUUID /dev/vda2) ] && cryptsetup luksDump /dev/vda2 | grep -qE \"^Version:\s*1\\\$\" && [ \"\$(findmnt -no SOURCE /boot/efi)\" = /dev/vda1 ]"
    t "crypttab: the installer line, the key file in it, its only one" "[ \"\$(grep -cv \"^#\" /etc/crypttab)\" = 1 ] && grep -v \"^#\" /etc/crypttab | grep -qE \"^luks-([0-9a-f-]{36}) +UUID=\\\\1 +/crypto_keyfile.bin luks,discard,keyscript=/bin/cat\\\$\""
    t "the key file opens the volume" "cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin /dev/vda2"
    t "the firmware booted \\EFI\\Sparky\\shimx64.efi" "efibootmgr -v | grep -E \"^Boot\$(efibootmgr | sed -n \"s/^BootCurrent: //p\")\" | grep -qi EFI.Sparky.shimx64.efi"
    t "the ESP: shim and GRUB in EFI/Sparky and EFI/debian, GRUB as the fallback" "e=/boot/efi/EFI; ( for x in sparky/shimx64.efi sparky/grubx64.efi sparky/grub.cfg debian/shimx64.efi debian/grubx64.efi debian/grub.cfg; do [ -s \$e/\$x ] || exit 1; done ) && cmp -s \$e/boot/bootx64.efi \$e/sparky/grubx64.efi"
    t "sshd is enabled; root and tester have one password" "systemctl is-enabled -q ssh.service && r=\$(getent shadow root | cut -d: -f2) && case \$r in [\$]6[\$]*) true ;; *) false ;; esac && [ \"\$r\" = \"\$(getent shadow tester | cut -d: -f2)\" ]"
    t "no /root/tester-password" "[ ! -e /root/tester-password ]"
    exit $fail' </dev/null >check-boot.txt || { cat check-boot.txt >&2; die "the check boot isn't right; see check-boot.txt"; }
grep -E '^(ok|FAIL)  ' check-boot.txt
# The kernel's console is on the serial port (its login prompt can come a
# moment after sshd's), and the initramfs asked nothing there.
for _ in $(seq 30); do grep -aqE "(^|[^[:alnum:]])$name login:" check-boot-serial.log && break; sleep 2; done
grep -aqE "(^|[^[:alnum:]])$name login:" check-boot-serial.log ||
    die "no login prompt on ttyS0 in the serial console; see $wdir/check-boot-serial.log"
! grep -aqi 'please unlock disk' check-boot-serial.log ||
    die "the initramfs asked for the passphrase too (the key file should open the volume); see $wdir/check-boot-serial.log"
timeout 60 "${ssh_root[@]}" 'sync; systemctl poweroff' </dev/null 2>/dev/null || :
for _ in $(seq 60); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 2; done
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
