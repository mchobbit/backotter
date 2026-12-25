#!/usr/bin/env bash
# Build the mx254luks test guest: MX Linux 25.4 "Infinity" Xfce (Debian 13
# base, sysvinit) laid out as its installer, minstall (gazelle-installer
# 26.11mx25), does "Regular install using the entire disk" with "Encrypt" and
# the slider at 27 %: GPT, a 256 MiB ESP at /boot/efi, a plain ext4 /boot, one
# LUKS2 volume with an ext4 / and one with an ext4 /home, one passphrase for
# both; crypttab "luks-U UUID=U none luks,keyscript=decrypt_keyctl,..." for
# each, the swap file /swap/swap and zram, shim and Debian's signed GRUB in
# EFI/MX with the NVRAM entry "MX Linux".  So the initramfs asks for the
# passphrase once at every boot, for /'s volume, and sysvinit's
# cryptdisks-early opens /home's with the copy in root's keyring
# (docs/design/mx.md).  It is installed as BackShot1 installs MX on the A100,
# by realworld/mx-bootstrap.sh on the rescue stick, in QEMU, through
# realworld/mx-bootstrap-qemu.sh's MX_GUEST mode, onto the farm's virtio disk;
# then made a farm guest.
#
# Usage: ./make-mx.sh NAME ISO TEST_IMG WORK_DIR
#   e.g. ./make-mx.sh mx254luks /bkoscratch/rebuild-inputs/mx254/MX-25.4_Xfce_x64.iso \
#            ~/backotter-work/images/linux/test/IMG /bkoscratch/mx-wt/vms/mx254luks
#
# NAME is the guest, mx254luks: a private one, neither registered nor
# published (the farm's mx25 is MX 25.3 on a BIOS disk without LUKS).  ISO is
# MX-25.4_Xfce_x64.iso (mx-bootstrap.sh checks its pinned sha256).  TEST_IMG
# is a rescue image from "make-img.sh --test" (copied, never written).
# stick/add-ssh-key.sh is taken from ADD_SSH_KEY, else ../stick, else
# ~/backotter-work/stick.  The scratch (the stick's copy, the fake backup
# drive with the ISO: ~5 GiB) is in TMPDIR, the disk in WORK_DIR; the install
# VM has 8 GiB of RAM: `cmp-run.sh --reserve 8 10`, as the rehearsal.  The
# install reaches Debian's archive through QEMU's user network
# (openssh-server), so the host must too.
#
# The disk has 64 GiB, not the farm's usual 32: / gets 27 % of it, and the
# script wants 16384 MiB there, MX's own minimum.  61 GiB would do; of 64
# GiB / gets 17349 MiB and /home 46905.
#
# The installer's first boot (from NVRAM, the passphrase typed blind at
# Plymouth's prompt, as in the rehearsal) runs the farm's setup:
#   - root and "tester" get one password (the bootstrap gives tester a random
#     one, whose /root/tester-password goes, and leaves root locked);
#   - GRUB_CMDLINE_LINUX_DEFAULT keeps the installer's "quiet splash" and
#     gets "console=tty0 console=ttyS0,115200n8 plymouth.enable=0" after it.
#     The kernel's console is on the serial port too, and cryptroot asks on
#     the last console=: "Caching passphrase for luks-U: ", decrypt_keyctl's
#     words, which console-boot.py answers.  plymouth.enable=0 because
#     Plymouth would ask on the screen instead, where nothing on the farm
#     looks (as kubuntu2604, tuxedo and linuxlite).  It is a word of the
#     command line only: Plymouth stays installed, in the initramfs too.
#     Its own prompt is what the rehearsal and the A100 type at;
#   - /etc/inittab gets a getty on ttyS0, which sysvinit doesn't start by
#     itself (as the farm's mx25).
# Nothing else changes: sysvinit, LightDM and Xfce, ufw, the ESP and the
# NVRAM entry stay as installed.  root's SSH key is the rehearsal's
# id_ed25519 (key only, as the bootstrap sets sshd); the host key the
# rehearsal's fresh one.  The check boot boots it alone, as vm-run-options
# says, with --snapshot, and checks it.  No package is updated here.
#
# Results, in WORK_DIR:
#   NAME.qcow2            the guest's 64 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" taken after the check boot
#   console-passphrase    the passphrase of both LUKS volumes (mode 600, no
#                         final newline)
#   uefi-vars.fd          its OVMF variable store, with the installer's entry
#                         "MX Linux" (\EFI\MX\shimx64.efi) first in BootOrder.
#                         The A100 boots through that entry, so the guest's
#                         every boot (ht1.sh's source and restored boots:
#                         GVARS) takes a copy of this store
#   vm-run-options        "--uefi --no-secure-boot --guest-vars uefi-vars.fd
#                         --disk-serials BKOMXTEST --memory 4096": Secure Boot
#                         off, as on the A100; the install disk's serial, so
#                         that any by-id name the install recorded stays right
#   root-password         the password of root and of "tester" (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root
#   install.log           mx-bootstrap-qemu.sh's output; bootstrap.log,
#                         mx-bootstrap.sh's own; install-serial.log, the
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
# Needs: what mx-bootstrap-qemu.sh does (qemu-system-x86_64 with KVM, OVMF,
# qemu-img, mkfs.ext4, sfdisk, ssh, ssh-keygen, openssl, python3).  Runs as an
# ordinary user in the kvm group.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

