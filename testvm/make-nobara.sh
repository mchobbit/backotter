#!/usr/bin/env bash
# Build the nobara44 test guest: Nobara 44 (the Desktop ISO of 2026-12-04)
# laid out as Nobara's own installer (Calamares 3.3.14 with Nobara's
# patches) does "Erase disk" with "Encrypt system", its default: GPT, a
# 600 MiB ESP, a 2 GiB ext4 /boot (not encrypted), then LUKS2 (4096-byte
# sectors) holding the LVM VG nobara_<12 hex> with root and home (ext4),
# swap and the read-only nobara_reserve; crypttab "luks-U UUID=U none
# luks,discard,x-initrd.attach", dracut with systemd-cryptsetup, shim and
# GRUB with BLS entries (EFI/fedora), the Tessel desktop, systemd
# (docs/design/nobara.md).  It is installed as BackShot1 installs Nobara on
# the A100, by realworld/nobara-bootstrap.sh on the rescue stick, in QEMU,
# through realworld/nobara-bootstrap-qemu.sh's NOBARA_GUEST mode, onto the
# farm's virtio disk; then made a farm guest.
#
# Usage: ./make-nobara.sh [--fs ext4|btrfs] [--swap suspend|file] NAME ISO TEST_IMG WORK_DIR
#   e.g. ./make-nobara.sh nobara44 /bkoscratch/rebuild-inputs/nobara44/Nobara-44-Desktop-2026-12-04.iso \
#            /bkoscratch/rebuild-inputs/nobara44-rescue/rescue-test.img /bkoscratch/nobara-wt/nobara44
#
# --fs and --swap are nobara-bootstrap.sh's (the installer's file system and
# swap drop-downs; --swap file only with --fs btrfs), passed through to
# nobara-bootstrap-qemu.sh.  Without them (or with --fs ext4) the guest is
# the default layout above and the build runs what it ran before --fs (the
# rehearsal is told no option).  With --fs btrfs the guest has the
# installer's btrfs layout (docs/design/nobara.md, "The btrfs layout"): no
# LVM, LUKS2 holding a btrfs with the subvolumes @ (/) and @home, and the
# swap a fourth partition vda4 (--swap suspend, the default) or
# /swap/swapfile in the subvolume @swap (--swap file, g3's layout); the
# check boot checks that layout in the LVM one's place.
#
# NAME is the guest, fixed by the layout so a btrfs build never overwrites
# nobara44: nobara44 (ext4), nobara44btrfs (--fs btrfs, --swap suspend) or
# nobara44btrfsfile (--fs btrfs --swap file).  It is the guest's host name
# too.  The btrfs guests are for a by-hand HoltTest1 from an OS branch
# (docs/design/nobara.md, "The farm guest"): not in Test2.
# ISO is Nobara-44-Desktop-2026-12-04.iso (nobara-bootstrap.sh checks its
# pinned sha256).  TEST_IMG is a rescue image from "make-img.sh --test"
# (copied, never written).
# stick/add-ssh-key.sh is taken from ADD_SSH_KEY, else ../stick, else
# ~/backotter-work/stick (a rebuild's fixed copy of testvm/ has no stick/
# beside it).  The scratch (the stick's copy, the fake backup drive with the
# ISO: ~9 GiB) is in TMPDIR, the disk in WORK_DIR: 128 GiB sparse (the
# installer's plan refuses a disk under about 98 GiB), ~22 GiB written; the
# install VM has 8 GiB of RAM (so, for ext4, the swap volume is 8.8 GiB,
# root 52.4 GiB, home 9.0 GiB, nobara_reserve 105% of root, as the
# rehearsal's; for btrfs the plan line in bootstrap.log has the sizes).
#
# The installer's first boot (the passphrase typed behind Plymouth through
# QEMU's monitor, as the rehearsal types it) runs the farm's setup: root and
# "tester" one password (the bootstrap gives each a random one, whose
# /root/root-password and /root/tester-password go), the text boot
# (multi-user.target), and the kernel's console on the serial port too:
# "console=tty0 console=ttyS0,115200n8 plymouth.enable=0" goes after the
# installer's words in GRUB_CMDLINE_LINUX_DEFAULT, /etc/kernel/cmdline and
# every BLS entry's options (the last console= is where
# systemd-cryptsetup asks; plymouth.enable=0 keeps rhgb's Plymouth off it,
# in the initramfs and after), then grub2-mkconfig, as bko-holt load reruns
# it; so console-boot.py types console-passphrase at "Please enter
# passphrase for disk ..." on every later boot (vm_boot, compare.py,
# vm-update, HoltTest).  root's SSH key is the rehearsal's id_ed25519 (key
# only, as the bootstrap sets sshd); the host key the rehearsal's fresh one.
# The check boot boots it alone, as vm-run-options says, with --snapshot,
# and checks it.  No package is updated here: vm-update's Linux.dnf does
# that.
#
# Results, in WORK_DIR:
#   NAME.qcow2            the guest's 128 GiB disk (sparse), with a qcow2
#                         snapshot "fresh-install" taken after the check boot
#   console-passphrase    the LUKS passphrase (mode 600, no final newline)
#   uefi-vars.fd          its OVMF variable store, with the Fedora entry
#                         fbx64 made at the first boot
#                         (\EFI\fedora\shimx64.efi)
#   vm-run-options        "--uefi --no-secure-boot --guest-vars uefi-vars.fd
#                         --disk-serials BKONOBTEST --memory 4096" (the disk
#                         keeps the serial it was installed with, as
#                         kubuntu2604's does)
#   root-password         the password of root and of "tester" (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root
#   install.log           nobara-bootstrap-qemu.sh's output; bootstrap.log,
#                         nobara-bootstrap.sh's own; install-serial.log, the
#                         rescue stick's serial console; guest-setup.log
#   check-boot.txt, check-boot-serial.log
#
# On a failure, WORK_DIR/failed-<time>/ keeps the rest of the evidence
# (keep_evidence): the rehearsal's console, QEMU and typer logs, its
# screenshots and facts, its OVMF variables (vars.fd), the check boot's
# vm-run.log, and the keys for the disk left in WORK_DIR (internal.qcow2
# when the install failed).
#
# Needs: what nobara-bootstrap-qemu.sh does (qemu-system-x86_64 with KVM,
# OVMF, qemu-img, mkfs.xfs, sfdisk, ssh, openssl, python3).  Runs as an
# ordinary user in the kvm group.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

