#!/usr/bin/env bash
# Build the linuxlite82 HoltTest guest: Linux Lite 8.2 (linux-lite-8.2-64bit.iso,
# Ubuntu 26.04 underneath, Xfce, LightDM, systemd) laid out as its Calamares
# 3.3.14 does "Erase disk" with "Encrypt system": GPT, p1 the 512 MiB ESP at
# /boot/efi, p2 LUKS1 holding ext4 rootfs at / (with /boot in it), p3 LUKS1
# holding the swap, both in crypttab ("luks-U UUID=U none luks"),
# initramfs-tools' cryptroot asking for both (the swap as RESUME's resume
# device: its line is in the initrd's cryptroot/crypttab), GRUB with
# GRUB_ENABLE_CRYPTODISK=y asking first, Ubuntu's GRUB at the fallback
# EFI/BOOT/BOOTX64.EFI and no NVRAM entry (docs/design/linuxlite.md).  It is
# the one layout whose restore bko-holt's CRYPT_SWAPS_VIEW step changes
# (holt/src/load/commands.rs; linuxlite.md, "The first restore's swap"), so
# ht1.sh can compare an older bko-holt's restore with this one's (fsmeta,
# judge).  It is installed as BackShot1 installs Linux Lite on g3, by
# realworld/linuxlite-bootstrap.sh on the rescue stick, in QEMU, through
# realworld/linuxlite-bootstrap-qemu.sh's LINUXLITE_GUEST mode, onto the
# rehearsal's NVMe disk (serial BKOLLTEST); then made a local guest, not
# published and not registered.
#
# Usage: ./make-linuxlite.sh NAME ISO TEST_IMG WORK_DIR
#   e.g. ./make-linuxlite.sh linuxlite82 /bkoscratch/linuxlite-wt/inputs/linux-lite-8.2-64bit.iso \
#            ~/backotter-work/images/linux/test/<rescue test img> /bkoscratch/linuxlite-wt/vms/linuxlite82
#
# NAME is the guest, linuxlite82 (one release: 8.2).  ISO is
# linux-lite-8.2-64bit.iso (linuxlite-bootstrap.sh checks its pinned
# sha256).  TEST_IMG is a rescue image from "make-img.sh --test" (copied,
# never written).  stick/add-ssh-key.sh is taken from ADD_SSH_KEY, else
# ../stick, else ~/backotter-work/stick.  The scratch (the stick's copy, the
# fake backup drive with the 2.4 GiB ISO) is in TMPDIR, the disk in
# WORK_DIR; the install VM has 8 GiB of RAM (the swap is sized from it, as
# Calamares sizes it).  The install downloads nothing.
#
# The installer's first boot (the disk alone: GRUB's prompt on the serial
# console, typed there by console-boot.py, then cryptroot's two behind
# Plymouth, typed blind on the keyboard, as the rehearsal types them) runs
# the farm's setup, one change: GRUB_CMDLINE_LINUX_DEFAULT keeps the
# installer's words (quiet cryptdevice= root= splash resume=, in their
# quotes) and gets "console=tty0 console=ttyS0,115200n8 plymouth.enable=0"
# after them, and update-grub writes /boot/grub/grub.cfg anew (the last
# console= is where cryptroot asks; plymouth.enable=0 turns off the image's
# Plymouth, so that it asks there), so that console-boot.py types
# console-passphrase at all three prompts of every later boot (GRUB's "Enter
# passphrase for hd0,gpt2", then "Please unlock disk luks-<root>:" and
# "...luks-<swap>:"; ht1.sh, vm-mount and load take console-passphrase as
# they do for peppermint).  So HoltTest never sees the Plymouth prompts:
# g3's BackShot1 run typed those.  Nothing else changes: crypttab, fstab,
# the initramfs, the ESP, the users (root locked, tester's random password
# in /root/tester-password, as the bootstrap leaves them: ht1.sh logs in as
# root by key only) and the graphical target (LightDM, with the image's own
# failed user@<lightdm's UID>.service on every boot, the source's and the
# restored disk's alike) stay the installer's.  root's SSH key is the
# rehearsal's id_ed25519 (key only, as the bootstrap sets sshd); the host key
# the rehearsal's fresh one.  The check boot boots it alone, as
# vm-run-options says, with --snapshot, through console-boot.py, and checks
# it.  No package is updated here.
#
# Results, in WORK_DIR:
#   NAME.qcow2            the guest's 40 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" taken after the check boot
#   console-passphrase    the LUKS passphrase all three prompts ask for (mode
#                         600, no final newline)
#   vm-run-options        "--uefi --no-secure-boot --disk-bus nvme
#                         --disk-serials BKOLLTEST --memory 4096": Secure Boot
#                         off, as on g3 (the kernel is unsigned); the
#                         install's NVMe disk and serial (ht1.sh's SBUS nvme,
#                         as easyos and deepin25); a fresh variable store at
#                         each boot, as the installer made no NVRAM entry (the
#                         firmware's own entry for the disk finds
#                         EFI/BOOT/BOOTX64.EFI, as on g3), so no uefi-vars.fd
#                         (ht1.sh would boot every source and restored boot on
#                         a copy of one that is there)
#   id_ed25519, .pub      SSH key that logs in as root
#   install.log           linuxlite-bootstrap-qemu.sh's output; bootstrap.log,
#                         linuxlite-bootstrap.sh's own; install-serial.log, the
#                         rescue stick's serial console; first-boot-serial.log,
#                         the installed disk's first boot; guest-setup.log
#   check-boot.txt, check-boot-serial.log
#
# On a failure, WORK_DIR/failed-<time>/ keeps the rest of the evidence
# (keep_evidence): the rehearsal's console, QEMU and typer logs, its
# screenshots and facts, the check boot's vm-run.log, and the keys for the
# disk left in WORK_DIR (internal.qcow2 when the install failed).
#
# Run it under `cmp-run.sh --reserve 8 12` (docs/design/linuxlite.md,
# "HoltTest guest").  Needs: what linuxlite-bootstrap-qemu.sh does
# (qemu-system-x86_64 with KVM, OVMF, qemu-img, mkfs.xfs, sfdisk, ssh,
# ssh-keygen, openssl, python3).  Runs as an ordinary user in the kvm group.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

