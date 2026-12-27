#!/usr/bin/env bash
# Build the lmde7 test guest: LMDE 7 "Gigi" Cinnamon laid out as its
# live-installer 2025.10.12 does "Automated Installation" with "Use LVM" and
# "Encrypt" (docs/design/lmde.md): GPT, a 286 MiB ESP, a 977 MiB ext4 /boot
# (not encrypted), then LUKS2 (argon2id) on a partition that starts at sector
# 2593750, in it the volume group lvmlmde with the volumes root (ext4, /) and
# swap (the install's RAM) and 1 GiB left free; crypttab "lvmlmde UUID=U none
# luks,discard,tries=3", initramfs-tools' cryptroot, shim and GRUB
# (EFI/debian), systemd.  It is installed as BackShot1 installs LMDE on a
# testbed, by realworld/lmde-bootstrap.sh on the rescue stick, in QEMU,
# through realworld/lmde-bootstrap-qemu.sh's LMDE_GUEST mode, onto the farm's
# virtio disk, but not adopted by BackShot1; then made a farm guest.
#
# Usage: ./make-lmde.sh NAME ISO TEST_IMG WORK_DIR
#   e.g. ./make-lmde.sh lmde7 /bkoscratch/rebuild-inputs/lmde7/lmde-7-cinnamon-64bit.iso \
#            ~/backotter-work/images/linux/test/IMG /bkoscratch/lmde-wt/vms/lmde7
#
# NAME is the guest, lmde7: a private one, neither registered nor published;
# HoltTest1 reads it through HT_GUEST_DIR=WORK_DIR, whose last part must
# therefore be lmde7.  ISO is lmde-7-cinnamon-64bit.iso (lmde-bootstrap.sh
# checks its pinned sha256).  TEST_IMG is a rescue image from "make-img.sh
# --test" (copied, never written).  stick/add-ssh-key.sh is taken from
# ADD_SSH_KEY, else ../stick, else ~/backotter-work/stick.  The scratch (the
# stick's copy, the fake backup drive with the ISO: ~5 GiB) is in TMPDIR, the
# disk in WORK_DIR; the install VM has 8 GiB of RAM: `cmp-run.sh --reserve 8
# 12`, as the rehearsal.  The install downloads openssh-server's debs through
# QEMU's user network, unless they are beside the ISO in
# lmde-7-cinnamon-64bit.debs/.
#
# The disk has 40 GiB, not the farm's usual 32, so that every sector and
# volume is the rehearsal's.
#
# The installer's first boot (from NVRAM, the passphrase typed blind at
# Plymouth's prompt, as in the rehearsal) runs the farm's setup:
#   - root and "tester" get one password (the bootstrap gives tester a random
#     one, whose /root/tester-password goes, and leaves root locked);
#   - a file of the farm's own, /etc/default/grub.d/99-bko-test-guest.cfg,
#     sets GRUB_CMDLINE_LINUX_DEFAULT to the installer's "quiet splash" and
#     "console=tty0 console=ttyS0,115200n8 plymouth.enable=0" after it.
#     (Not in /etc/default/grub: Mint's grub.d/50_lmde.cfg, read later, sets
#     that variable again.)  The kernel's console is on the serial port too,
#     systemd starts a getty there, and cryptroot asks on the last console=:
#     "Please unlock disk lvmlmde: ", which console-boot.py answers.
#     plymouth.enable=0 because Plymouth would ask on the screen instead,
#     where nothing on the farm looks.  It is a word of the command line only:
#     Plymouth stays installed, in the initramfs too;
#   - update-grub, then Mint's adjust-grub-title, as the installer does: the
#     menu says "LMDE 7 Gigi" again.
# Nothing else changes: LightDM and Cinnamon, the initramfs, the ESP and the
# NVRAM entry stay as installed.  root's SSH key is the rehearsal's
# id_ed25519 (key only, as the bootstrap sets sshd); the host key the
# rehearsal's fresh one.  The check boot boots it alone, as vm-run-options
# says, with --snapshot, and checks it.  No package is updated here.
#
# Results, in WORK_DIR:
#   NAME.qcow2            the guest's 40 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" taken after the check boot
#   console-passphrase    the LUKS passphrase (mode 600, no final newline)
#   uefi-vars.fd          its OVMF variable store, with grub-install's entry
#                         "debian" (\EFI\debian\shimx64.efi) first in
#                         BootOrder.  The ESP has no EFI/BOOT fallback, so
#                         the guest's every boot (ht1.sh's source and restored
#                         boots: GVARS) takes a copy of this store
#   vm-run-options        "--uefi --no-secure-boot --guest-vars uefi-vars.fd
#                         --disk-serials BKOLMDETEST --memory 4096": Secure
#                         Boot off, as in the rehearsal; the install disk's
#                         serial, so that any by-id name the install recorded
#                         stays right
#   root-password         the password of root and of "tester" (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root
#   install.log           lmde-bootstrap-qemu.sh's output; bootstrap.log,
#                         lmde-bootstrap.sh's own; install-serial.log, the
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
# Needs: what lmde-bootstrap-qemu.sh does (qemu-system-x86_64 with KVM, OVMF,
# qemu-img, mkfs.xfs, sfdisk, ssh, ssh-keygen, openssl, python3).  Runs as an
# ordinary user in the kvm group.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

