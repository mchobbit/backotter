#!/usr/bin/env bash
# Build a MiniOS 6 test guest for bko-holt from MiniOS's own live ISO, with
# MiniOS's own installer, unattended: "minios-deploy install DISK --mode
# native", its whole-disk placement and its packages downloaded
# (docs/design/minios-native.md), under QEMU with KVM.
#
# Usage: ./make-minios.sh NAME ISO OUT_DIR
#   e.g. ./make-minios.sh minios6 ~/backotter-work/minios-wt/iso/minios-trixie-xfce-standard-amd64-6.0.5.iso \
#            ~/backotter-work/minios-wt/vms/minios6
#
# NAME is the guest, a private one, neither registered nor published:
#   minios6        UEFI with Secure Boot on; the design's V1 (grub-common and
#                  efibootmgr downloaded, MiniOS's signed shim and GRUB)
#   minios6-bios   BIOS; the design's V4 (grub-pc downloaded)
# HoltTest1 reads it through HT_GUEST_DIR=OUT_DIR, whose last part must
# therefore be NAME.  ISO is checked against the SHA-256 pinned below.
#
# The live system starts as its menu's "Start without saving", with QEMU's
# -kernel, so that nobody has to answer a menu.  Three things are added: a
# serial console, text mode, and systemd.run=, by which systemd fetches
# install_script (below) from 10.0.2.2, the host's 127.0.0.1, and runs it (as
# make-anduinos.sh does).
#
# For minios6 the live system boots with Secure Boot off (OVMF's Secure Boot
# build with no keys): firmware that has keys would refuse a kernel given by
# -kernel.  The installer's native mode does the same either way.  The check
# boot, and every later one, has Secure Boot on with Microsoft's keys
# (vm-run --uefi).
#
# What the farm changes in the installed system, all in install_script:
#   - root and "tester" get one password, root an SSH key;
#   - /etc/ssh/sshd_config.d/99-bko-test-guest.conf lets root in by key: the
#     installer's own block in sshd_config says "PermitRootLogin no";
#   - /etc/default/grub.d/99-bko-test-guest.cfg adds the serial console to
#     GRUB_CMDLINE_LINUX_DEFAULT, and grub.cfg is made again as the installer
#     makes it.
# The desktop, the ESP and the boot code stay as installed.
#
# The packages come from Debian's and MiniOS's servers on the day of the
# build: they aren't pinned.
#
# Results, in OUT_DIR:
#   NAME.qcow2            the guest's 16 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" taken after the check boot
#   vm-run-options        how to boot it.  The disk keeps its serial: the
#                         installer names the disk by it (grub-pc's
#                         install_devices is /dev/disk/by-id/virtio-SERIAL)
#   root-password         the password of root and of "tester" (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root
#   install-serial.log    the live system's serial console, with the
#                         installer's output and its own grub.cfg
#   check-boot.txt        the first boot of the disk alone: what the design
#                         left open (/etc/minios-release, the GRUB packages,
#                         update-grub, Secure Boot, boot entries, the ESP's
#                         files), then the checks
#   dpkg-status           the guest's /var/lib/dpkg/status
#   check-boot-serial.log
# After a failure they stay, with the disk, for a look.
#
# Run it under "cmp-run.sh --reserve 1 5": the VM has 4 GiB of RAM; TMPDIR
# takes the kernel and initramfs only, the disk is in OUT_DIR.
#
# Needs: qemu-system-x86_64 with KVM, OVMF, qemu-img, xorriso, openssl,
# python3, ssh, ssh-keygen.  Runs as an ordinary user in the kvm group.

set -euo pipefail

