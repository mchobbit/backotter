#!/usr/bin/env bash
# Build the private test guest vitruvian070: VitruvianOS (V\OS) 0.7.0 trixie
# amd64, laid out as its own installer does with every default
# (docs/design/vitruvian.md): GPT, a 1 MiB BIOS boot partition, a 512 MiB ESP,
# an ext4 root holding /boot, and a swap partition as big as the install's RAM;
# no encryption; one GRUB image on the ESP, with no shim and no firmware boot
# entry.  It is installed as BackShot1 installs V\OS on a testbed, by
# realworld/vitruvian-bootstrap.sh on the rescue stick, in QEMU, through
# realworld/vitruvian-bootstrap-qemu.sh's VITRUVIAN_GUEST mode, onto the farm's
# virtio disk; then made a farm guest.  BackShot1's bs1-adopt is not run.
#
# Usage: ./make-vitruvian.sh NAME ISO TEST_IMG OUT_DIR
#   e.g. ./make-vitruvian.sh vitruvian070 \
#            /bkoscratch/rebuild-inputs/vitruvian070/vos-0.7.0-trixie-amd64-uefi.iso \
#            RESCUE_TEST_IMG /bkoscratch/vitruvian-wt/vms/vitruvian070
#
# NAME is the guest, vitruvian070: a private one, neither registered nor
# published.  HoltTest1 reads it through HT_GUEST_DIR=OUT_DIR, whose last part
# must therefore be vitruvian070.  ISO is vos-0.7.0-trixie-amd64-uefi.iso
# (vitruvian-bootstrap.sh checks its pinned sha256).  TEST_IMG is a rescue
# image from "make-img.sh --test" (copied, never written).
# stick/add-ssh-key.sh is taken from ADD_SSH_KEY, else ../stick, else
# ~/backotter-work/stick.  The scratch (the stick's copy, and the fake backup
# drive with the ISO: under 5 GiB) is in TMPDIR, the disk in OUT_DIR.  The
# install VM has 8 GiB of RAM: `cmp-run.sh --reserve 6 12`, as the rehearsal.
# Nothing is downloaded.
#
# What differs from the install that a person makes with V\OS's own Installer:
#
#   1. What vitruvian-bootstrap.sh's header lists ("What differs from a
#      person's install", and BackShot1's own part at the end of it): root's
#      SSH key, a drop-in for sshd that lets root in by key only, a host key
#      made by the rehearsal, and ssh.service enabled.
#   2. The farm's setup, at the first boot (setup_script, below), and nothing
#      else:
#      - root and "tester" get one password.  The installer locks root.
#        /root/tester-password, the bootstrap's own file, goes.
#      - /boot/grub/grub.cfg stays the file that the installer wrote by hand.
#        Only its first entry, "Vitruvian", the one that starts by itself, gets
#        "console=tty0 console=ttyS0,115200n8" at the end of its linux line.
#        The file keeps its mode, 600.  update-grub is not run: it would
#        replace the installer's menu, and that is a change that the restore
#        makes and the comparison should show.
#      - a new file, /etc/default/grub.d/99-bko-test-guest.cfg, with the same
#        two words after the installer's GRUB_CMDLINE_LINUX_DEFAULT.  It does
#        nothing until update-grub runs, as bko-holt's load does; without it
#        the restored system would have no serial console.
#
# What stays as installed, though a farm guest could want otherwise:
#   - serial-getty@ttyS0.service, which the image masks.  So the serial port
#     has the kernel's and systemd's messages, but no login prompt.  HoltTest1
#     needs none: it logs in by SSH, and types nothing where no disk is
#     encrypted.
#   - the menu inside the GRUB image on the ESP.  GRUB only uses it if it can't
#     read /boot/grub/grub.cfg; that menu has no serial console.
#   - the login screen and the desktop, the initramfs, the ESP, every package.
#
# The check boot then starts the disk alone, as vm-run-options says, with
# --snapshot, and checks it.
#
# Results, in OUT_DIR:
#   NAME.qcow2            the guest's 40 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" taken after the check boot
#   vm-run-options        RUN_OPTIONS, below: Secure Boot off, as V\OS needs; a
#                         virtio graphics card, the one its desktop was
#                         rehearsed on; the serial that the disk was installed
#                         with
#   root-password         the password of root and of "tester" (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root
#   install.log           vitruvian-bootstrap-qemu.sh's output; bootstrap.log,
#                         vitruvian-bootstrap.sh's own; install-serial.log, the
#                         rescue stick's serial console; first-boot-serial.log,
#                         the installed disk's first boot; guest-setup.log
#   check-boot.txt, check-boot-firmware.txt, check-boot-serial.log
#
# There is no uefi-vars.fd, on purpose.  V\OS's installer makes no firmware boot
# entry, so the guest has no firmware variables of its own to keep.  Without
# that file, vm-run and ht1.sh give each boot of the source and of the restored
# disk a fresh store (OVMF_VARS_4M.fd, which has no Secure Boot keys), and the
# firmware starts EFI/BOOT/BOOTX64.EFI.  The first build kept the store of the
# install's first boot; with it, vm-run's boot ended in the UEFI shell
# (docs/design/vitruvian.md, "No saved firmware variables").  ht1.sh takes a
# uefi-vars.fd that it finds beside the disk, so an old one there is refused.
#
# On a failure, OUT_DIR/failed-<time>/ keeps the rest of the evidence
# (keep_evidence), and OUT_DIR the disk (internal.qcow2 when the install
# failed).
#
# Needs: what vitruvian-bootstrap-qemu.sh does (qemu-system-x86_64 with KVM,
# OVMF, qemu-img, mkfs.xfs, sfdisk, ssh, ssh-keygen, python3), and openssl.
# Runs as an ordinary user in the kvm group.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

