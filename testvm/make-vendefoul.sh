#!/usr/bin/env bash
# Build the private test guest vendefoul6: Vendefoul Wolf 6, the Bspwm edition
# of 2026-05-31 (Devuan 6 excalibur underneath, sysvinit's init with OpenRC),
# laid out as its installer Refracta does without encryption
# (docs/design/vendefoul-wolf.md): GPT, a 512 MiB ESP, an ext4 root holding
# /boot, a 256 MiB swap file; shim and GRUB in EFI/BOOT alone, with no firmware
# boot entry.  It is installed as BackShot1 installs Vendefoul Wolf on a
# testbed, by realworld/vendefoul-bootstrap.sh on the rescue stick, in QEMU,
# through realworld/vendefoul-bootstrap-qemu.sh's VENDEFOUL_GUEST mode, onto the
# farm's virtio disk; then made a farm guest.  BackShot1's bs1-adopt is not run.
#
# Usage: ./make-vendefoul.sh NAME ISO TEST_IMG OUT_DIR
#   e.g. ./make-vendefoul.sh vendefoul6 \
#            /bkoscratch/rebuild-inputs/vendefoul/VendefoulWolf-Bspwm-20260531_1352.iso \
#            RESCUE_TEST_IMG /bkoscratch/vendefoul-wt/vms/vendefoul6
#
# NAME is the guest, vendefoul6: a private one, neither registered nor
# published.  HoltTest1 reads it through HT_GUEST_DIR=OUT_DIR, whose last part
# must therefore be vendefoul6.  ISO is VendefoulWolf-Bspwm-20260531_1352.iso
# (vendefoul-bootstrap.sh checks its pinned sha256).  TEST_IMG is a rescue image
# from "make-img.sh --test" (copied, never written).  stick/add-ssh-key.sh is
# taken from ADD_SSH_KEY, else ../stick, else ~/backotter-work/stick.  The
# scratch (the stick's copy, and the fake backup drive with the ISO: about
# 5 GiB) is in TMPDIR, the disk in OUT_DIR.  The install VM has 8 GiB of RAM:
# `cmp-run.sh --reserve 8 12`.
#
# Nothing is downloaded, and no package is installed, upgraded or removed here.
# The image has an unsigned package source (apt.fury.io) in its APT set-up.  No
# step runs apt, and the image doesn't tell APT's daily job to fetch anything.
# The check boot checks that no package list was fetched.
#
# What differs from the install that a person makes with Refracta:
#
#   1. What vendefoul-bootstrap.sh's header lists ("What differs from a
#      person's install", and BackShot1's own part after it): among others
#      root's SSH key, a drop-in for sshd that lets root in by key only, and a
#      host key made by the rehearsal.
#   2. The farm's setup, at the first boot (setup_script, below), and nothing
#      else:
#      - root and "tester" get one password.  /root/root-password and
#        /root/tester-password, the bootstrap's own files, go.
#      - GRUB_CMDLINE_LINUX_DEFAULT keeps the image's words ("quiet
#        tpm_tis.interrupts=0") and gets "console=tty0 console=ttyS0,115200n8"
#        after them; then update-grub.  So the kernel's and init's console is
#        the serial port, on the restored disk too, where load makes grub.cfg
#        again from the same file.
#      - /etc/inittab gets a login prompt on ttyS0, which sysvinit's init
#        doesn't start by itself (as the farm's mx25).
#
# LightDM and its login screen, OpenRC's runlevels, the ESP and the image's live
# initrd stay as installed.  The image has no Plymouth, so nothing hides the
# console.
#
# The check boot then starts the disk alone, as vm-run-options says, with
# --snapshot, and checks it.  Three of its checks are there for what HoltTest1
# compares:
#   services     by ht1.sh's own rule for OpenRC: a service that isn't started
#                here would be "down" on both sides, and so no difference.  One
#                may be: smartmontools, stopped.  The virtio disk has no SMART,
#                so smartd finds no disk to watch and exits.  It is printed as a
#                note.
#   the clock    sysvinit's udev rule gives the kernel the time zone
#                (Europe/Paris: 60 minutes east in winter), and FAT keeps local
#                times.  So this system may show the ESP's files an hour off
#                from what the rescue stick wrote.  The check says which zone
#                the kernel has, and takes it off before it judges the times.
#                (judge.py excuses the times of all five files on this ESP.)
#   virtio       in the initrd, and MODULES=most, by which load's
#                update-initramfs puts it in the restored system's too.
#
# Results, in OUT_DIR:
#   NAME.qcow2            the guest's 40 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" taken after the check boot
#   vm-run-options        RUN_OPTIONS, below: Secure Boot off, as the project's
#                         unsigned kernel needs; the serial that the disk was
#                         installed with
#   root-password         the password of root and of "tester" (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root
#   install.log           vendefoul-bootstrap-qemu.sh's output; bootstrap.log,
#                         vendefoul-bootstrap.sh's own; install-serial.log, the
#                         rescue stick's serial console; first-boot-serial.log
#                         and first-boot-screen.png, the installed disk's first
#                         boot; guest-setup.log
#   check-boot.txt, check-boot-firmware.txt, check-boot-serial.log
#
# There is no uefi-vars.fd, on purpose.  Refracta makes no firmware boot entry,
# so the guest has no firmware variables of its own to keep.  Without that file,
# vm-run and ht1.sh give each boot of the source and of the restored disk a
# fresh store, and the firmware starts EFI/BOOT/BOOTX64.EFI.  A saved store
# stopped V\OS, which has no boot entry of its own either, in the UEFI shell
# (docs/design/vitruvian.md, "No saved firmware variables").  ht1.sh takes a
# uefi-vars.fd that it finds beside the disk, so an old one there is refused.
#
# On a failure, OUT_DIR/failed-<time>/ keeps the rest of the evidence
# (keep_evidence), and OUT_DIR the disk (internal.qcow2 when the install
# failed).
#
# Needs: what vendefoul-bootstrap-qemu.sh does (qemu-system-x86_64 with KVM,
# OVMF, qemu-img, mkfs.xfs, sfdisk, ssh, ssh-keygen, python3), and openssl.
# Runs as an ordinary user in the kvm group.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