ISO_NAME=MX-25.4_Xfce_x64.iso
BOOT_TIMEOUT=900
USERNAME=tester
# The farm's words after the installer's GRUB_CMDLINE_LINUX_DEFAULT.
KARGS="console=tty0 console=ttyS0,115200n8 plymouth.enable=0"
# --guest-vars: the installer's NVRAM entry, as the A100 boots it.
# --disk-serials: the disk keeps the serial it was installed with (as
# kubuntu2604, peppermint, sparky and tuxedo do).
RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOMXTEST --memory 4096"

here=$(dirname "$(realpath "$0")")
REHEARSAL=$here/realworld/mx-bootstrap-qemu.sh
die() { echo "make-mx: $*" >&2; exit 1; }

# setup_script HASH: the first boot's setup, run as root by bash -s (the
# password's hash in it, never on a command line).  The farm's words go once
# into /etc/default/grub's one GRUB_CMDLINE_LINUX_DEFAULT line, which
# minstall wrote in double quotes, and the getty once into /etc/inittab (a
# second run changes nothing).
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
f=/etc/inittab
grep -q '^T0:' $f || echo 'T0:2345:respawn:/sbin/getty -L ttyS0 115200 vt100' >>$f
[ "$(grep -c '^T0:.*ttyS0' $f)" = 1 ] || { echo "not one getty on ttyS0 in $f"; exit 1; }
id "$USERNAME"; hostname
SH
}