ISO_NAME=vos-0.7.0-trixie-amd64-uefi.iso
BOOT_TIMEOUT=600
USERNAME=tester
# The farm's words, after the installer's.
KARGS="console=tty0 console=ttyS0,115200n8"
RUN_OPTIONS="--uefi --no-secure-boot --vga virtio --disk-serials BKOVOSTEST --memory 4096"
# What the check boot writes to /dev/console, to be found on the serial port.
SERIAL_MARK="bko-test-guest: this is the serial console"

here=$(dirname "$(realpath "$0")")
REHEARSAL=$here/realworld/vitruvian-bootstrap-qemu.sh
BS1_EFI=$here/realworld/backshot1/bs1-efi
die() { echo "make-vitruvian: $*" >&2; exit 1; }

# setup_script HASH: the first boot's setup, run as root by bash -s (the
# password's hash in it, never on a command line).  A second run changes
# nothing.
setup_script() {
    printf 'HASH=%q KARGS=%q USERNAME=%q\n' "$1" "$KARGS" "$USERNAME"
    cat <<'SH'
set -euo pipefail
umask 022
printf 'root:%s\n%s:%s\n' "$HASH" "$USERNAME" "$HASH" | chpasswd -e
unset HASH
rm -f /root/tester-password

# The file for update-grub, which isn't run here.
d=/etc/default/grub.d
f=$d/99-bko-test-guest.cfg
rm -f $f
others=$(ls -A $d)
[ -z "$others" ] || { echo "grub.d isn't empty, as the installer leaves it: $others"; exit 1; }
cur=$(set +u; . /etc/default/grub; printf '%s' "$GRUB_CMDLINE_LINUX_DEFAULT")
want="quiet splash loglevel=3 systemd.show_status=0 rd.udev.log_priority=3 fsck.mode=auto fsck.repair=preen"
[ "$cur" = "$want" ] || { echo "GRUB_CMDLINE_LINUX_DEFAULT is \"$cur\", not the installer's \"$want\""; exit 1; }
printf '# BackOtter test guest (testvm/make-vitruvian.sh): the serial console\nGRUB_CMDLINE_LINUX_DEFAULT="%s %s"\n' "$cur" "$KARGS" >$f
cat $f

# The installer's own menu: the first entry's linux line gets the words (after
# taking them off, if an earlier run put them there).  Written into the same
# file, which so keeps its mode and owner.
c=/boot/grub/grub.cfg
t=$(mktemp)
trap 'rm -f "$t"' EXIT
awk -v k=" $KARGS" '
    $1 == "menuentry" { e++ }
    e == 1 && $1 == "linux" {
        at = length($0) - length(k)
        if (at > 0 && substr($0, at + 1) == k) $0 = substr($0, 1, at)
        if ($0 ~ / root=UUID=[0-9a-f-]+ rw +quiet splash fsck\.mode=auto fsck\.repair=preen resume=UUID=[0-9a-f-]+$/) { $0 = $0 k; n++ }
    }
    { print }
    END { exit n != 1 }' $c >"$t" || { echo "grub.cfg's first entry isn't the one that the installer writes"; exit 1; }
grub-script-check "$t" || { echo "the changed grub.cfg doesn't parse"; exit 1; }
cmp -s "$t" $c || { diff $c "$t" || :; cat "$t" >$c; }
stat -c '%a %U:%G %n' $c $f
id "$USERNAME"; hostname
SH
}