ISO_NAME=VendefoulWolf-Bspwm-20260531_1352.iso
BOOT_TIMEOUT=600
USERNAME=tester
# The image's GRUB_CMDLINE_LINUX_DEFAULT, and the farm's words after it.
WORDS="quiet tpm_tis.interrupts=0"
KARGS="console=tty0 console=ttyS0,115200n8"
RUN_OPTIONS="--uefi --no-secure-boot --disk-serials BKOVWTEST --memory 4096"

here=$(dirname "$(realpath "$0")")
REHEARSAL=$here/realworld/vendefoul-bootstrap-qemu.sh
BS1_EFI=$here/realworld/backshot1/bs1-efi
die() { echo "make-vendefoul: $*" >&2; exit 1; }

# setup_script HASH: the first boot's setup, run as root by bash -s (the
# password's hash in it, never on a command line).  A second run changes
# nothing.
setup_script() {
    printf 'HASH=%q WORDS=%q KARGS=%q USERNAME=%q\n' "$1" "$WORDS" "$KARGS" "$USERNAME"
    cat <<'SH'
set -euo pipefail
umask 022
printf 'root:%s\n%s:%s\n' "$HASH" "$USERNAME" "$HASH" | chpasswd -e
unset HASH
rm -f /root/root-password /root/tester-password

f=/etc/default/grub
[ "$(grep -c '^GRUB_CMDLINE_LINUX_DEFAULT=' $f)" = 1 ] || { echo "not one GRUB_CMDLINE_LINUX_DEFAULT line in $f"; exit 1; }
cur=$(sed -n 's/^GRUB_CMDLINE_LINUX_DEFAULT="\(.*\)"$/\1/p' $f)
case $cur in
    "$WORDS $KARGS") ;;
    "$WORDS") sed -i "s|^GRUB_CMDLINE_LINUX_DEFAULT=.*|GRUB_CMDLINE_LINUX_DEFAULT=\"$WORDS $KARGS\"|" $f ;;
    *) echo "GRUB_CMDLINE_LINUX_DEFAULT is \"$cur\", not the image's \"$WORDS\""; exit 1 ;;
esac
grep '^GRUB_' $f
# The disk is alone here, so os-prober, which the image leaves on, finds nothing.
# (</dev/null: bash reads the rest of this script from the same stdin.)
update-grub </dev/null 2>&1 | tail -n 5
c=/boot/grub/grub.cfg
first=$(awk '$1 == "linux" { $1 = $1; print; exit }' $c)
case $first in *" ro $WORDS $KARGS") ;; *) echo "grub.cfg's first entry hasn't the serial console: $first"; exit 1 ;; esac
! grep -qE '^[[:space:]]*(menuentry|submenu) .*\(on /dev/' $c || { echo "grub.cfg names another system"; exit 1; }