# check_script: the check boot's checks, run as root by bash -s: first the
# rehearsal's own two, that rc has ended and that PID 1 is sysvinit (its
# lines are cut out of it).  All in one function, so that bash has read its
# whole input before anything in it could.
check_script() {
    sed -n "/^BOOT_DONE='/,/'\$/p; /^PID1='/,/'\$/p" "$REHEARSAL"
    printf 'NAME=%q KARGS=%q USERNAME=%q\n' "$name" "$KARGS" "$USERNAME"
    cat <<'SH'
fail=0
t() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }
src() { readlink -f "$(findmnt -no SOURCE "$1")"; }
tab() { for u; do echo "luks-$u UUID=$u none luks,keyscript=decrypt_keyctl,no-read-workqueue,no-write-workqueue,discard"; done; }
luks2() { for p; do cryptsetup luksDump "$p" | grep -qE '^Version:[[:space:]]+2$' || return 1; done; }
hash_of() { getent shadow "$1" | cut -d: -f2; }
entry() { efibootmgr -v | grep "^Boot$(efibootmgr | sed -n 's/^BootCurrent: //p')"; }
runs() { for p; do ps -eo comm= | grep -qx "$p" || return 1; done; }
# Each script that rcS and the runlevel start, by its own status action, as
# ht1.sh's boot state asks them: "down NAME" for one that doesn't say 0.
# rc has ended here, which ht1.sh can't tell on MX: hold its
# source-bootstate.txt against this list.
down() {
    for s in /etc/rcS.d/S* /etc/rc5.d/S*; do
        [ -x "$s" ] || continue
        n=${s##*/S??}
        timeout 20 "/etc/init.d/$n" status >/dev/null 2>&1 || echo "down $n"
    done | sort -u
}
checks() {
    t "rc has ended: tty1's getty runs, and no rc" 'bash -c "$BOOT_DONE"'
    t "PID 1 is sysvinit" 'bash -c "$PID1"'
    R=$(cryptsetup luksUUID /dev/vda3) H=$(cryptsetup luksUUID /dev/vda4)
    echo "root volume: luks-$R"; echo "home volume: luks-$H"
    runlevel; uname -r; cat /proc/cmdline; efibootmgr -v | grep -Ev '^ +(dp|data):'
    findmnt -R /; swapon --show; cat /etc/fstab /etc/crypttab; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL
    find /boot/efi -type f | sort; df -B1 / /home /boot /boot/efi
    echo "init scripts whose status isn't 0:"; down
    t "hostname $NAME" '[ "$(hostname)" = "$NAME" ]'
    t "lsb-release says MX 25.4" 'grep -qx DISTRIB_ID=MX /etc/lsb-release && grep -qx DISTRIB_RELEASE=25.4 /etc/lsb-release'
    t "the command line: the installer's words, then the farm's" 'grep -qxE "BOOT_IMAGE=/vmlinuz-[^ ]+ root=UUID=[0-9a-f-]{36} ro quiet splash $KARGS ?" /proc/cmdline'
    t "/ and /home are ext4 on the LUKS2 volumes of vda3 and vda4, /boot on vda2, the ESP on vda1" \
        '[ "$(findmnt -no FSTYPE /) $(findmnt -no FSTYPE /home)" = "ext4 ext4" ] && luks2 /dev/vda3 /dev/vda4 &&
         [ "$(src /) $(src /home)" = "$(readlink -f "/dev/mapper/luks-$R") $(readlink -f "/dev/mapper/luks-$H")" ] &&
         [ "$(src /boot) $(src /boot/efi)" = "/dev/vda2 /dev/vda1" ]'
    t "crypttab: the installer's two lines, each by decrypt_keyctl" '[ "$(cat /etc/crypttab)" = "$(tab "$R" "$H")" ]'
    t "the swap file and zram are on" '[ "$(swapon --show=NAME --noheadings | sort | paste -sd " " -)" = "/dev/zram0 /swap/swap" ]'
    t "LightDM, NetworkManager and cron run, no plymouthd" 'runs lightdm NetworkManager cron && ! runs plymouthd'
    t "the firmware booted \\EFI\\MX\\shimx64.efi" 'entry | grep -qi "EFI.MX.shimx64.efi"'
    t "rc5 starts sshd; root and $USERNAME have one password" \
        'ls /etc/rc5.d/S[0-9][0-9]ssh >/dev/null && case $(hash_of root) in "\$6\$"*) true ;; *) false ;; esac && [ "$(hash_of root)" = "$(hash_of "$USERNAME")" ]'
    t "no /root/tester-password" '[ ! -e /root/tester-password ]'
}
checks </dev/null 2>&1; exit $fail
SH
}

