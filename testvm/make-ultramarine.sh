#!/usr/bin/env bash
# Build the ultramarine45 test guest: Ultramarine Linux 45 (the KDE live
# ISO, a Fedora 45 remix) laid out as its own installer (Anaconda 45.30's
# Web UI) does "Use entire disk" with "Encrypt": GPT, a 600 MiB vfat ESP at
# /boot/efi, a 2 GiB ext4 /boot (not encrypted), then LUKS2 (luks-<U>,
# allow-discards) holding btrfs labelled ultramarine with the subvolumes
# root (/) and home (/home), compress=zstd:1; swap on zram only; crypttab
# "luks-<U> UUID=<U> none discard,x-initrd.attach", dracut with
# systemd-cryptsetup, shim and GRUB with BLS entries (EFI/fedora), SELinux
# enforcing, KDE Plasma with Plasma Login Manager, systemd
# (docs/design/ultramarine.md).  It is installed as BackShot1 installs
# Ultramarine, by realworld/ultramarine-bootstrap.sh on the rescue stick, in
# QEMU, through realworld/ultramarine-bootstrap-qemu.sh's ULTRAMARINE_GUEST
# mode, onto the farm's virtio disk; then made a farm guest.
#
# Usage: ./make-ultramarine.sh NAME ISO TEST_IMG WORK_DIR
#   e.g. ./make-ultramarine.sh ultramarine45 /bkoscratch/ultramarine-wt/iso/ultramarine-45-live-anaconda-x86_64.iso \
#            /bkoscratch/rebuild-inputs/kubuntu2604-rescue/rescue-test.img /bkoscratch/ultramarine-wt/vms/ultramarine45
#
# NAME is the guest, ultramarine45.  ISO is
# ultramarine-45-live-anaconda-x86_64.iso (ultramarine-bootstrap.sh checks
# its pinned sha256).  TEST_IMG is a rescue image from "make-img.sh --test"
# (copied, never written).  stick/add-ssh-key.sh is taken from ADD_SSH_KEY,
# else ../stick, else ~/backotter-work/stick (a rebuild's fixed copy of
# testvm/ has no stick/ beside it).  The scratch (the stick's copy, the fake
# backup drive with the ISO: ~6 GiB) is in TMPDIR, the disk in WORK_DIR:
# 32 GiB sparse, ~6 GiB written; the install VM has 8 GiB of RAM.  No
# network is needed.
#
# The installer's first boot (from its NVRAM entry, the passphrase typed
# behind Plymouth through QEMU's monitor, as the rehearsal types it) runs
# the farm's setup: root and "tester" one password (the bootstrap leaves
# root's locked and gives tester a random one, whose /root/tester-password
# goes), the text boot (multi-user.target; Plasma stays installed), and the
# kernel's console on the serial port too: "console=tty0
# console=ttyS0,115200n8 plymouth.enable=0" goes after the installer's words
# in GRUB_CMDLINE_LINUX (/etc/default/grub has them there, not in
# GRUB_CMDLINE_LINUX_DEFAULT), /etc/kernel/cmdline and every BLS entry's
# options (the last console= is where systemd-cryptsetup asks;
# plymouth.enable=0 keeps rhgb's Plymouth off it, in the initramfs and
# after), then grub2-mkconfig, as bko-holt load reruns it; so
# console-boot.py types console-passphrase at "Please enter passphrase for
# disk ..." on every later boot (vm_boot, compare.py, vm-update, HoltTest).
# The changed files are written in place, so they keep their modes and
# SELinux labels, and restorecon has the last word on them.  root's SSH key
# is the rehearsal's id_ed25519 (key only, as the bootstrap sets sshd); the
# host key the rehearsal's fresh one.  The check boot boots it alone, as
# vm-run-options says, with --snapshot, and checks it.  No package is
# updated here: vm-update's Linux.dnf does that.
#
# On an AMD host mcelog.service fails at every boot (it decodes Intel
# machine checks only, and the guest has the host's CPU), so the guest's
# state there is "degraded"; the checks excuse that unit alone, as the
# rehearsal does, and HoltTest compares the restored boot with the source's.
#
# Results, in WORK_DIR:
#   NAME.qcow2            the guest's 32 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" taken after the check boot
#   console-passphrase    the LUKS passphrase (mode 600, no final newline)
#   uefi-vars.fd          its OVMF variable store, with the installer's
#                         entry Ultramarine (\EFI\fedora\shimx64.efi)
#   vm-run-options        "--uefi --no-secure-boot --guest-vars uefi-vars.fd
#                         --disk-serials BKOUMTEST --memory 4096" (the disk
#                         keeps the serial it was installed with, as
#                         kubuntu2604's does)
#   root-password         the password of root and of "tester" (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root
#   install.log           ultramarine-bootstrap-qemu.sh's output;
#                         bootstrap.log, ultramarine-bootstrap.sh's own;
#                         install-serial.log, the rescue stick's serial
#                         console; guest-setup.log
#   check-boot.txt, check-boot-serial.log
#
# On a failure, WORK_DIR/failed-<time>/ keeps the rest of the evidence
# (keep_evidence): the rehearsal's console, QEMU and typer logs, its
# screenshots and facts, its OVMF variables (vars.fd), the check boot's
# vm-run.log, and the keys for the disk left in WORK_DIR (internal.qcow2
# when the install failed).
#
# Needs: what ultramarine-bootstrap-qemu.sh does (qemu-system-x86_64 with
# KVM, OVMF, qemu-img, mkfs.xfs, sfdisk, ssh, openssl, python3).  Runs as an
# ordinary user in the kvm group.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