f=/etc/inittab
grep -q '^T0:' $f || echo 'T0:2345:respawn:/sbin/getty -L ttyS0 115200 vt100' >>$f
[ "$(grep -c '^T0:.*ttyS0' $f)" = 1 ] || { echo "not one login prompt on ttyS0 in $f"; exit 1; }
id "$USERNAME"; hostname
SH
}

# check_script: the check boot's checks, run as root by bash -s.  All in one
# function, so that bash has read its whole input before anything in it could.
# HOST_NOW is this host's clock as the script is sent.
check_script() {
    printf 'NAME=%q WORDS=%q KARGS=%q USERNAME=%q HOST_NOW=%q\n' "$name" "$WORDS" "$KARGS" "$USERNAME" "$(date +%s)"
    cat <<'SH'
NOW=$(date +%s)
export LC_ALL=C
fail=0
t() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }
hash_of() { getent shadow "$1" | cut -d: -f2; }
boot_done() { [ "$(rc-status -r)" = default ] && ! pgrep -x "openrc|rc" >/dev/null && ! rc-status -C -a | grep -q "\[ *starting"; }
# down: ht1.sh's rule for OpenRC (BOOTSTATE): what isn't started in the
# runlevels of a boot, and what crashed in any.
down() {
    rc-status -C -a | awk '/^Runlevel: / { lv = $2; next } /^Dynamic Runlevel: / { lv = $3; next } /^Stacked Runlevel: / { next }
        (lv == "sysinit" || lv == "boot" || lv == "default" || lv == "needed/wanted") && !/\[ *started( [^]]*)?\]/ { print "down " $1 }'
    rc-status -C --crashed | sed 's/^/crashed /'
}
# smartd_only: all that is down is smartmontools, and it is stopped, not in
# another state: smartd finds no disk with SMART here (the header).
smartd_only() { [ "$DOWN" = "down smartmontools" ] && rc-status -C -a | grep -qE "^ *smartmontools +\[ *stopped *\]"; }
greeter() { g=$(pgrep -o -u lightdm -f "(^|/)lightdm-gtk-greeter( |\$)") && x=$(pgrep -o -x "Xorg|X") && echo "$g $x"; }
# The kernel's time zone, in minutes west of UTC, by the raw system call (libc's
# gettimeofday always says 0): what FAT times are read with.
kernel_west() {
    python3 -c 'import ctypes
tv, tz = (ctypes.c_long * 2)(), (ctypes.c_int * 2)()
print(tz[0] if ctypes.CDLL(None).syscall(96, tv, tz) == 0 else "unknown")'
}
# zone_west: the same of the system's time zone, now.
zone_west() {
    z=$(date +%z); m=$((10#${z:1:2} * 60 + 10#${z:3:2}))
    case $z in -*) echo $m ;; *) echo $((-m)) ;; esac
}
# esp_times: "SECONDS PATH" of all on the ESP, as its writer's clock had them:
# the rescue stick's kernel keeps UTC, and this one adds its zone as it reads.
esp_times() { find /boot/efi -mindepth 1 -exec stat -c '%Y %n' {} + | while read -r s p; do echo "$((s - WEST * 60)) $p"; done; }
esp_right() {
    n=0
    while read -r s p; do
        n=$((n + 1))
        [ "$s" -ge $((MADE - 2)) ] && [ "$s" -le "$NOW" ] || { echo "      $p: $s isn't between $MADE and $NOW"; return 1; }
    done <<EOT
$ESP_TIMES
EOT
    [ "$n" = 7 ]
}
checks() {
    for _ in $(seq 60); do boot_done && break; sleep 3; done
    for _ in $(seq 30); do G=$(greeter) && break; sleep 2; done
    K=$(uname -r) R=$(blkid -p -s UUID -o value /dev/vda2)
    DOWN=$(down); WEST=$(kernel_west); ZONE=$(zone_west)
    [ "$WEST" != unknown ] || WEST=99999
    MADE=$(date -d "$(tune2fs -l /dev/vda2 | sed -n 's/^Filesystem created: *//p')" +%s)
    ESP_TIMES=$(esp_times)
    INITRD=$(lsinitramfs "/boot/initrd.img-$K")
    echo "kernel: $K"; runlevel; cat /proc/cmdline /proc/consoles
    findmnt -R /; swapon --show; cat /etc/fstab; lsblk -o NAME,START,SIZE,FSTYPE,FSVER,LABEL,SERIAL
    rc-status -C -a; echo "not started: ${DOWN:-none}"
    echo "clock: guest $NOW, host $HOST_NOW; kernel $WEST minutes west, time zone $ZONE; root made at $MADE"
    cat /etc/adjtime; echo "$ESP_TIMES" | sed 's/^/esp: /'
    echo "initrd: $(echo "$INITRD" | wc -l) files"; echo "$INITRD" | grep virtio
    efibootmgr -v; ls -l /boot; df -B1 / /boot/efi
    t "PID 1 is init, in OpenRC's default runlevel, and the boot has finished" '[ "$(cat /proc/1/comm)" = init ] && boot_done'
    if smartd_only; then DOWN=""; echo "note  smartmontools is stopped: smartd finds no disk with SMART (a virtio disk has none)"; fi
    t "every service of the boot is started, none crashed (rc-status)" \
        '[ -z "$DOWN" ] && [ "$(rc-status -C -a | grep -c "\[ *started")" -ge 30 ]'
    t "ssh and avahi-daemon run" 'rc-service ssh status >/dev/null 2>&1 && rc-service avahi-daemon status >/dev/null 2>&1'
    t "the login screen runs and stays up" '[ -n "$G" ] && sleep 10 && [ "$(greeter)" = "$G" ]'
    t "hostname $NAME" '[ "$(hostname)" = "$NAME" ]'
    t "os-release says Vendefoul Wolf 6" 'grep -qx ID=vendefoul /etc/os-release && grep -qx "VERSION_ID=\"6\"" /etc/os-release'
    t "the command line: the image's words, then the farm's" \
        '[ "$(tr -s " " </proc/cmdline | sed "s/ \$//")" = "BOOT_IMAGE=/boot/vmlinuz-$K root=UUID=$R ro $WORDS $KARGS" ]'
    t "/dev/console is the serial port" 'grep -qE "^ttyS0 .*\([^)]*C" /proc/consoles'
    t "/ is ext4 on vda2, with /boot; the ESP is vda1" \
        '[ "$(findmnt -no SOURCE,FSTYPE / | xargs)" = "/dev/vda2 ext4" ] && ! mountpoint -q /boot && [ "$(findmnt -no SOURCE,FSTYPE /boot/efi | xargs)" = "/dev/vda1 vfat" ]'
    t "the swap in use is /swapfile, the only one" '[ "$(swapon --show=NAME --noheadings | xargs)" = /swapfile ]'
    t "the ESP holds EFI/BOOT alone: shim, GRUB and its stub" \
        '[ "$(cd /boot/efi && find . -type f | sort | xargs)" = "./EFI/BOOT/BOOTX64.CSV ./EFI/BOOT/BOOTX64.EFI ./EFI/BOOT/grub.cfg ./EFI/BOOT/grubx64.efi ./EFI/BOOT/mmx64.efi" ]'
    t "the clock is the host's, within a minute" '[ $((NOW - HOST_NOW)) -ge -60 ] && [ $((NOW - HOST_NOW)) -le 60 ]'
    t "the hardware clock is kept in UTC" '[ "$(sed -n 3p /etc/adjtime)" = UTC ]'
    t "the kernel's time zone is UTC or the system's ($WEST minutes west)" '[ "$WEST" -eq 0 ] || [ "$WEST" -eq "$ZONE" ]'
    t "the ESP's times are the install's, by that zone" esp_right
    t "virtio is in the initrd, and MODULES=most" \
        'echo "$INITRD" | grep -qE "/virtio_blk\.ko(\.|\$)" && echo "$INITRD" | grep -qE "/virtio_pci\.ko(\.|\$)" &&
         [ "$(cat /etc/initramfs-tools/initramfs.conf /etc/initramfs-tools/conf.d/* | sed -n "s/^MODULES=//p" | tail -n 1)" = most ]'
    t "the firmware's variables are mounted, and efibootmgr reads them" \
        'mountpoint -q /sys/firmware/efi/efivars && efibootmgr | grep -qE "^BootCurrent: [0-9A-F]{4}"'
    t "root and $USERNAME have one password" 'case $(hash_of root) in "\$6\$"*) true ;; *) false ;; esac && [ "$(hash_of root)" = "$(hash_of "$USERNAME")" ]'
    t "no password file of the bootstrap's in /root" '[ ! -e /root/root-password ] && [ ! -e /root/tester-password ]'
    t "dpkg --audit is clean, and no package list was fetched" \
        '[ -z "$(dpkg --audit)" ] && [ -z "$(find /var/lib/apt/lists -type f ! -name lock)" ]'
}
checks </dev/null 2>&1; exit $fail
SH
}