ISO_NAME=lmde-7-cinnamon-64bit.iso
BOOT_TIMEOUT=900
USERNAME=tester
# The farm's words after the installer's GRUB_CMDLINE_LINUX_DEFAULT.
KARGS="console=tty0 console=ttyS0,115200n8 plymouth.enable=0"
# --guest-vars: grub-install's NVRAM entry, as a testbed boots it.
# --disk-serials: the disk keeps the serial it was installed with (as
# mx254luks, lubuntu2604 and tuxedo do).
RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOLMDETEST --memory 4096"

here=$(dirname "$(realpath "$0")")
REHEARSAL=$here/realworld/lmde-bootstrap-qemu.sh
die() { echo "make-lmde: $*" >&2; exit 1; }

# setup_script HASH: the first boot's setup, run as root by bash -s (the
# password's hash in it, never on a command line).  A second run changes
# nothing: the farm's file goes before the installer's words are read.
setup_script() {
    printf 'HASH=%q KARGS=%q USERNAME=%q\n' "$1" "$KARGS" "$USERNAME"
    cat <<'SH'
set -euo pipefail
printf 'root:%s\n%s:%s\n' "$HASH" "$USERNAME" "$HASH" | chpasswd -e
unset HASH
rm -f /root/tester-password
d=/etc/default/grub.d
f=$d/99-bko-test-guest.cfg
rm -f $f
# As grub-mkconfig reads them: /etc/default/grub, then grub.d's files in order.
cur=$(set +u; . /etc/default/grub; for x in $d/*.cfg; do . "$x"; last=$x; done; printf '%s|%s' "$GRUB_CMDLINE_LINUX_DEFAULT" "${last##*/}")
[ "$cur" = "quiet splash|61_live-installer.cfg" ] ||
    { echo "GRUB_CMDLINE_LINUX_DEFAULT and grub.d's last file are \"$cur\", not the installer's \"quiet splash|61_live-installer.cfg\""; exit 1; }
printf '# BackOtter test guest (testvm/make-lmde.sh): the serial console, Plymouth off\nGRUB_CMDLINE_LINUX_DEFAULT="%s %s"\n' "${cur%|*}" "$KARGS" >$f
grep -hE '^GRUB_' /etc/default/grub $d/*.cfg
update-grub 2>&1 | tail -n 3
/usr/share/debian-system-adjustments/systemd/adjust-grub-title
c=/boot/grub/grub.cfg
grep -q -- "quiet splash $KARGS" $c || { echo "grub.cfg hasn't the serial console"; exit 1; }
grep -q "^menuentry 'LMDE 7 Gigi'" $c || { echo "grub.cfg hasn't the title LMDE 7 Gigi"; exit 1; }
! grep -qE '^[[:space:]]*(menuentry|submenu) .*\(on /dev/' $c || { echo "grub.cfg names another system"; exit 1; }
id "$USERNAME"; hostname
SH
}

# check_script: the check boot's checks, run as root by bash -s.  All in one
# function, so that bash has read its whole input before anything in it could.
check_script() {
    printf 'NAME=%q KARGS=%q USERNAME=%q\n' "$name" "$KARGS" "$USERNAME"
    cat <<'SH'
fail=0
t() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }
hash_of() { getent shadow "$1" | cut -d: -f2; }
entry() { efibootmgr -v | grep "^Boot$(efibootmgr | sed -n 's/^BootCurrent: //p')"; }
checks() {
    state=$(systemctl is-system-running --wait); failed=$(systemctl --failed --no-legend --plain)
    U=$(cryptsetup luksUUID /dev/vda3)
    echo "state: $state"; echo "failed: $failed"
    uname -r; cat /proc/cmdline; efibootmgr -v | grep -Ev '^ +(dp|data):'
    findmnt -R /; swapon --show; cat /etc/fstab /etc/crypttab; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL
    pvs; vgs --units m; lvs --units m
    find /boot/efi -type f | sort; df -B1 / /boot /boot/efi
    t "the boot finished, no unit failed" '[ "$state" = running ] && [ -z "$failed" ]'
    t "hostname $NAME" '[ "$(hostname)" = "$NAME" ]'
    t "os-release says LMDE 7" 'grep -qx ID=linuxmint /etc/os-release && grep -qx "VERSION_ID=\"7\"" /etc/os-release && grep -qx ID_LIKE=debian /etc/os-release'
    t "the command line: the installer's words, then the farm's" \
        'grep -qxE "BOOT_IMAGE=/vmlinuz-[^ ]+ root=/dev/mapper/lvmlmde-root ro cryptdevice=UUID=$U:lvmlmde root=/dev/mapper/lvmlmde-root resume=/dev/mapper/lvmlmde-swap quiet splash $KARGS ?" /proc/cmdline'
    t "/ is ext4 on lvmlmde-root, /boot on vda2, the ESP on vda1" \
        '[ "$(findmnt -no SOURCE,FSTYPE / | xargs)" = "/dev/mapper/lvmlmde-root ext4" ] &&
         [ "$(findmnt -no SOURCE,FSTYPE /boot | xargs)" = "/dev/vda2 ext4" ] && [ "$(findmnt -no SOURCE,FSTYPE /boot/efi | xargs)" = "/dev/vda1 vfat" ]'
    t "vda3 is LUKS2, open as lvmlmde, the one PV of the volume group lvmlmde, with the volumes root and swap" \
        'cryptsetup luksDump /dev/vda3 | grep -qE "^Version:[[:space:]]+2\$" && [ "$(pvs --noheadings -o pv_name,vg_name | xargs)" = "/dev/mapper/lvmlmde lvmlmde" ] &&
         [ "$(lvs --noheadings -o lv_name lvmlmde | xargs)" = "root swap" ]'
    t "the swap volume is on, the only swap" '[ "$(swapon --show=NAME --noheadings | xargs readlink -f)" = "$(readlink -f /dev/mapper/lvmlmde-swap)" ]'
    t "crypttab: the installer's line, its only one" '[ "$(grep -v "^#" /etc/crypttab)" = "lvmlmde   UUID=$U   none   luks,discard,tries=3" ]'
    t "LightDM runs, no plymouthd" 'systemctl is-active -q lightdm.service && ! ps -eo comm= | grep -qx plymouthd'
    t "the firmware booted \\EFI\\debian\\shimx64.efi" 'entry | grep -qi "EFI.debian.shimx64.efi"'
    t "sshd is enabled; root and $USERNAME have one password" \
        'systemctl is-enabled -q ssh.service && case $(hash_of root) in "\$6\$"*) true ;; *) false ;; esac && [ "$(hash_of root)" = "$(hash_of "$USERNAME")" ]'
    t "no /root/tester-password, nothing of BackShot1's" '[ ! -e /root/tester-password ] && [ ! -e /etc/backshot1 ] && [ ! -e /usr/local/lib/backshot1 ]'
}
checks </dev/null 2>&1; exit $fail
SH
}

[[ $# -eq 4 ]] || die "usage: $0 NAME ISO TEST_IMG WORK_DIR"
name=$1
[[ $name == lmde7 ]] || die "NAME is lmde7, not '$name'"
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
# 600, for the disk left in WORK_DIR); never the stick's copy, the drive with
# the ISO, the sockets or setup.sh.
keep_evidence() {
    local d f
    d=$wdir/failed-$(date +%Y%m%dT%H%M%S)
    mkdir -p "$d"
    for f in "$work"/lmde/*.log "$work"/lmde/*.txt "$work"/lmde/*.png "$work"/lmde/vars.fd "$work"/vm-run.log; do
        if [[ -f $f ]]; then cp -p "$f" "$d/"; fi
    done
    for f in disk-passphrase id_ed25519 id_ed25519.pub; do
        if [[ -f $work/lmde/keys/$f ]]; then install -m 600 "$work/lmde/keys/$f" "$d/$f"; fi
    done
    echo "make-lmde: the failure's logs, screens and NVRAM are in $d" >&2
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
LMDE_GUEST=$name LMDE_GUEST_SETUP=$work/setup.sh DISK_DIR=$wdir ADD_SSH_KEY=$add_key \
    bash "$REHEARSAL" "$img" "$iso" "$work/lmde" "$(free_port)" \
    </dev/null >install.log 2>&1 || rc=$?
echo "The install took $(( $(date +%s) - t0 )) s (exit $rc)"
cp "$work/lmde/bootstrap.log" bootstrap.log 2>/dev/null || :
cp "$work/lmde/console-rescue.log" install-serial.log 2>/dev/null || :
cp "$work/lmde/console-lmde.log" first-boot-serial.log 2>/dev/null || :
cp "$work/lmde/guest-setup.log" guest-setup.log 2>/dev/null || :
[[ $rc == 0 && $(tail -n 1 install.log) == INSTALLED ]] || {
    tail -n 20 install.log >&2
    die "the install failed (exit $rc); see install.log, bootstrap.log, install-serial.log, first-boot-serial.log and guest-setup.log"
}
mv internal.qcow2 "$DISK"
cp "$work/lmde/vars.fd" uefi-vars.fd
install -m 600 "$work/lmde/keys/disk-passphrase" console-passphrase
install -m 600 "$work/lmde/keys/id_ed25519" id_ed25519
install -m 644 "$work/lmde/keys/id_ed25519.pub" id_ed25519.pub
rm -rf "$work/lmde"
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
grep -E '^(ok|FAIL)  ' check-boot.txt
# The prompts: the initramfs's on the serial port, where console-boot.py
# answered it, and none of GRUB's, whose /boot is plain.
n=$({ grep -aoE 'Please unlock disk lvmlmde' check-boot-serial.log || true; } | wc -l)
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
