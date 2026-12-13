#!/usr/bin/env bash
# Build the tuxedo test guest: TUXEDO OS (TUXEDO-OS-202610191505.iso, Ubuntu
# 24.04 "noble" base, KDE Plasma, systemd) laid out as its tux-install.sh
# does the encrypted whole-disk install: GPT, p1 BOOT ext3 /boot (not
# encrypted), p2 EFI vfat /boot/efi, p3 CRYPT LUKS2 holding the LVM VG
# "system" with one LV "root", ext4 /; fllclean's fstab and crypttab
# ("crypt_dev_<p3> UUID=U none luks,discard"), initramfs-tools' cryptroot
# asking for the passphrase (no key file; on the serial console, as this
# guest's command line turns the image's Plymouth off, below), shim and GRUB
# in EFI/tuxedo with grub-install's NVRAM entry "TUXEDO OS", shim also at
# the fallback EFI/BOOT/BOOTX64.EFI (with fbx64.efi and mmx64.efi), and
# tuxedo-webfai-grub's EFI/BOOT/iPXE.efi with its NVRAM entry "iPXE
# WebFAI (wired LAN required)" (docs/design/tuxedo.md).  It is installed as
# BackShot1 installs TUXEDO OS on the Thinkpad, by
# realworld/tuxedo-bootstrap.sh on the rescue stick, in QEMU, through
# realworld/tuxedo-bootstrap-qemu.sh's TUXEDO_GUEST mode, onto the farm's
# virtio disk; then made a farm guest.
#
# Usage: ./make-tuxedo.sh NAME ISO TEST_IMG WORK_DIR
#   e.g. ./make-tuxedo.sh tuxedo /bkoscratch/rebuild-inputs/tuxedo/TUXEDO-OS-202610191505.iso \
#            /bkoscratch/rebuild-inputs/tuxedo-rescue/rescue-test.img vms/tuxedo
#
# NAME is the guest, tuxedo (one release so far: osrel.rs takes TUXEDO OS
# 24.04 only).  ISO is TUXEDO-OS-202610191505.iso (tuxedo-bootstrap.sh
# checks its pinned sha256).  TEST_IMG is a rescue image from "make-img.sh
# --test" (copied, never written).  stick/add-ssh-key.sh is taken from
# ADD_SSH_KEY, else ../stick, else ~/backotter-work/stick (a rebuild's fixed
# copy of testvm/ has no stick/ beside it).  The scratch (the stick's copy,
# the fake backup drive with the 5 GB ISO: ~7 GiB) is in TMPDIR, the disk in
# WORK_DIR; the install VM has 8 GiB of RAM.  The install reaches TUXEDO's
# archive through QEMU's user network (openssh-server), so the host must
# too.
#
# The installer's first boot (from NVRAM, the passphrase typed blind on the
# keyboard through QEMU's monitor, as the rehearsal types it: cryptroot asks
# on tty0) runs the farm's setup: root and "tester" one password (the
# bootstrap leaves root's locked and gives tester a random one, whose
# /root/tester-password goes), the text boot (multi-user.target: SDDM and
# Plasma stay installed), and the kernel's console on the serial port too:
# GRUB_CMDLINE_LINUX_DEFAULT keeps the installer's words ("quiet splash")
# and gets "console=tty0 console=ttyS0,115200n8 plymouth.enable=0" after
# them (the last console= is where cryptroot asks; plymouth.enable=0 turns
# off the image's Plymouth, so that it asks there), so that console-boot.py
# types console-passphrase at "Please unlock disk crypt_dev_vda3:" on every
# later boot (vm_boot, compare.py, vm-update, HoltTest).  Nothing else
# changes: crypttab, fstab, initramfs, ESP and NVRAM entries stay the
# installer's.  root's SSH key is the rehearsal's id_ed25519 (key only, as
# the bootstrap sets sshd); the host key the rehearsal's fresh one.  The
# check boot boots it alone, as vm-run-options says, with --snapshot, and
# checks it.  No package is updated here: vm-update's Linux.apt does that.
#
# Results, in WORK_DIR:
#   NAME.qcow2            the guest's 32 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" taken after the check boot
#   console-passphrase    the LUKS passphrase cryptroot asks for (mode 600, no
#                         final newline)
#   uefi-vars.fd          its OVMF variable store (OVMF_CODE_4M.fd's), with
#                         the installer's two entries: "TUXEDO OS"
#                         (\EFI\tuxedo\shimx64.efi) first in BootOrder, "iPXE
#                         WebFAI" (\EFI\BOOT\iPXE.efi) last.  The Thinkpad boots
#                         through the first, not through the fallback, so the
#                         guest's every boot (ht1.sh's source and restored
#                         boots: GVARS) takes a copy of this store
#   vm-run-options        "--uefi --no-secure-boot --guest-vars uefi-vars.fd
#                         --disk-serials BKOTUXTEST --memory 4096": Secure Boot
#                         off, as on the Thinkpad; the install disk's serial,
#                         so that any by-id name the install recorded stays
#                         right
#   root-password         the password of root and of "tester" (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root
#   install.log           tuxedo-bootstrap-qemu.sh's output; bootstrap.log,
#                         tuxedo-bootstrap.sh's own; install-serial.log, the
#                         rescue stick's serial console; guest-setup.log
#   check-boot.txt, check-boot-serial.log
#
# On a failure, WORK_DIR/failed-<time>/ keeps the rest of the evidence
# (keep_evidence): the rehearsal's console, QEMU and typer logs, its
# screenshots and facts, its OVMF variables (vars.fd), the check boot's
# vm-run.log, and the keys for the disk left in WORK_DIR (internal.qcow2
# when the install failed).
#
# Needs: what tuxedo-bootstrap-qemu.sh does (qemu-system-x86_64 with KVM,
# OVMF, qemu-img, mkfs.xfs, sfdisk, ssh, ssh-keygen, openssl, python3).
# Runs as an ordinary user in the kvm group.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