[[ $# -eq 4 ]] || die "usage: $0 NAME ISO TEST_IMG OUT_DIR"
name=$1
[[ $name == vendefoul6 ]] || die "NAME is vendefoul6, not '$name'"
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
add_key=$(realpath "$add_key")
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
    for f in "$work"/vw/*.log "$work"/vw/*.txt "$work"/vw/*.err "$work"/vw/*.png "$work"/vw/vars-disk.fd "$work"/vm-run.log; do
        if [[ -f $f ]]; then cp -p "$f" "$d/"; fi
    done
    for f in id_ed25519 id_ed25519.pub; do
        if [[ -f $work/vw/keys/$f ]]; then install -m 600 "$work/vw/keys/$f" "$d/$f"; fi
    done
    echo "make-vendefoul: the failure's logs, screens and firmware variables are in $d" >&2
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
# VENDEFOUL_BS1, the rehearsal's restore half, stays off whatever the caller set.
echo "Installing through the rescue stick; its output goes to $wdir/install.log"
t0=$(date +%s)
rc=0
env -u VENDEFOUL_BS1 VENDEFOUL_GUEST="$name" VENDEFOUL_GUEST_SETUP="$work/setup.sh" DISK_DIR="$wdir" ADD_SSH_KEY="$add_key" \
    bash "$REHEARSAL" "$img" "$iso" "$work/vw" "$(free_port)" \
    </dev/null >install.log 2>&1 || rc=$?
echo "The install took $(( $(date +%s) - t0 )) s (exit $rc)"
cp "$work/vw/bootstrap.log" bootstrap.log 2>/dev/null || :
cp "$work/vw/console-rescue.log" install-serial.log 2>/dev/null || :
cp "$work/vw/console-alone.log" first-boot-serial.log 2>/dev/null || :
cp "$work/vw/screen-alone-last.png" first-boot-screen.png 2>/dev/null || :
cp "$work/vw/guest-setup.log" guest-setup.log 2>/dev/null || :
[[ $rc == 0 && $(tail -n 1 install.log) == INSTALLED ]] || {
    tail -n 20 install.log >&2
    die "the install failed (exit $rc); see install.log, bootstrap.log, install-serial.log, first-boot-serial.log and guest-setup.log"
}
mv internal.qcow2 "$DISK"
install -m 600 "$work/vw/keys/id_ed25519" id_ed25519
install -m 644 "$work/vw/keys/id_ed25519.pub" id_ed25519.pub
rm -rf "$work/vw"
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
grep -E '^(ok|FAIL|note)  ' check-boot.txt
# The login prompt on ttyS0 (init starts it when rc has ended).
prompt="(^|[^[:alnum:]])$name login:"
for _ in $(seq 30); do grep -aqE "$prompt" check-boot-serial.log && break; sleep 2; done
grep -aqE "$prompt" check-boot-serial.log || die "no login prompt on the serial port; see $wdir/check-boot-serial.log"
echo "ok    a login prompt on the serial port"
# The firmware's entries, by BackShot1's bs1-efi.  The store was fresh, so they
# are the ones that the firmware makes by itself (its menu, the disk, the
# network).  None may name a disk partition (HD): Vendefoul Wolf adds none when
# it starts, and it was EFI/BOOT/BOOTX64.EFI that the firmware ran.
timeout 60 "${ssh_root[@]}" 'python3 - list' <"$BS1_EFI" >check-boot-firmware.txt ||
    die "the firmware's boot entries can't be read; see check-boot-firmware.txt"
grep -qE '^BootCurrent: *[0-9A-F]{4}' check-boot-firmware.txt || die "no BootCurrent in check-boot-firmware.txt"
! grep -qF 'HD(' check-boot-firmware.txt || die "a boot entry names a disk partition, though the store was fresh and Vendefoul Wolf makes none; see check-boot-firmware.txt"
echo "ok    started by EFI/BOOT/BOOTX64.EFI: no boot entry names a disk partition"
timeout 60 "${ssh_root[@]}" 'sync; poweroff' </dev/null 2>/dev/null || :
for _ in $(seq 90); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 2; done
kill "$qemu_pid" 2>/dev/null && die "the guest did not power off"
wait "$qemu_pid" 2>/dev/null || :
qemu_pid=""

qemu-img snapshot -c fresh-install "$DISK"
echo "Done: $wdir/$DISK ($(du -h "$DISK" | cut -f1) on disk), snapshot \"fresh-install\""