ISO_NAME=linux-lite-8.2-64bit.iso
BOOT_TIMEOUT=900
# The farm's words after the installer's GRUB_CMDLINE_LINUX_DEFAULT.
KARGS="console=tty0 console=ttyS0,115200n8 plymouth.enable=0"
# --disk-bus nvme --disk-serials: the disk keeps the bus and serial it was
# installed with.  No --guest-vars: the install made no NVRAM entry.
RUN_OPTIONS="--uefi --no-secure-boot --disk-bus nvme --disk-serials BKOLLTEST --memory 4096"

here=$(dirname "$(realpath "$0")")
die() { echo "make-linuxlite: $*" >&2; exit 1; }

# setup_script: the first boot's setup, run as root by bash -s.  GRUB's
# words go into /etc/default/grub's one GRUB_CMDLINE_LINUX_DEFAULT line (in
# Linux Lite's single quotes, as the grubcfg module wrote it, or double
# ones), once (a second run changes nothing), and must be what grub-mkconfig
# reads after /etc/default/grub.d too.  The file is rewritten in place (cat
# >: its inode, mode and owner kept).
setup_script() {
    printf 'KARGS=%q\n' "$KARGS"
    cat <<'SH'
set -euo pipefail
f=/etc/default/grub
[ "$(grep -c '^GRUB_CMDLINE_LINUX_DEFAULT=' $f)" = 1 ] || { echo "not one GRUB_CMDLINE_LINUX_DEFAULT line in $f"; exit 1; }
val=$(sed -n 's/^GRUB_CMDLINE_LINUX_DEFAULT=//p' $f)
q=${val:0:1}
case $q in "'"|'"') ;; *) echo "GRUB_CMDLINE_LINUX_DEFAULT isn't quoted in $f: $val"; exit 1 ;; esac
[ ${#val} -ge 2 ] && [ "${val: -1}" = "$q" ] || { echo "GRUB_CMDLINE_LINUX_DEFAULT isn't one quoted word in $f: $val"; exit 1; }
cur=${val:1:${#val}-2}
case $cur in *"$q"*|*'\'*|*'$'*|*'`'*) echo "GRUB_CMDLINE_LINUX_DEFAULT is more than plain words in $f: $val"; exit 1 ;; esac
[ -n "$cur" ] || { echo "GRUB_CMDLINE_LINUX_DEFAULT is empty in $f"; exit 1; }
case " $cur " in
    *" $KARGS "*) ;;
    *) new="GRUB_CMDLINE_LINUX_DEFAULT=$q$cur $KARGS$q"
       out=$(NEW=$new awk '/^GRUB_CMDLINE_LINUX_DEFAULT=/ { print ENVIRON["NEW"]; next } { print }' $f)
       printf '%s\n' "$out" >$f ;;
esac
eff=$(bash -c '. "$1"; for g in "$1".d/*.cfg; do if [ -e "$g" ]; then . "$g"; fi; done; printf %s "$GRUB_CMDLINE_LINUX_DEFAULT"' sh $f)
case " $eff " in
    *" $KARGS "*) ;;
    *) echo "GRUB_CMDLINE_LINUX_DEFAULT is \"$eff\" after $f.d"; exit 1 ;;
esac
grep -hE '^GRUB_' $f $f.d/*.cfg 2>/dev/null || :
update-grub 2>&1 | tail -n 3
grep -q -- "$KARGS" /boot/grub/grub.cfg || { echo "grub.cfg hasn't the serial console"; exit 1; }
grep -qE '^[[:space:]]*cryptomount -u ' /boot/grub/grub.cfg || { echo "grub.cfg has no cryptomount -u line"; exit 1; }
! grep -qE '^[[:space:]]*(menuentry|submenu) .*\(on /dev/' /boot/grub/grub.cfg || { echo "grub.cfg names another system"; exit 1; }
echo "default: $(systemctl get-default)"
hostname
SH
}

# check_script: the check boot's checks, run as root by bash -s; "ok" or
# "FAIL" lines, exit 1 on any FAIL.  Each check is "t NAME CMD", CMD eval'd.
check_script() {
    cat <<'SH'
exec 2>&1
fail=0
t() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }
s=$(systemctl is-system-running --wait)
f=$(systemctl --failed --no-legend --plain | awk '{ print $1 }')
lu=$(id -u lightdm 2>/dev/null || echo none)
other=$(printf '%s\n' "$f" | grep -vx "user@$lu.service" | grep . || true)
r=/dev/nvme0n1p2 w=/dev/nvme0n1p3
ru=$(cryptsetup luksUUID $r) su=$(cryptsetup luksUUID $w)
echo "state: $s"; echo "failed: $f"; uname -r; cat /proc/cmdline; systemctl get-default
efibootmgr -v | grep -Ev '^ +(dp|data):'
findmnt -R /; swapon --show; cat /etc/fstab /etc/crypttab
lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL
find /boot/efi -type f | sort; df -B1 / /boot/efi
i=/boot/initrd.img-$(uname -r) d=$(mktemp -d)
unmkinitramfs "$i" "$d" && ct=$(find "$d" -path '*/cryptroot/crypttab' -exec cat {} +); rm -rf "$d"
echo "initrd cryptroot/crypttab:"; printf '%s\n' "${ct:-}"
t "the boot finished; no unit failed but the image's own user@$lu.service" '{ [ "$s" = running ] || [ "$s" = degraded ]; } && [ -z "$other" ]'
t "hostname linuxlite82" '[ "$(hostname)" = linuxlite82 ]'
t "os-release says Linux Lite 8.2 on Ubuntu 26.04" 'grep -qx "PRETTY_NAME=\"Linux Lite 8.2\"" /usr/lib/os-release && grep -qx "VERSION_ID=\"26.04\"" /usr/lib/os-release'
t "graphical.target is the default, as installed" '[ "$(systemctl get-default)" = graphical.target ]'
t "the command line: the installer's words, then the serial console" 'grep -qE "(^| )quiet cryptdevice=UUID=$ru:luks-$ru root=/dev/mapper/luks-$ru splash resume=/dev/mapper/luks-$su console=tty0 console=ttyS0,115200n8 plymouth.enable=0( |\$)" /proc/cmdline'
t "/ is ext4 on luks-<UUID> over nvme0n1p2 (LUKS1), /boot in it; /boot/efi nvme0n1p1" '[ "$(findmnt -no SOURCE /)" = "/dev/mapper/luks-$ru" ] && [ "$(findmnt -no FSTYPE /)" = ext4 ] && cryptsetup status "luks-$ru" | grep -qE "device: +$r\$" && cryptsetup luksDump $r | grep -qE "^Version:\s*1\$" && [ "$(findmnt -no SOURCE /boot)" = "" ] && [ "$(findmnt -no SOURCE /boot/efi)" = /dev/nvme0n1p1 ]'
t "the swap: luks-<UUID> over nvme0n1p3 (LUKS1), in use" 'cryptsetup status "luks-$su" | grep -qE "device: +$w\$" && cryptsetup luksDump $w | grep -qE "^Version:\s*1\$" && swapon --show=NAME --noheadings --raw | xargs -r -n1 readlink -f | grep -qx "$(readlink -f /dev/mapper/luks-$su)"'
t "crypttab: the installer's two lines, / and the swap" '[ "$(grep -cv "^#" /etc/crypttab)" = 2 ] && grep -qE "^luks-$ru +UUID=$ru +none luks\$" /etc/crypttab && grep -qE "^luks-$su +UUID=$su +none luks\$" /etc/crypttab'
t "the initrd's cryptroot/crypttab has / and the swap (the layout CRYPT_SWAPS_VIEW keeps)" 'grep -qE "^luks-$ru " <<<"${ct:-}" && grep -qE "^luks-$su " <<<"${ct:-}"'
t "the ESP: EFI/BOOT/BOOTX64.EFI is EFI/Linux_Lite's GRUB; no Linux_Lite NVRAM entry" 'e=/boot/efi/EFI; f=$(find $e -maxdepth 2 -iname bootx64.efi | head -n 1) && [ -n "$f" ] && cmp -s $e/Linux_Lite/grubx64.efi "$f" && ! efibootmgr | grep -qi Linux_Lite'
t "sshd lets root in by key only; ssh.socket enabled" 'sshd -T | grep -qixE "permitrootlogin (prohibit-password|without-password)" && systemctl is-enabled -q ssh.socket'
t "the installer's users: tester, its password in /root/tester-password (600)" 'id tester >/dev/null && [ "$(stat -c %a /root/tester-password)" = 600 ]'
exit $fail
SH
}

[[ $# -eq 4 ]] || die "usage: $0 NAME ISO TEST_IMG WORK_DIR"
name=$1
[[ $name == linuxlite82 ]] || die "NAME is linuxlite82, not '$name'"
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
[[ -e uefi-vars.fd ]] && die "$4/uefi-vars.fd is there: ht1.sh would boot on it; move it away"

work=$(mktemp -d)
qemu_pid=""
# keep_evidence: a failure's state into WORK_DIR/failed-<time>/ (the farm's
# failures go to /bkoscratch, CLAUDE.md), before the work dir goes: the
# rehearsal's logs, facts, screens and typer logs, the check boot's
# vm-run.log, and the keys (the passphrase and SSH key, mode 600, for the
# disk left in WORK_DIR); never the stick's copy, the fake mybig512 with the
# ISO, the sockets or the setup script.
keep_evidence() {
    local d f
    d=$wdir/failed-$(date +%Y%m%dT%H%M%S)
    mkdir -p "$d"
    for f in "$work"/tq/*.log "$work"/tq/*.txt "$work"/tq/*.png "$work"/vm-run.log; do
        if [[ -f $f ]]; then cp -p "$f" "$d/"; fi
    done
    for f in disk-passphrase id_ed25519 id_ed25519.pub; do
        if [[ -f $work/tq/keys/$f ]]; then install -m 600 "$work/tq/keys/$f" "$d/$f"; fi
    done
    echo "make-linuxlite: the failure's logs and screens are in $d" >&2
}
cleanup() {
    local rc=$?
    [[ -n $qemu_pid ]] && kill "$qemu_pid" 2>/dev/null
    if ((rc != 0)); then keep_evidence || :; fi
    chmod -R u+w "$work"; rm -rf "$work"
}
trap cleanup EXIT

free_port() { python3 -c 'import socket; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", 0)); s.listen(); print(s.getsockname()[1])'; }

setup_script >"$work/setup.sh"

# --- Install, and the first boot's setup ---------------------------------------------
echo "Installing through the rescue stick; its output goes to $wdir/install.log"
t0=$(date +%s)
rc=0
LINUXLITE_GUEST=$name LINUXLITE_GUEST_SETUP=$work/setup.sh DISK_DIR=$wdir ADD_SSH_KEY=$add_key \
    bash "$here/realworld/linuxlite-bootstrap-qemu.sh" "$img" "$iso" "$work/tq" "$(free_port)" \
    </dev/null >install.log 2>&1 || rc=$?
echo "The install took $(( $(date +%s) - t0 )) s (exit $rc)"
cp "$work/tq/bootstrap.log" bootstrap.log 2>/dev/null || :
cp "$work/tq/console-rescue.log" install-serial.log 2>/dev/null || :
cp "$work/tq/console-linuxlite.log" first-boot-serial.log 2>/dev/null || :
cp "$work/tq/guest-setup.log" guest-setup.log 2>/dev/null || :
[[ $rc == 0 && $(tail -n 1 install.log) == INSTALLED ]] || {
    tail -n 20 install.log >&2
    die "the install failed (exit $rc); see install.log, bootstrap.log, install-serial.log, first-boot-serial.log and guest-setup.log"
}
mv internal.qcow2 "$DISK"
install -m 600 "$work/tq/keys/disk-passphrase" console-passphrase
install -m 600 "$work/tq/keys/id_ed25519" id_ed25519
install -m 644 "$work/tq/keys/id_ed25519.pub" id_ed25519.pub
rm -rf "$work/tq"
echo "$RUN_OPTIONS" >vm-run-options

# --- The check boot -----------------------------------------------------------------
# vm-run in the background on a free SSH port, its serial console through
# console-boot.py (all three prompts), until root answers on SSH (else die).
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
grep -aqi 'enter passphrase for hd0,gpt2' check-boot-serial.log ||
    die "GRUB's passphrase prompt never showed on the serial console; see $wdir/check-boot-serial.log"
# cryptroot's two prompts, the root's and the swap's, by name.
n=$({ grep -aoiE 'please unlock disk luks-[0-9a-f-]{36}' check-boot-serial.log || true; } | tr '[:upper:]' '[:lower:]' | sort -u | wc -l)
[[ $n -eq 2 ]] ||
    die "cryptroot asked for $n volume(s) on the serial console, not 2 (the root and the swap); see $wdir/check-boot-serial.log"
check_script >"$work/check.sh"
timeout 600 "${ssh_root[@]}" 'bash -s' <"$work/check.sh" >check-boot.txt ||
    { cat check-boot.txt >&2; die "the check boot isn't right; see check-boot.txt"; }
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
# HoltTest's D (docs/design/tuxedo.md's rule): U, the GiB used in / (with /boot).
used=$(awk '$NF == "/" { print $3 }' check-boot.txt | head -n 1)
if [[ $used =~ ^[0-9]+$ ]]; then
    awk -v u="$used" 'BEGIN { g = u / 1073741824; d = 1.10 * 1.3 * g + 0.25; printf "Used in /: %.1f GiB; HoltTest D = ceil(1.10 x 1.3 x U + 0.25) = %d\n", g, (d == int(d)) ? d : int(d) + 1 }'
fi
echo "Done: $wdir/$DISK ($(du -h "$DISK" | cut -f1) on disk), snapshot \"fresh-install\""