ISO_NAME=TUXEDO-OS-202610191505.iso
BOOT_TIMEOUT=900
USERNAME=tester
# The farm's words after the installer's GRUB_CMDLINE_LINUX_DEFAULT.
KARGS="console=tty0 console=ttyS0,115200n8 plymouth.enable=0"
# --guest-vars: the installer's NVRAM entries, as the Thinkpad boots them.
# --disk-serials: the disk keeps the serial it was installed with (as
# kubuntu2604 and peppermint do).
RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOTUXTEST --memory 4096"

here=$(dirname "$(realpath "$0")")
die() { echo "make-tuxedo: $*" >&2; exit 1; }

# setup_script HASH: the first boot's setup, run as root by bash -s (the
# password's hash in it, never on a command line).  GRUB's words go into
# /etc/default/grub's one GRUB_CMDLINE_LINUX_DEFAULT line, once (a second
# run changes nothing), and must be what grub-mkconfig reads after
# /etc/default/grub.d (90-tuxedo.cfg) too.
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
eff=$(bash -c '. "$1"; for g in "$1".d/*.cfg; do if [ -e "$g" ]; then . "$g"; fi; done; printf %s "$GRUB_CMDLINE_LINUX_DEFAULT"' sh $f)
case " $eff " in
    *" $KARGS "*) ;;
    *) echo "GRUB_CMDLINE_LINUX_DEFAULT is \"$eff\" after $f.d"; exit 1 ;;