ISO_NAME=minios-trixie-xfce-standard-amd64-6.0.5.iso
ISO_SHA256=2758b1c735f8e101334fe557e8392078631b27e472ca0767e542db781ef4180a
KVER=6.12.121+deb13-amd64
# The words of "Start without saving" in the ISO's grub.cfg, without "quiet".
LIVE_OPTIONS="boot=live load_ramdisk=1 prompt_ramdisk=0 rw printk.time=0 consoleblank=0 net.ifnames=0 biosdevname=0"
DISK_SIZE=16G
SERIAL=BKOMINIOS6
INSTALL_MEMORY=4096
INSTALL_TIMEOUT=3600
BOOT_TIMEOUT=600
USERNAME=tester
KARGS="console=tty0 console=ttyS0,115200n8"
OVMF_CODE=/usr/share/OVMF/OVMF_CODE_4M.secboot.fd
OVMF_VARS=/usr/share/OVMF/OVMF_VARS_4M.fd

here=$(dirname "$(realpath "$0")")
said="" work="" qemu_pid="" server=""
die() { said=yes; echo "make-minios: $*" >&2; exit 1; }
# Every end has its line, "Done:" or "make-minios:", for whoever waits on the log.
cleanup() {
    local rc=$?
    # A signal's end can come here with 0.
    [[ -n $said ]] || echo "make-minios: stopped, $( ((rc)) && echo "exit $rc" || echo "by a signal")" >&2
    [[ -z $qemu_pid ]] || kill "$qemu_pid" 2>/dev/null || :
    [[ -z $server ]] || kill "$server" 2>/dev/null || :
    [[ -z $work ]] || { chmod -R u+w "$work"; rm -rf "$work"; }
}
trap cleanup EXIT

# install_script HASH KEY: what the live system runs as root.  Its last line on
# the serial console is BACKOTTER-INSTALL-OK or BACKOTTER-INSTALL-FAILED: WHY.
install_script() {
    printf 'NAME=%q FIRMWARE=%q USERNAME=%q KARGS=%q HASH=%q KEY=%q\n' "$name" "$firmware" "$USERNAME" "$KARGS" "$1" "$2"
    cat <<'SH'
set -uo pipefail
DISK=/dev/vda T=/mnt/bko-target
# The serial console is opened afresh for each line, as in anduinos/install.sh.
exec > >(while IFS= read -r l; do printf '%s\r\n' "$l" >/dev/ttyS0; done) 2>&1
finish() { sync; echo "$1"; sleep 2; systemctl poweroff; exit 0; }
fail() { finish "BACKOTTER-INSTALL-FAILED: $*"; }
in_t() { chroot $T "$@"; }

echo "bko-install: $(uname -r); $(tr '\n' ' ' </etc/minios-release)"
if [ -d /sys/firmware/efi ]; then live=uefi; else live=bios; fi
[ $live = "$FIRMWARE" ] || fail "the live system started by $live, not $FIRMWARE"

# --- The installer ---
minios-deploy install $DISK --mode native --placement erase_all --filesystem ext4 --download-packages --yes \
    --hostname "$NAME" --username "$USERNAME" --enable-services ssh </dev/null || fail "minios-deploy: exit $?"
udevadm settle
root=$(lsblk -nrpo NAME,FSTYPE $DISK | awk '$2 == "ext4" { print $1 }')
[ -b "$root" ] || fail "not one ext4 partition on $DISK: $(lsblk -nrpo NAME,FSTYPE $DISK | tr '\n' ' ')"
mkdir -p $T
mount "$root" $T || fail "could not mount $root"
for d in dev dev/pts proc sys run; do mount --bind /$d $T/$d || fail "could not bind /$d"; done
# Where the download fails, the installer goes on without the packages and
# installs another loader (V2 or V5), and says so only in passing.
in_t sh -c 'command -v grub-mkconfig' || fail "no grub-mkconfig: the installer didn't download its packages"
[ $FIRMWARE = uefi ] || in_t dpkg-query -W grub-pc || fail "no grub-pc: the installer didn't download its packages"
echo "bko-install: the installer's own grub.cfg:"
cat $T/boot/grub/grub.cfg || fail "the installer left no grub.cfg"
echo "bko-install: end of grub.cfg"

# --- The farm's changes ---
printf 'root:%s\n%s:%s\n' "$HASH" "$USERNAME" "$HASH" | in_t chpasswd -e || fail "chpasswd"
install -d -m 700 $T/root/.ssh
printf '%s\n' "$KEY" >$T/root/.ssh/authorized_keys
chmod 600 $T/root/.ssh/authorized_keys
# A Match block wins over the installer's global "PermitRootLogin no".
printf '# BackOtter test guest (testvm/make-minios.sh)\nMatch User root\n    PermitRootLogin prohibit-password\n' \
    >$T/etc/ssh/sshd_config.d/99-bko-test-guest.conf || fail "could not write the sshd drop-in"
in_t systemctl is-enabled ssh.service || fail "ssh.service isn't enabled"
# The words so far, as grub-mkconfig reads them (UEFI has no /etc/default/grub).
# GRUB_CMDLINE_LINUX is set by the installer's minios-native.cfg, read after 99-.
cur=$(in_t bash -c 'for f in /etc/default/grub /etc/default/grub.d/*.cfg; do [ ! -e "$f" ] || . "$f"; done; echo "${GRUB_CMDLINE_LINUX_DEFAULT-}"')
printf '# BackOtter test guest (testvm/make-minios.sh): the serial console\nGRUB_CMDLINE_LINUX_DEFAULT="%s"\n' \
    "${cur:+$cur }$KARGS" >$T/etc/default/grub.d/99-bko-test-guest.cfg || fail "could not write the GRUB drop-in"
in_t grub-mkconfig -o /boot/grub/grub.cfg || fail "grub-mkconfig"
grep -q -- "$KARGS" $T/boot/grub/grub.cfg || fail "grub.cfg hasn't the serial console"

umount -R $T || fail "could not unmount $T"
finish BACKOTTER-INSTALL-OK
SH
}