# check_script: the check boot's checks, run as root by bash -s.  All in one
# function, so that bash has read its whole input before anything in it could.
check_script() {
    printf 'NAME=%q KARGS=%q USERNAME=%q MARK=%q\n' "$name" "$KARGS" "$USERNAME" "$SERIAL_MARK"
    cat <<'SH'
fail=0
t() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }
hash_of() { getent shadow "$1" | cut -d: -f2; }
login_screen() { for p in $(pgrep -u vos_login); do readlink "/proc/$p/exe"; done | grep -qE '/vitruvian-login$'; }
entries() { sed -nE 's/^[[:space:]]*menuentry "([^"]*)".*/\1/p' /boot/grub/grub.cfg | paste -sd '|' -; }
checks() {
    state=$(systemctl is-system-running --wait); failed=$(systemctl --failed --no-legend --plain)
    R=$(blkid -p -s UUID -o value /dev/vda3); S=$(blkid -p -s UUID -o value /dev/vda4)
    echo "state: $state"; echo "failed: $failed"
    uname -r; cat /proc/cmdline /proc/consoles
    findmnt -R /; swapon --show; cat /etc/fstab; lsblk -o NAME,START,SIZE,FSTYPE,FSVER,LABEL,SERIAL
    find /boot/efi -type f | sort; df -B1 / /boot/efi
    # The login screen comes a little after the boot is done.
    for _ in $(seq 30); do login_screen && break; sleep 2; done
    echo "$MARK" >/dev/console
    t "the boot finished, no unit failed" '[ "$state" = running ] && [ -z "$failed" ]'
    t "hostname $NAME" '[ "$(hostname)" = "$NAME" ]'
    t "os-release says Debian 13, and the package vos is 0.7.0" \
        'grep -qx ID=debian /etc/os-release && grep -qx "VERSION_ID=\"13\"" /etc/os-release && case $(dpkg-query -W -f "\${Version}" vos) in 0.7.0*) true ;; *) false ;; esac'
    t "the command line: the installer's words, then the farm's" \
        'grep -qxE "BOOT_IMAGE=[^ ]*/boot/vmlinuz-[^ ]+ root=UUID=$R rw +quiet splash fsck\.mode=auto fsck\.repair=preen resume=UUID=$S $KARGS ?" /proc/cmdline'
    t "/dev/console is the serial port" 'grep -qE "^ttyS0 .*\([^)]*C" /proc/consoles'
    t "/ is ext4 on vda3, with /boot; the ESP is vda2" \
        '[ "$(findmnt -no SOURCE,FSTYPE / | xargs)" = "/dev/vda3 ext4" ] && [ -z "$(findmnt -no SOURCE /boot)" ] && [ "$(findmnt -no SOURCE,FSTYPE /boot/efi | xargs)" = "/dev/vda2 vfat" ]'
    t "the swap in use is vda4, the only one" '[ "$(swapon --show=NAME --noheadings | xargs)" = /dev/vda4 ]'
    t "grub.cfg is the installer's, not update-grub's" \
        '[ "$(entries)" = "Vitruvian|Vitruvian (Safe Mode)|Vitruvian (Recovery)|Vitruvian (SSH Debug)|UEFI Firmware Settings" ] &&
         ! grep -q "### BEGIN /etc/grub.d" /boot/grub/grub.cfg && [ "$(stat -c %a /boot/grub/grub.cfg)" = 600 ] && [ "$(grep -c "$KARGS\$" /boot/grub/grub.cfg)" = 1 ]'
    t "the ESP has the installer's one GRUB image, twice" \
        'cmp -s /boot/efi/EFI/Vitruvian/grubx64.efi /boot/efi/EFI/BOOT/BOOTX64.EFI && [ "$(find /boot/efi -type f | wc -l)" = 3 ]'
    t "the login screen runs" 'systemctl is-active -q janus.service && login_screen'
    t "sshd is enabled; root and $USERNAME have one password" \
        'systemctl is-enabled -q ssh.service && case $(hash_of root) in "\$6\$"*) true ;; *) false ;; esac && [ "$(hash_of root)" = "$(hash_of "$USERNAME")" ]'
    t "no /root/tester-password, nothing of bs1-adopt's" '[ ! -e /root/tester-password ] && [ ! -e /etc/systemd/sleep.conf.d/90-backshot1.conf ]'
}
checks </dev/null 2>&1; exit $fail
SH
}