[[ $# -eq 4 ]] || die "usage: $0 NAME ISO TEST_IMG WORK_DIR"
name=$1
[[ $name == mx254luks ]] || die "NAME is mx254luks, not '$name'"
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
    for f in "$work"/mx/*.log "$work"/mx/*.txt "$work"/mx/*.png "$work"/mx/vars.fd "$work"/vm-run.log; do
        if [[ -f $f ]]; then cp -p "$f" "$d/"; fi
    done
    for f in disk-passphrase id_ed25519 id_ed25519.pub; do
        if [[ -f $work/mx/keys/$f ]]; then install -m 600 "$work/mx/keys/$f" "$d/$f"; fi
    done
    echo "make-mx: the failure's logs, screens and NVRAM are in $d" >&2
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
MX_GUEST=$name MX_GUEST_SETUP=$work/setup.sh DISK_DIR=$wdir ADD_SSH_KEY=$add_key \
    bash "$REHEARSAL" "$img" "$iso" - "$work/mx" "$(free_port)" \
    </dev/null >install.log 2>&1 || rc=$?
echo "The install took $(( $(date +%s) - t0 )) s (exit $rc)"
cp "$work/mx/bootstrap.log" bootstrap.log 2>/dev/null || :
cp "$work/mx/console-rescue.log" install-serial.log 2>/dev/null || :
cp "$work/mx/console-mx.log" first-boot-serial.log 2>/dev/null || :
cp "$work/mx/guest-setup.log" guest-setup.log 2>/dev/null || :
[[ $rc == 0 && $(tail -n 1 install.log) == INSTALLED ]] || {
    tail -n 20 install.log >&2
    die "the install failed (exit $rc); see install.log, bootstrap.log, install-serial.log, first-boot-serial.log and guest-setup.log"
}
mv internal.qcow2 "$DISK"
cp "$work/mx/vars.fd" uefi-vars.fd
install -m 600 "$work/mx/keys/disk-passphrase" console-passphrase
install -m 600 "$work/mx/keys/id_ed25519" id_ed25519
install -m 644 "$work/mx/keys/id_ed25519.pub" id_ed25519.pub
rm -rf "$work/mx"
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
# The prompts: the initramfs's for /'s volume, on the serial port, where
# console-boot.py answered it; none for /home's, whose passphrase is in the
# keyring by then; and none of GRUB's, whose /boot is plain.
asked() { { grep -aoE "Caching passphrase for $1" check-boot-serial.log || true; } | wc -l; }
root_vol=$(sed -n 's/^root volume: \(luks-[0-9a-f-]\{36\}\)$/\1/p' check-boot.txt)
home_vol=$(sed -n 's/^home volume: \(luks-[0-9a-f-]\{36\}\)$/\1/p' check-boot.txt)
[[ -n $root_vol && -n $home_vol ]] || die "check-boot.txt doesn't name the two volumes"
n=$(asked "$root_vol")
((n > 0)) || die "the initramfs's passphrase prompt never showed on the serial console; see $wdir/check-boot-serial.log"
((n == 1)) || echo "note: the initramfs asked $n times (see $wdir/check-boot-serial.log)"
[[ $(asked "$home_vol") == 0 ]] || die "the passphrase was asked for /home's volume too; see $wdir/check-boot-serial.log"
! grep -aqi 'enter passphrase for' check-boot-serial.log ||
    die "GRUB asked for a passphrase (/boot is plain: it should not); see $wdir/check-boot-serial.log"
echo "ok    the initramfs asked for the passphrase on the serial port, for /'s volume only"
# The getty on ttyS0 (init starts it when rc has ended).
for _ in $(seq 30); do grep -aqE "(^|[^[:alnum:]])$name login:" check-boot-serial.log && break; sleep 2; done
grep -aqE "(^|[^[:alnum:]])$name login:" check-boot-serial.log ||
    die "no login prompt on ttyS0 in the serial console; see $wdir/check-boot-serial.log"
timeout 60 "${ssh_root[@]}" 'sync; poweroff' </dev/null 2>/dev/null || :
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