ISO_NAME=ultramarine-45-live-anaconda-x86_64.iso
BOOT_TIMEOUT=900
USERNAME=tester
# The farm's words after the installer's command line.
KARGS="console=tty0 console=ttyS0,115200n8 plymouth.enable=0"
RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOUMTEST --memory 4096"

here=$(dirname "$(realpath "$0")")
die() { echo "make-ultramarine: $*" >&2; exit 1; }

# setup_script HASH: the first boot's setup, run as root by bash -s (the
# password's hash in it, never on a command line).  Each of GRUB's defaults,
# /etc/kernel/cmdline and the BLS entries' options gets KARGS once, at its
# end (a second run changes nothing); the new text goes through awk's
# ENVIRON, never a sed replacement.
setup_script() {
    printf 'HASH=%q KARGS=%q USERNAME=%q\n' "$1" "$KARGS" "$USERNAME"
    cat <<'SH'
set -euo pipefail
printf 'root:%s\n%s:%s\n' "$HASH" "$USERNAME" "$HASH" | chpasswd -e
unset HASH
rm -f /root/tester-password
export KARGS
# kargs FILE PATTERN QUOTE: KARGS after the words of FILE's lines matching
# PATTERN (each "KEY=QWORDSQ" when QUOTE is set, else "KEY WORDS" or the
# whole line), unless they end with them already; the space grub2-mkconfig
# leaves for an empty GRUB_CMDLINE_LINUX_DEFAULT at the end goes.  FILE is
# written in place: its mode, owner and SELinux label stay.  (A subshell: no
# "}" alone on a line inside setup_script.)
kargs() (
    Q=$3 awk -v pat="$2" '
        function add(s,  k) { k = " " ENVIRON["KARGS"]; sub(/ +$/, "", s); return (substr(s, length(s) - length(k) + 1) == k) ? s : s k }
        $0 ~ pat {
            q = ENVIRON["Q"]
            if (q != "") { i = index($0, q); if (i && substr($0, length($0)) == q) { $0 = substr($0, 1, i) add(substr($0, i + 1, length($0) - i - 1)) q } }
            else $0 = add($0)
        }
        { print }' "$1" >"$1.bko-new"
    cat "$1.bko-new" >"$1"
    rm -f "$1.bko-new"
)
f=/etc/default/grub
[ "$(grep -c '^GRUB_CMDLINE_LINUX=".*"$' $f)" = 1 ] || { echo "not one GRUB_CMDLINE_LINUX=\"...\" line in $f"; exit 1; }
kargs $f '^GRUB_CMDLINE_LINUX="' '"'
[ -s /etc/kernel/cmdline ] || { echo "no /etc/kernel/cmdline"; exit 1; }
kargs /etc/kernel/cmdline . ""
n=0
for e in /boot/loader/entries/*.conf; do
    [ -e "$e" ] || continue
    ! grep -q '^options .*\$kernelopts' "$e" || { echo "$e takes \$kernelopts from grubenv"; exit 1; }
    kargs "$e" "^options " ""
    n=$((n + 1))
done
[ $n -gt 0 ] || { echo "no BLS entry in /boot/loader/entries"; exit 1; }
grub2-mkconfig -o /boot/grub2/grub.cfg 2>&1 </dev/null | tail -n 3
# grub2-mkconfig may write the last two again, from GRUB_CMDLINE_LINUX.
for e in $f /etc/kernel/cmdline /boot/loader/entries/*.conf; do
    grep -H -E '^(GRUB_CMDLINE_LINUX=|options |root=)' "$e" || :
    [ "$(grep -oF " $KARGS" "$e" | wc -l)" -eq 1 ] && [ "$(grep -o 'console=ttyS0' "$e" | wc -l)" -eq 1 ] ||
        { echo "$e hasn't the serial console once"; exit 1; }
done
! grep -qE '^[[:space:]]*(menuentry|submenu) .*\(on /dev/' /boot/grub2/grub.cfg || { echo "grub.cfg names another system"; exit 1; }
systemctl set-default multi-user.target
echo "default: $(systemctl get-default)"
# (Says only what it relabels: nothing, as every file was written in place.)
restorecon -v /etc/shadow $f /etc/kernel/cmdline /boot/loader/entries/*.conf /boot/grub2/grub.cfg /etc/systemd/system/default.target
id "$USERNAME"; cat /proc/sys/kernel/hostname
SH
}

[[ $# -eq 4 ]] || die "usage: $0 NAME ISO TEST_IMG WORK_DIR"
name=$1
[[ $name == ultramarine45 ]] || die "NAME is ultramarine45, not '$name'"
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
# keep_evidence: a failure's state into WORK_DIR/failed-<time>/ (the farm's
# failures go to /bkoscratch, CLAUDE.md), before the work dir goes: the
# rehearsal's logs, facts, screens and typer log, its OVMF variables, the
# check boot's vm-run.log, and the keys (the passphrase and SSH key, mode
# 600, for the disk left in WORK_DIR); never the stick's copy, the fake
# mybig512 with the ISO, the sockets or setup.sh.
keep_evidence() {
    local d f
    d=$wdir/failed-$(date +%Y%m%dT%H%M%S)
    mkdir -p "$d"
    for f in "$work"/uq/*.log "$work"/uq/*.txt "$work"/uq/*.png "$work"/uq/vars.fd "$work"/vm-run.log; do
        if [[ -f $f ]]; then cp -p "$f" "$d/"; fi
    done
    for f in disk-passphrase id_ed25519 id_ed25519.pub; do
        if [[ -f $work/uq/keys/$f ]]; then install -m 600 "$work/uq/keys/$f" "$d/$f"; fi
    done
    echo "make-ultramarine: the failure's logs, screens and NVRAM are in $d" >&2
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
ULTRAMARINE_GUEST=$name ULTRAMARINE_GUEST_SETUP=$work/setup.sh DISK_DIR=$wdir ADD_SSH_KEY=$add_key \
    bash "$here/realworld/ultramarine-bootstrap-qemu.sh" "$img" "$iso" "$work/uq" "$(free_port)" \
    </dev/null >install.log 2>&1 || rc=$?
echo "The install took $(( $(date +%s) - t0 )) s (exit $rc)"
cp "$work/uq/bootstrap.log" bootstrap.log 2>/dev/null || :
cp "$work/uq/console-rescue.log" install-serial.log 2>/dev/null || :
cp "$work/uq/guest-setup.log" guest-setup.log 2>/dev/null || :
[[ $rc == 0 && $(tail -n 1 install.log) == INSTALLED ]] || {
    tail -n 20 install.log >&2
    die "the install failed (exit $rc); see install.log, bootstrap.log, install-serial.log and guest-setup.log"
}
mv internal.qcow2 "$DISK"
cp "$work/uq/vars.fd" uefi-vars.fd
install -m 600 "$work/uq/keys/disk-passphrase" console-passphrase
install -m 600 "$work/uq/keys/id_ed25519" id_ed25519
install -m 644 "$work/uq/keys/id_ed25519.pub" id_ed25519.pub
rm -rf "$work/uq"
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
# check_script: the check boot's checks, run as root by bash -s (so nothing
# in it may read stdin: ausearch does, from a pipe).
check_script() {
    cat <<'SH'
exec 2>&1
fail=0
t() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }
s=$(timeout 300 systemctl is-system-running --wait); f=$(systemctl --failed --no-legend --plain)
echo "state: $s"; echo "failed: $f"
# mcelog refuses an AMD CPU (the rehearsal's no_failed_unit): that unit
# alone, there alone.
if grep -q '^vendor_id.*AuthenticAMD' /proc/cpuinfo && journalctl -b -u mcelog.service --no-pager -o cat | grep -q 'mcelog does not support this processor'; then
    f=$(grep -v '^mcelog\.service ' <<<"$f"); echo "mcelog.service excused: the CPU is AuthenticAMD, which mcelog refuses"
fi
uname -r; cat /proc/cmdline; efibootmgr -v | grep -Ev '^ +(dp|data):'
findmnt -R /; swapon --show; grep -v '^#' /etc/fstab; grep -v '^#' /etc/crypttab; lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL
btrfs subvolume list /; df -h / /boot
ausearch -m AVC,USER_AVC,SELINUX_ERR -ts boot 2>&1 </dev/null | head -n 20
t "the boot finished, no unit failed" '[[ $s == running || $s == degraded ]] && [ -z "$f" ]'
t "hostname ultramarine45" '[ "$(cat /proc/sys/kernel/hostname)" = ultramarine45 ]'
t "os-release says Ultramarine 45" 'grep -qx ID=ultramarine /etc/os-release && grep -qx VERSION_ID=45 /etc/os-release'
t "multi-user.target is the default" '[ "$(systemctl get-default)" = multi-user.target ]'
u=$(findmnt -no SOURCE / | sed -n 's|^/dev/mapper/luks-\([0-9a-f-]\{36\}\)\[.*|\1|p')
t "the command line: the installer's, then the serial console" 'tr -s " " </proc/cmdline | sed "s/ *\$//" | grep -qE " ro rootflags=subvol=root rd.luks.uuid=luks-$u rhgb quiet console=tty0 console=ttyS0,115200n8 plymouth.enable=0\$"'
t "/ and /home: the btrfs subvolumes root and home, label ultramarine, on /dev/mapper/luks-<UUID>" '[ -n "$u" ] && [ "$(findmnt -no FSTYPE,SOURCE / | tr -s " ")" = "btrfs /dev/mapper/luks-$u[/root]" ] && [ "$(findmnt -no FSTYPE,SOURCE /home | tr -s " ")" = "btrfs /dev/mapper/luks-$u[/home]" ] && [ "$(blkid -s LABEL -o value /dev/mapper/luks-$u)" = ultramarine ]'
t "the only swap is zram" '[ -n "$(swapon --show=NAME --noheadings)" ] && ! swapon --show=NAME --noheadings | grep -qv "^/dev/zram"'
t "crypttab: the installer's line" '[ "$(grep -v "^#" /etc/crypttab)" = "luks-$u UUID=$u none discard,x-initrd.attach" ]'
t "the firmware booted Ultramarine, \\EFI\\fedora\\shimx64.efi" 'efibootmgr -v | grep -E "^Boot$(efibootmgr | sed -n "s/^BootCurrent: //p")" | grep Ultramarine | grep -qi EFI.fedora.shimx64.efi'
t "SELinux is enforcing, the changed files' labels the policy's" '[ "$(getenforce)" = Enforcing ] && r=$(restorecon -nv /etc/shadow /etc/default/grub /etc/kernel/cmdline /boot/loader/entries/*.conf /boot/grub2/grub.cfg /etc/systemd/system/default.target 2>&1) && [ -z "$r" ]'
t "sshd is enabled; root and tester have one password" 'systemctl is-enabled -q sshd.service && r=$(getent shadow root | cut -d: -f2) && [[ $r == "\$6\$"* ]] && [ "$r" = "$(getent shadow tester | cut -d: -f2)" ]'
t "no /root/tester-password" '[ ! -e /root/tester-password ]'
exit $fail
SH
}
check_script >"$work/check.sh"
timeout 600 "${ssh_root[@]}" 'bash -s' <"$work/check.sh" >check-boot.txt || { cat check-boot.txt >&2; die "the check boot isn't right; see check-boot.txt"; }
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