[[ $# -eq 4 ]] || die "usage: $0 NAME ISO TEST_IMG OUT_DIR"
name=$1
[[ $name == vitruvian070 ]] || die "NAME is vitruvian070, not '$name'"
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
[[ $(basename "$4") == "$name" ]] || die "OUT_DIR's last part should be $name (ht1.sh's HT_GUEST_DIR), not $(basename "$4")"
mkdir -p "$4"
cd "$4"
wdir=$(pwd)
[[ -e $DISK ]] && die "$4/$DISK already exists; move it away to rebuild"
[[ -e uefi-vars.fd ]] && die "$4/uefi-vars.fd is an older build's, and ht1.sh would boot with it; move it away to rebuild"

work=$(mktemp -d)
qemu_pid=""
# keep_evidence: a failure's state into OUT_DIR/failed-<time>/, before the work
# dir goes: the rehearsal's logs, facts and screens, the installed disk's OVMF
# variables, the check boot's vm-run.log, and the SSH key for the disk left in
# OUT_DIR (mode 600).  Never the stick's copy, the drive with the ISO, the
# sockets or setup.sh.
keep_evidence() {
    local d f
    d=$wdir/failed-$(date +%Y%m%dT%H%M%S)
    mkdir -p "$d"
    for f in "$work"/vos/*.log "$work"/vos/*.txt "$work"/vos/*.err "$work"/vos/*.png "$work"/vos/vars-disk.fd "$work"/vm-run.log; do
        if [[ -f $f ]]; then cp -p "$f" "$d/"; fi
    done
    for f in id_ed25519 id_ed25519.pub; do
        if [[ -f $work/vos/keys/$f ]]; then install -m 600 "$work/vos/keys/$f" "$d/$f"; fi
    done
    echo "make-vitruvian: the failure's logs, screens and firmware variables are in $d" >&2
}
cleanup() {
    local rc=$?
    # (|| :, for set -e: a VM that is gone already fails the kill, which would
    # end this trap here, the evidence not kept and $work left.)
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
VITRUVIAN_GUEST=$name VITRUVIAN_GUEST_SETUP=$work/setup.sh DISK_DIR=$wdir ADD_SSH_KEY=$add_key \
    bash "$REHEARSAL" "$img" "$iso" "$work/vos" "$(free_port)" \
    </dev/null >install.log 2>&1 || rc=$?
echo "The install took $(( $(date +%s) - t0 )) s (exit $rc)"
cp "$work/vos/bootstrap.log" bootstrap.log 2>/dev/null || :
cp "$work/vos/console-rescue.log" install-serial.log 2>/dev/null || :
cp "$work/vos/console-vitruvian.log" first-boot-serial.log 2>/dev/null || :
cp "$work/vos/guest-setup.log" guest-setup.log 2>/dev/null || :
[[ $rc == 0 && $(tail -n 1 install.log) == INSTALLED ]] || {
    tail -n 20 install.log >&2
    die "the install failed (exit $rc); see install.log, bootstrap.log, install-serial.log, first-boot-serial.log and guest-setup.log"
}
mv internal.qcow2 "$DISK"
install -m 600 "$work/vos/keys/id_ed25519" id_ed25519
install -m 644 "$work/vos/keys/id_ed25519.pub" id_ed25519.pub
rm -rf "$work/vos"
echo "$RUN_OPTIONS" >vm-run-options

# --- The check boot -----------------------------------------------------------------
# As ht1.sh boots it: vm-run in the background with a fresh variable store, on a
# free SSH port, its serial console in a file, until root answers on SSH (else
# die).
echo "Check boot, alone (vm-run-options, --snapshot); the console goes to $wdir/check-boot-serial.log"
sport=$(free_port)
ssh_root=(ssh -q -i id_ed25519 -p "$sport" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null
    -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=30 root@127.0.0.1)
read -ra opts <vm-run-options
t0=$SECONDS
SSH_PORT=$sport setsid "$here/vm-run" --serial-log check-boot-serial.log "${opts[@]}" --snapshot "$DISK" </dev/null >"$work/vm-run.log" 2>&1 &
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
# What /dev/console was given is on the serial port.
for _ in $(seq 10); do grep -aqF "$SERIAL_MARK" check-boot-serial.log && break; sleep 1; done
grep -aqF "$SERIAL_MARK" check-boot-serial.log ||
    die "what the guest wrote to /dev/console isn't on the serial port; see $wdir/check-boot-serial.log"
echo "ok    the guest's console is on the serial port"
# The firmware's entries, by BackShot1's bs1-efi (V\OS has no efibootmgr).  The
# store was fresh, so they are the ones that the firmware makes by itself (its
# menu, the disk, the network).  None may name a disk partition (HD): V\OS adds
# none when it starts, and it was EFI/BOOT/BOOTX64.EFI that the firmware ran.
timeout 60 "${ssh_root[@]}" 'python3 - list' <"$BS1_EFI" >check-boot-firmware.txt ||
    die "the firmware's boot entries can't be read; see check-boot-firmware.txt"
grep -qE '^BootCurrent: *[0-9A-F]{4}' check-boot-firmware.txt || die "no BootCurrent in check-boot-firmware.txt"
! grep -qF 'HD(' check-boot-firmware.txt || die "a boot entry names a disk partition, though the store was fresh and V\\OS makes none; see check-boot-firmware.txt"
echo "ok    started by EFI/BOOT/BOOTX64.EFI: no boot entry names a disk partition"
timeout 60 "${ssh_root[@]}" 'sync; systemctl poweroff' </dev/null 2>/dev/null || :
for _ in $(seq 90); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 2; done
kill "$qemu_pid" 2>/dev/null && die "the guest did not power off"
wait "$qemu_pid" 2>/dev/null || :
qemu_pid=""

qemu-img snapshot -c fresh-install "$DISK"
echo "Done: $wdir/$DISK ($(du -h "$DISK" | cut -f1) on disk), snapshot \"fresh-install\""