# check_script: the check boot's facts and checks, run as root by bash -s.  All
# in one function, so that bash has read its whole input before it runs any.
check_script() {
    printf 'NAME=%q FIRMWARE=%q USERNAME=%q\n' "$name" "$firmware" "$USERNAME"
    cat <<'SH'
fail=0
t() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }
has() { [ "$(dpkg-query -W -f '${db:Status-Status}' "$1" 2>/dev/null)" = installed ]; }
checks() {
    state=$(timeout 300 systemctl is-system-running --wait)
    echo "state: $state"; echo "failed units:"; systemctl --failed --no-legend --plain
    uname -r; cat /proc/cmdline
    echo "--- /etc/minios-release"
    if [ -e /etc/minios-release ]; then cat /etc/minios-release; else echo "MISSING"; fi
    dpkg -S /etc/minios-release
    echo "--- packages: dpkg --audit, then the versions"
    dpkg --audit
    for p in grub-common grub2-common grub-pc grub-pc-bin efibootmgr os-prober dracut dracut-core \
        minios-native-dracut initramfs-tools mokutil shim-signed; do
        if has $p; then dpkg-query -W $p; else echo "$p: not installed"; fi
    done
    for c in update-grub grub-mkconfig grub-install; do echo "$c: $(command -v $c || echo none)"; done
    debconf-show grub-pc 2>/dev/null | grep install_devices
    echo "--- disks"
    lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTTYPENAME,PARTLABEL,UUID,SERIAL; cat /etc/fstab; findmnt --real
    ls -l /boot; head -n 50 /etc/default/grub.d/*.cfg
    if [ "$FIRMWARE" = uefi ]; then
        # The variable's fifth byte: 1 is on.  Read whole, as uutils' od must
        # (ubuntu-core/probe.sh).  MiniOS has no mokutil of its own.
        sb=$(od -An -tu1 -v /sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c | awk 'NR == 1 { print $5 }')
        echo "--- Secure Boot (the firmware's SecureBoot variable): $sb"
        mokutil --sb-state
        efibootmgr -v
        echo "--- the ESP's files"
        find /boot/efi -type f -printf '%s\t%p\n' | sort -k 2
        find /boot/efi -name grub.cfg -exec head -n 20 {} +
    fi
    echo "--- checks"
    t "the boot finished" '[ "$state" = running ] || [ "$state" = degraded ]'
    t "hostname $NAME, user $USERNAME" '[ "$(hostname)" = "$NAME" ] && id "$USERNAME" >/dev/null'
    t "/ is ext4 on the disk" '[ "$(findmnt -no FSTYPE /)" = ext4 ]'
    t "dpkg has nothing half-installed" '[ -z "$(dpkg --audit)" ]'
    if [ "$FIRMWARE" = uefi ]; then
        t "started by UEFI, with Secure Boot on" '[ "$sb" = 1 ]'
        t "V1: grub-common without grub-pc" 'has grub-common && ! has grub-pc'
        t "the ESP is at /boot/efi, with EFI/boot/bootx64.efi" \
            '[ "$(findmnt -no FSTYPE /boot/efi)" = vfat ] && [ -f /boot/efi/EFI/boot/bootx64.efi ]'
    else
        t "started by BIOS" '[ ! -d /sys/firmware/efi ]'
        t "V4: grub-pc, with grub-install's core.img" 'has grub-pc && [ -f /boot/grub/i386-pc/core.img ]'
    fi
}
checks </dev/null 2>&1; exit $fail
SH
}

[[ $# -eq 3 ]] || die "usage: $0 NAME ISO OUT_DIR"
name=$1
case $name in
    minios6) firmware=uefi opts=(--uefi --disk-serials "$SERIAL") ;;
    minios6-bios) firmware=bios opts=(--disk-serials "$SERIAL") ;;
    *) die "NAME is minios6 or minios6-bios, not '$name'" ;;
esac
[[ -f $2 ]] || die "no such ISO: $2"
iso=$(realpath "$2")
[[ $(basename "$(realpath -m "$3")") == "$name" ]] || die "OUT_DIR's last part must be $name (HT_GUEST_DIR), not $3"
for t in qemu-system-x86_64 qemu-img xorriso openssl python3 ssh ssh-keygen; do
    command -v $t >/dev/null || die "needs $t"
done
DISK=$name.qcow2
mkdir -p "$3"
cd "$3"
out=$(pwd)
[[ ! -e $DISK ]] || die "$out/$DISK already exists; move it away to rebuild"

echo "Checking the SHA-256 of $iso"
[[ $(sha256sum <"$iso" | cut -d' ' -f1) == "$ISO_SHA256" ]] || die "$iso isn't $ISO_NAME: its SHA-256 isn't $ISO_SHA256"

work=$(mktemp -d)

free_port() { python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'; }

xorriso -osirrox on -indev "$iso" -extract "/minios/boot/vmlinuz-$KVER" "$work/vmlinuz" \
    -extract "/minios/boot/initrfs-$KVER.img" "$work/initrd" 2>/dev/null ||
    die "could not extract the kernel and initramfs from $iso"

umask 077
password=$(openssl rand -base64 18)
printf '%s\n' "$password" >root-password
hash=$(printf '%s' "$password" | openssl passwd -6 -stdin)
[[ -e id_ed25519 ]] || ssh-keygen -q -t ed25519 -N '' -C "root@$name test guest" -f id_ed25519
mkdir "$work/www"
install_script "$hash" "$(cat id_ed25519.pub)" >"$work/www/install.sh"
umask 022

# --- Install ------------------------------------------------------------------------
port=$(free_port)
python3 -m http.server --bind 127.0.0.1 --directory "$work/www" "$port" >"$work/http.log" 2>&1 &
server=$!
# No $, % (systemd expands them) or glob in this; systemd.wants= and
# systemd.unit= run it in a whole boot with a network, not in one of its own
# (make-anduinos.sh).  A getty on ttyS0 would cut the script's output off.
run="until curl -fsS -o /run/bko-install.sh http://10.0.2.2:$port/install.sh; do sleep 2; done; exec /usr/bin/bash /run/bko-install.sh"
append="$LIVE_OPTIONS $KARGS systemd.unit=multi-user.target"
append+=" systemd.run=\"/usr/bin/bash -c '$run'\" systemd.wants=kernel-command-line.service"
append+=" systemd.run_success_action=none systemd.run_failure_action=poweroff"
append+=" systemd.mask=serial-getty@ttyS0.service"

if [[ $firmware == uefi ]]; then
    cp "$OVMF_VARS" "$work/vars.fd"
    machine=(-machine "q35,smm=on" -global "driver=cfi.pflash01,property=secure,value=on"
        -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF_CODE"
        -drive "if=pflash,format=raw,unit=1,file=$work/vars.fd")
else
    machine=(-machine pc)
fi
qemu-img create -q -f qcow2 "$DISK" "$DISK_SIZE"
echo "Installing; the live system's console goes to $out/install-serial.log"
t0=$SECONDS
timeout "$INSTALL_TIMEOUT" qemu-system-x86_64 \
    -enable-kvm -cpu host -smp 4 -m "$INSTALL_MEMORY" "${machine[@]}" \
    -drive "if=none,id=hd0,file=$DISK,format=qcow2,discard=unmap" -device "virtio-blk-pci,drive=hd0,serial=$SERIAL" \
    -drive "file=$iso,media=cdrom,readonly=on" \
    -nic user,ipv6=off,model=virtio-net-pci \
    -kernel "$work/vmlinuz" -initrd "$work/initrd" -append "$append" \
    -display none -serial file:install-serial.log -monitor none -no-reboot </dev/null &
# In the background, so that cleanup can stop it (timeout passes TERM on).
qemu_pid=$! rc=0
wait "$qemu_pid" || rc=$?
qemu_pid=""
((rc == 0)) || die "the install failed or timed out (exit $rc); see $out/install-serial.log"
echo "The install took $((SECONDS - t0)) s"
grep -aq BACKOTTER-INSTALL-OK install-serial.log || {
    grep -a BACKOTTER-INSTALL-FAILED install-serial.log >&2 || :
    die "the install did not finish; see $out/install-serial.log"
}
kill "$server" 2>/dev/null || :
server=""
echo "${opts[*]}" >vm-run-options

# --- The check boot: the disk alone, as every later boot ----------------------------
echo "Check boot (vm-run ${opts[*]}); the console goes to $out/check-boot-serial.log"
sport=$(free_port)
ssh_root=(ssh -q -i id_ed25519 -p "$sport" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null
    -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=30 root@127.0.0.1)
SSH_PORT=$sport setsid "$here/vm-run" "${opts[@]}" --serial-log check-boot-serial.log "$DISK" \
    </dev/null >"$work/vm-run.log" 2>&1 &
qemu_pid=$!
up=no end=$((SECONDS + BOOT_TIMEOUT))
while ((SECONDS < end)); do
    kill -0 "$qemu_pid" 2>/dev/null || break
    timeout 30 "${ssh_root[@]}" true </dev/null 2>/dev/null && { up=yes; break; }
    sleep 5
done
[[ $up == yes ]] || { cat "$work/vm-run.log" >&2; die "the guest never answered on SSH; see $out/check-boot-serial.log"; }
check_script | timeout 600 "${ssh_root[@]}" 'bash -s' >check-boot.txt ||
    { cat check-boot.txt >&2; die "the check boot isn't right; see $out/check-boot.txt"; }
grep -E '^ok    ' check-boot.txt
timeout 60 "${ssh_root[@]}" 'cat /var/lib/dpkg/status' </dev/null >dpkg-status
[[ -s dpkg-status ]] || die "could not read the guest's /var/lib/dpkg/status"
timeout 60 "${ssh_root[@]}" 'sync; systemctl poweroff' </dev/null 2>/dev/null || :
for _ in $(seq 60); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 2; done
kill "$qemu_pid" 2>/dev/null && die "the guest did not power off"
wait "$qemu_pid" 2>/dev/null || :
qemu_pid=""

qemu-img snapshot -c fresh-install "$DISK"
echo "Done: $out/$DISK ($(du -h "$DISK" | cut -f1) on disk), snapshot \"fresh-install\""
said=yes