ISO_NAME=Nobara-44-Desktop-2026-12-04.iso
BOOT_TIMEOUT=900
USERNAME=tester
# The farm's words after the installer's command line.
KARGS="console=tty0 console=ttyS0,115200n8 plymouth.enable=0"
RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKONOBTEST --memory 4096"

here=$(dirname "$(realpath "$0")")
die() { echo "make-nobara: $*" >&2; exit 1; }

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
rm -f /root/tester-password /root/root-password
export KARGS
# kargs FILE PATTERN QUOTE: KARGS after the words of FILE's lines matching
# PATTERN (each "KEY=QWORDSQ" when QUOTE is set, else "KEY WORDS" or the
# whole line), unless they end with them already.  (A subshell: no "}"
# alone on a line inside setup_script.)
kargs() (
    Q=$3 awk -v pat="$2" '
        function add(s,  k) { k = " " ENVIRON["KARGS"]; return (substr(s, length(s) - length(k) + 1) == k) ? s : s k }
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
grep -q "^GRUB_CMDLINE_LINUX_DEFAULT='.*'\$" $f || { echo "no GRUB_CMDLINE_LINUX_DEFAULT='...' line in $f"; exit 1; }
kargs $f "^GRUB_CMDLINE_LINUX_DEFAULT='" "'"
if [ -s /etc/kernel/cmdline ]; then kargs /etc/kernel/cmdline . ""; fi
n=0
for e in /boot/loader/entries/*.conf; do
    [ -e "$e" ] || continue
    ! grep -q '^options .*\$kernelopts' "$e" || { echo "$e takes \$kernelopts from grubenv"; exit 1; }
    kargs "$e" "^options " ""
    n=$((n + 1))
done
[ $n -gt 0 ] || { echo "no BLS entry in /boot/loader/entries"; exit 1; }
grep -E '^GRUB_' $f
echo "kernel/cmdline: $(cat /etc/kernel/cmdline 2>/dev/null)"
grub2-mkconfig -o /boot/grub2/grub.cfg 2>&1 | tail -n 3
for e in /etc/default/grub /etc/kernel/cmdline /boot/loader/entries/*.conf; do
    [ -s "$e" ] || continue
    grep -qF " $KARGS" "$e" || { echo "$e hasn't the serial console"; exit 1; }
    grep -H -E '^(GRUB_CMDLINE_LINUX_DEFAULT=|options )' "$e" || cat "$e"
done
! grep -qE '^[[:space:]]*(menuentry|submenu) .*\(on /dev/' /boot/grub2/grub.cfg || { echo "grub.cfg names another system"; exit 1; }
systemctl set-default multi-user.target
echo "default: $(systemctl get-default)"
id "$USERNAME"; hostname
SH
}

# check_script: the check boot's commands, one argument to root's SSH on
# the guest (NAME its host name).  For ext4 (nobara44) they are the bytes
# they were before --fs: the LVM checks.  For --fs btrfs the layout's
# checks take their place, as the rehearsal's layout_btrfs makes them on
# its nobara boot: / and /home the subvolumes /@ and /@home of the btrfs on
# luks-<UUID> (compress=zstd:1), no LVM, the top level's subvolumes exactly
# SUBVOLS, root=UUID= and rootflags=subvol=@ on /proc/cmdline, the swap in
# use vda4 (with resume=) or /swap/swapfile in @swap (no vda4, no
# resume=), and crypttab's padded line; the rest is the same for both.
# (The heredocs' lines start with spaces: no "}" alone on a line.)
check_script() {
    # shellcheck disable=SC2016  # run in the guest
    printf '%s\n' 'exec 2>&1; fail=0
    t() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }
    s=$(systemctl is-system-running --wait); f=$(systemctl --failed --no-legend --plain)
    echo "state: $s"; echo "failed: $f"; uname -r; cat /proc/cmdline; efibootmgr -v | grep -Ev "^ +(dp|data):"
    findmnt -R /; swapon --show; grep -v "^#" /etc/fstab; grep -v "^#" /etc/crypttab; lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL'
    if [[ $FS == btrfs ]]; then
        printf '%s\n' '    btrfs subvolume list /; findmnt -no TARGET,SOURCE,FSROOT,OPTIONS -t btrfs'
    else
        printf '%s\n' '    lvs -o lv_name,lv_size,lv_attr --units b'
    fi
    # shellcheck disable=SC2016
    printf '%s\n' '    t "the boot finished, no unit failed" "[ \"\$s\" = running ] && [ -z \"\$f\" ]"
    t "hostname '"$name"'" "[ \"\$(hostname)\" = '"$name"' ]"
    t "os-release says Nobara 44" "grep -qx ID=nobara /etc/os-release && grep -qx VERSION_ID=44 /etc/os-release"
    t "multi-user.target is the default" "[ \"\$(systemctl get-default)\" = multi-user.target ]"
    t "the command line: the installer'"'"'s, then the serial console" "tr -s \" \" </proc/cmdline | sed \"s/ *\$//\" | grep -qE \"rd.luks.uuid=[0-9a-f-]{36} .* console=tty0 console=ttyS0,115200n8 plymouth.enable=0\$\""'
    if [[ $FS == btrfs ]]; then
        printf "    subvols='%s'\n" "$SUBVOLS"
        cat <<'SH'
    t "/ and /home: /@ and /@home of the btrfs on /dev/mapper/luks-<UUID> (crypt), compress=zstd:1" 'm=$(findmnt -nvo SOURCE /); [ "$(findmnt -no FSTYPE /)" = btrfs ] && [ "$(findmnt -no FSROOT /)" = /@ ] && [ "$(findmnt -nvo SOURCE /home)" = "$m" ] && [ "$(findmnt -no FSROOT /home)" = /@home ] && echo "$m" | grep -qxE "/dev/mapper/luks-[0-9a-f-]{36}" && [ "$(lsblk -dnro TYPE "$m")" = crypt ] && findmnt -no OPTIONS / | tr , "\n" | grep -qx compress=zstd:1'
    t "no LVM: no PV, no LV, no 90-nobara-lvm.conf" '[ -z "$(pvs --noheadings 2>/dev/null)" ] && [ -z "$(lvs --noheadings 2>/dev/null)" ] && [ ! -e /etc/dracut.conf.d/90-nobara-lvm.conf ]'
    t "the top level's subvolumes: $subvols" '[ "$(btrfs subvolume list / | sed "s/.* path //" | sort | tr "\n" " ")" = "$subvols " ]'
    t "/proc/cmdline: root=UUID=<the btrfs> rootflags=subvol=@" 'tr " " "\n" </proc/cmdline | grep -qx "root=UUID=$(findmnt -no UUID /)" && tr " " "\n" </proc/cmdline | grep -qx rootflags=subvol=@'
SH
        if [[ $SWAP == file ]]; then
            cat <<'SH'
    t "the swap in use: /swap/swapfile (mode 600, chattr C) on /swap, /@swap of the same btrfs; no vda4, no resume=" '[ "$(findmnt -no FSROOT /swap)" = /@swap ] && [ "$(findmnt -nvo SOURCE /swap)" = "$(findmnt -nvo SOURCE /)" ] && [ "$(stat -c %a /swap/swapfile)" = 600 ] && lsattr /swap/swapfile | cut -d" " -f1 | grep -q C && swapon --show=NAME --noheadings --raw | grep -qx /swap/swapfile && [ ! -e /dev/vda4 ] && ! grep -q "resume=" /proc/cmdline'
SH
        else
            cat <<'SH'
    t "the swap in use: vda4, labelled swap, resume= names it" '[ "$(blkid -s LABEL -o value /dev/vda4)" = swap ] && swapon --show=NAME --noheadings --raw | xargs -r -n1 readlink -f | grep -qxF "$(readlink -f /dev/vda4)" && tr " " "\n" </proc/cmdline | grep -qx "resume=UUID=$(blkid -s UUID -o value /dev/vda4)"'
SH
        fi
        cat <<'SH'
    t "crypttab: the installer's padded line, its only one" '[ "$(grep -cv "^#" /etc/crypttab)" = 1 ] && grep -v "^#" /etc/crypttab | grep -qxE "luks-([0-9a-f-]{36}) +UUID=\1 +none +luks,discard,x-initrd.attach"'
SH
    else
        # shellcheck disable=SC2016
        printf '%s\n' '    t "/ is ext4 nobara_root on LVM on /dev/mapper/luks-<UUID>, /home nobara_home" "[ \"\$(findmnt -no FSTYPE /)\" = ext4 ] && [ \"\$(blkid -s LABEL -o value \"\$(findmnt -no SOURCE /)\")\" = nobara_root ] && [ \"\$(blkid -s LABEL -o value \"\$(findmnt -no SOURCE /home)\")\" = nobara_home ] && lsblk -snrpo NAME,TYPE \"\$(findmnt -no SOURCE /)\" | grep -qE \"^/dev/mapper/luks-[0-9a-f-]{36} crypt\$\""
    t "the swap is the VG'"'"'s swap volume" "vg=\$(lvs --noheadings -o vg_name \"\$(findmnt -no SOURCE /)\" | tr -d \" \"); swapon --show=NAME --noheadings --raw | xargs -r -n1 readlink -f | grep -qxF \"\$(readlink -f /dev/\$vg/swap)\""
    t "crypttab: the installer'"'"'s line" "grep -v \"^#\" /etc/crypttab | grep -qxE \"luks-([0-9a-f-]{36}) UUID=\\1 none luks,discard,x-initrd.attach\""'
    fi
    # shellcheck disable=SC2016
    printf '%s' '    t "the firmware booted \\EFI\\fedora\\shimx64.efi" "efibootmgr -v | grep -E \"^Boot\$(efibootmgr | sed -n \"s/^BootCurrent: //p\")\" | grep -qi EFI.fedora.shimx64.efi"
    t "sshd is enabled; root and tester have one password" "systemctl is-enabled -q sshd.service && r=\$(getent shadow root | cut -d: -f2) && case \$r in [\$]6[\$]*) true ;; *) false ;; esac && [ \"\$r\" = \"\$(getent shadow tester | cut -d: -f2)\" ]"
    t "no /root/tester-password or /root/root-password" "[ ! -e /root/tester-password ] && [ ! -e /root/root-password ]"
    exit $fail'
}

USAGE="usage: $0 [--fs ext4|btrfs] [--swap suspend|file] NAME ISO TEST_IMG WORK_DIR"
# The layout options, as nobara-bootstrap-qemu.sh takes them (and refuses
# them); LAYOUT_ARGS, what it is told: nothing for ext4 (its command line
# as before --fs), "--fs btrfs --swap SWAP" for btrfs.  SUBVOLS: the btrfs
# top level's subvolumes (mount.conf's btrfsSubvolumes, as the rehearsal's).
FS=ext4 SWAP=suspend
while [[ $# -gt 0 && $1 == --* ]]; do
    case $1 in
    --fs) [[ $# -ge 2 ]] || die "$USAGE"; FS=$2; shift 2 ;;
    --swap) [[ $# -ge 2 ]] || die "$USAGE"; SWAP=$2; shift 2 ;;
    *) die "$USAGE" ;;
    esac
done
[[ $FS == ext4 || $FS == btrfs ]] || die "--fs takes ext4 or btrfs, not \"$FS\""
[[ $SWAP == suspend || $SWAP == file ]] || die "--swap takes suspend or file, not \"$SWAP\""
[[ $FS == btrfs || $SWAP == suspend ]] || die "--swap $SWAP is for --fs btrfs"
LAYOUT_ARGS=() SUBVOLS="" want=nobara44
if [[ $FS == btrfs ]]; then
    LAYOUT_ARGS=(--fs btrfs --swap "$SWAP")
    SUBVOLS="@ @home" want=nobara44btrfs
    [[ $SWAP != file ]] || SUBVOLS="@ @home @swap" want=nobara44btrfsfile
fi
[[ $# -eq 4 ]] || die "$USAGE"
name=$1
if [[ $FS == btrfs ]]; then
    [[ $name == "$want" ]] || die "NAME is $want for --fs btrfs --swap $SWAP, not '$name'"
else
    [[ $name == "$want" ]] || die "NAME is $want, not '$name'"
fi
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

# In TMPDIR by name: macOS's mktemp -d alone ignores it (the unit tests run there).
work=$(mktemp -d "${TMPDIR:-/tmp}/make-nobara.XXXXXX")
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
    for f in "$work"/nq/*.log "$work"/nq/*.txt "$work"/nq/*.png "$work"/nq/vars.fd "$work"/vm-run.log; do
        if [[ -f $f ]]; then cp -p "$f" "$d/"; fi
    done
    for f in disk-passphrase id_ed25519 id_ed25519.pub; do
        if [[ -f $work/nq/keys/$f ]]; then install -m 600 "$work/nq/keys/$f" "$d/$f"; fi
    done
    echo "make-nobara: the failure's logs, screens and NVRAM are in $d" >&2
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
NOBARA_GUEST=$name NOBARA_GUEST_SETUP=$work/setup.sh DISK_DIR=$wdir ADD_SSH_KEY=$add_key \
    bash "$here/realworld/nobara-bootstrap-qemu.sh" ${LAYOUT_ARGS[@]+"${LAYOUT_ARGS[@]}"} "$img" "$iso" "$work/nq" "$(free_port)" \
    </dev/null >install.log 2>&1 || rc=$?
echo "The install took $(( $(date +%s) - t0 )) s (exit $rc)"
cp "$work/nq/bootstrap.log" bootstrap.log 2>/dev/null || :
cp "$work/nq/console-rescue.log" install-serial.log 2>/dev/null || :
cp "$work/nq/guest-setup.log" guest-setup.log 2>/dev/null || :
[[ $rc == 0 && $(tail -n 1 install.log) == INSTALLED ]] || {
    tail -n 20 install.log >&2
    die "the install failed (exit $rc); see install.log, bootstrap.log, install-serial.log and guest-setup.log"
}
mv internal.qcow2 "$DISK"
cp "$work/nq/vars.fd" uefi-vars.fd
install -m 600 "$work/nq/keys/disk-passphrase" console-passphrase
install -m 600 "$work/nq/keys/id_ed25519" id_ed25519
install -m 644 "$work/nq/keys/id_ed25519.pub" id_ed25519.pub
rm -rf "$work/nq"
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
timeout 600 "${ssh_root[@]}" "$(check_script)" </dev/null >check-boot.txt || { cat check-boot.txt >&2; die "the check boot isn't right; see check-boot.txt"; }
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