esac
grep -hE '^GRUB_' $f $f.d/*.cfg 2>/dev/null || :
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
[[ $name == tuxedo ]] || die "NAME is tuxedo, not '$name'"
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
# rehearsal's logs, facts, screens and typer logs, its OVMF variables, the
# check boot's vm-run.log, and the keys (the passphrase and SSH key, mode
# 600, for the disk left in WORK_DIR); never the stick's copy, the fake
# mybig512 with the ISO, the sockets or setup.sh.
keep_evidence() {
    local d f
    d=$wdir/failed-$(date +%Y%m%dT%H%M%S)
    mkdir -p "$d"
    for f in "$work"/tq/*.log "$work"/tq/*.txt "$work"/tq/*.png "$work"/tq/vars.fd "$work"/vm-run.log; do
        if [[ -f $f ]]; then cp -p "$f" "$d/"; fi
    done
    for f in disk-passphrase id_ed25519 id_ed25519.pub; do
        if [[ -f $work/tq/keys/$f ]]; then install -m 600 "$work/tq/keys/$f" "$d/$f"; fi
    done
    echo "make-tuxedo: the failure's logs, screens and NVRAM are in $d" >&2
}
cleanup() {
    local rc=$?
    [[ -n $qemu_pid ]] && kill "$qemu_pid" 2>/dev/null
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
TUXEDO_GUEST=$name TUXEDO_GUEST_SETUP=$work/setup.sh DISK_DIR=$wdir ADD_SSH_KEY=$add_key \
    bash "$here/realworld/tuxedo-bootstrap-qemu.sh" "$img" "$iso" "$work/tq" "$(free_port)" \
    </dev/null >install.log 2>&1 || rc=$?
echo "The install took $(( $(date +%s) - t0 )) s (exit $rc)"
cp "$work/tq/bootstrap.log" bootstrap.log 2>/dev/null || :
cp "$work/tq/console-rescue.log" install-serial.log 2>/dev/null || :
cp "$work/tq/guest-setup.log" guest-setup.log 2>/dev/null || :
[[ $rc == 0 && $(tail -n 1 install.log) == INSTALLED ]] || {
    tail -n 20 install.log >&2
    die "the install failed (exit $rc); see install.log, bootstrap.log, install-serial.log and guest-setup.log"
}
mv internal.qcow2 "$DISK"
cp "$work/tq/vars.fd" uefi-vars.fd
install -m 600 "$work/tq/keys/disk-passphrase" console-passphrase
install -m 600 "$work/tq/keys/id_ed25519" id_ed25519
install -m 644 "$work/tq/keys/id_ed25519.pub" id_ed25519.pub
rm -rf "$work/tq"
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
grep -aqi 'please unlock disk crypt_dev_vda3' check-boot-serial.log ||
    die "cryptroot's passphrase prompt never showed on the serial console; see $wdir/check-boot-serial.log"
# shellcheck disable=SC2016  # run in the guest
timeout 600 "${ssh_root[@]}" 'exec 2>&1; fail=0
    t() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }
    s=$(systemctl is-system-running --wait); f=$(systemctl --failed --no-legend --plain)
    echo "state: $s"; echo "failed: $f"; uname -r; cat /proc/cmdline; efibootmgr -v | grep -Ev "^ +(dp|data):"
    findmnt -R /; swapon --show; cat /etc/fstab /etc/crypttab; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL; lvs
    find /boot/efi -type f | sort; df -B1 / /boot /boot/efi
    t "the boot finished, no unit failed" "[ \"\$s\" = running ] && [ -z \"\$f\" ]"
    t "hostname tuxedo" "[ \"\$(hostname)\" = tuxedo ]"
    t "os-release says TUXEDO OS 24.04" "grep -qx ID=tuxedo /etc/os-release && grep -qxE VERSION_ID=.24.04. /etc/os-release"
    t "multi-user.target is the default" "[ \"\$(systemctl get-default)\" = multi-user.target ]"
    t "the command line: the installer words, then the serial console; no cryptdevice=" "grep -qE \"quiet splash console=tty0 console=ttyS0,115200n8 plymouth.enable=0( |\\\$)\" /proc/cmdline && ! grep -q cryptdevice= /proc/cmdline"
    t "/ is ext4 on system-root over crypt_dev_vda3 (LUKS2 on vda3), /boot vda1 ext3, /boot/efi vda2" "[ \"\$(findmnt -no SOURCE /)\" = /dev/mapper/system-root ] && [ \"\$(findmnt -no FSTYPE /)\" = ext4 ] && cryptsetup status crypt_dev_vda3 | grep -qE \"device: +/dev/vda3\\\$\" && cryptsetup luksDump /dev/vda3 | grep -qE \"^Version:\\s*2\\\$\" && [ \"\$(findmnt -no SOURCE /boot)\" = /dev/vda1 ] && [ \"\$(findmnt -no FSTYPE /boot)\" = ext3 ] && [ \"\$(findmnt -no SOURCE /boot/efi)\" = /dev/vda2 ]"
    t "crypttab: the installer line (fllclean), its only one" "[ \"\$(cat /etc/crypttab)\" = \"\$(printf \"crypt_dev_vda3\\t\\tUUID=%s\\t\\tnone    luks,discard\" \"\$(cryptsetup luksUUID /dev/vda3)\")\" ]"
    t "the firmware booted \\EFI\\tuxedo\\shimx64.efi; the iPXE WebFAI entry is there" "efibootmgr -v | grep -E \"^Boot\$(efibootmgr | sed -n \"s/^BootCurrent: //p\")\" | grep -qi EFI.tuxedo.shimx64.efi && efibootmgr -v | grep -E \"^Boot[0-9A-F]{4}\" | grep -qi EFI.BOOT.iPXE.efi"
    t "the ESP: EFI/BOOT has shim as BOOTX64.EFI, fbx64, mmx64 and iPXE; EFI/tuxedo has GRUB" "e=/boot/efi/EFI; ( for x in BOOT/BOOTX64.EFI BOOT/fbx64.efi BOOT/mmx64.efi BOOT/iPXE.efi tuxedo/shimx64.efi tuxedo/grubx64.efi tuxedo/BOOTX64.CSV; do [ -s \$e/\$x ] || exit 1; done ) && cmp -s \$e/BOOT/BOOTX64.EFI \$e/tuxedo/shimx64.efi"
    t "sshd is enabled; root and tester have one password" "systemctl is-enabled -q ssh.service && r=\$(getent shadow root | cut -d: -f2) && case \$r in [\$]6[\$]*) true ;; *) false ;; esac && [ \"\$r\" = \"\$(getent shadow tester | cut -d: -f2)\" ]"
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
