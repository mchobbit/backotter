#!/usr/bin/env bash
# Build the nitrux7 test guest: Nitrux 7.0.0 (OpenRC, Hyprland, NX
# Overlayroot; docs/design/nitrux.md) as its Calamares 3.4.2 lays out "Erase
# disk" with "Encrypt system" on a 40 GiB NVMe disk (serial BKONXTEST): GPT,
# p1 the ESP (100 MiB, vfat, no label), p2 NX_ROOT (LUKS2 -> XFS, /, holding
# /boot), p3 NX_HOME and p4 NX_VAR_LIB (LUKS2 -> f2fs, /home and /var/lib),
# p5 SWAP (LUKS2); every container with two argon2id key slots (the
# passphrase and /crypto_keyfile.bin, 1 GiB of memory each); plain GRUB in
# \EFI\Nitrux\ with grub-install's NVRAM entry "Nitrux" and no EFI/BOOT
# fallback; GRUB asks for the passphrase (at every boot, on OVMF's console,
# which QEMU's serial carries), the initramfs and OpenRC's dmcrypt open the
# rest with the key file.  It is installed as BackShot1 installs Nitrux, by
# realworld/nitrux-bootstrap.sh on the rescue stick, in QEMU, through
# realworld/nitrux-bootstrap-qemu.sh, which also checks the install, its
# first boot, BackShot1's bs1-adopt (twice) and a drive-less boot, and
# prints PASS: the disk as that last boot left it is the guest, as deepin25's
# (make-deepin.sh), so it is the system BackShot1 backs up on the testbed.
# Nothing else in the guest is changed: no text boot (the kernel line has no
# serial console: the serial log shows OVMF and GRUB only), no root password
# (root logs in by the key), Nitrux's own overlay / (a tmpfs upper, gone at
# every boot).  HoltTest1 (ht1.sh) needs nothing more of the guest: what it
# puts in the guest (bko-holt in /root, a passphrase in /run) is for that
# boot only, and lands in the tmpfs, which is what it wants.
#
# Usage: ./make-nitrux.sh NAME ISO TEST_IMG OUT_DIR
#   e.g. ./make-nitrux.sh nitrux7 /bkoscratch/nitrux-wt/inputs/nitrux-contemporary-cachy-mesa-5dbf2755-amd64.iso \
#            /bkoscratch/nitrux-wt/inputs/rescue-test.img /bkoscratch/nitrux-wt/vms/nitrux7
#
# NAME is the guest (nitrux7, or another plain name that begins with
# nitrux).  ISO is nitrux-contemporary-cachy-mesa-5dbf2755-amd64.iso
# (nitrux-bootstrap.sh checks its pinned size and SHA-512).  TEST_IMG is a
# rescue image from "make-img.sh --test" (copied, never written; rehearsal 7
# used /bkoscratch/rebuild-inputs/nitrux-rescue/rescue-test.img on czerny).
# Give both as absolute paths.  stick/add-ssh-key.sh is taken from
# ADD_SSH_KEY, else ../stick, else ~/backotter-work/stick.  The scratch (the
# stick's copy, the fake mybig512 holding a copy of the 2.8 GB ISO) is in
# TMPDIR, the install's NVMe disk in OUT_DIR (some 9 GiB of its 40 GiB: the
# LUKS volumes' data doesn't compress); the install VM has 8 GiB of RAM, as
# the rehearsal's (its swap size and EXPECT_LAYOUT come from that).  The
# install reaches Debian's snapshot archive (openssh-server's debs) through
# QEMU's user network, so the host must too.  Some 25 minutes.
#
# After the rehearsal's PASS, the check boot: the guest booted as ht1.sh
# boots it (vm-run-options below, --snapshot: nothing written), the
# passphrase typed at GRUB by console-boot.py from console-passphrase (as
# ht1.sh's vm_up does for a console-passphrase guest); it must answer on SSH
# within BOOT_TIMEOUT s with root's key, GRUB having asked once; then it
# checks what ht1.sh reads of the guest (check-boot.txt): efivarfs mounted by
# OpenRC at boot (a note if not: ht1.sh's NVBOOT runs efibootmgr without
# mounting it, so its entry check would compare nothing), the
# booted entry Nitrux's HD() one (the source's and the restored disk's
# NVRAM boot, ht1.sh's GVARS), OpenRC, the overlay / over NX_ROOT, the f2fs
# /home and /var/lib, the ESP, swap, every crypttab volume open, scp, and
# the tools ht1.sh's checks run; it records root's login shell (ht1.sh's
# snippets run under it) and compare/boot-state.sh's view of the services
# (check-bootstate.txt).  Then lsattr.txt: `lsattr -R -a` of /home and
# /var/lib (f2fs, mounted with zstd compression but no compress_extension,
# so only a file or directory flagged +c is compressed) and of
# /media/root-ro (the XFS root), every entry with a flag other than e
# (extents), and a summary per tree: entries, flagged entries, entries with
# c.  bko-holt's restore can't set +c again on an f2fs file that has data
# (docs/design/nitrux.md, "Restore output"): a c there is a difference
# HoltTest's fsmeta comparison will show (it records inode flags), and a
# warning of the archiver's.
#
# Results, in OUT_DIR:
#   NAME.qcow2            the guest's 40 GiB NVMe disk (sparse), with a qcow2
#                         snapshot "fresh-install" taken after the check boot
#   console-passphrase    the LUKS passphrase GRUB asks for (24 lower-case
#                         letters and digits, mode 600, no final newline):
#                         ht1.sh and vm-mount type or pass it (--key)
#   uefi-vars.fd          the rehearsal's OVMF variable store, with
#                         grub-install's entry "Nitrux" for
#                         \EFI\Nitrux\grubx64.efi: the only way the disk
#                         boots (no EFI/BOOT fallback), as on the testbed
#   vm-run-options        "--uefi --no-secure-boot --guest-vars uefi-vars.fd
#                         --disk-bus nvme --disk-serials BKONXTEST --memory
#                         4096": Secure Boot off (Nitrux's GRUB is unsigned;
#                         ht1.sh boots a guest's own store only with
#                         --no-secure-boot), the install's NVMe disk and
#                         serial, 4 GiB (GRUB's argon2id takes 1 GiB)
#   id_ed25519, .pub      SSH key that logs in as root (and the stick's
#                         backotter user)
#   ssh_host_ed25519_key.pub  the guest's fixed host key
#   install.log           nitrux-bootstrap-qemu.sh's output; bootstrap.log,
#                         nitrux-bootstrap.sh's own; console-*.log, the boots'
#                         serial consoles; *-facts*.txt, unverified.txt,
#                         adopt*.log, luks-record*.txt, grub.cfg: the
#                         rehearsal's records
#   check-boot.txt, check-boot-serial.log, check-bootstate.txt, lsattr.txt
#
# On a failure, OUT_DIR/failed-<time>/ keeps the rehearsal's logs, facts and
# screens; its NVMe disk stays in OUT_DIR (internal.qcow2) and must be moved
# away before another build.
#
# Needs: what nitrux-bootstrap-qemu.sh does (qemu-system-x86_64 with KVM
# and -cpu host offering AVX2: Nitrux's kernel is x86-64-v3; OVMF with
# OVMF_CODE_4M.secboot.fd and OVMF_CODE_4M.fd; qemu-img, mkfs.xfs, sfdisk,
# ssh, ssh-keygen, openssl, python3), and virt-fw-vars (optional: reads
# uefi-vars.fd's entries back).  Runs as an ordinary user in the kvm group.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

ISO_NAME=nitrux-contemporary-cachy-mesa-5dbf2755-amd64.iso
SERIAL=BKONXTEST
RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-bus nvme --disk-serials $SERIAL --memory 4096"
# GRUB derives the argon2id key on one core (rehearsal 7: SSH at 141 and
# 146 s); the rehearsal allows 1500 s.
BOOT_TIMEOUT=1500
# The commands ht1.sh's checks run in the guest (HEALTH, BOOTSTATE, LVMID,
# KEYFILES, NVBOOT): each must be there, or its check doesn't run.
HT1_TOOLS="awk cat cryptsetup efibootmgr find findmnt grep mountpoint rc-status rm sed sort"
# What bko-holt dump and load read with, besides: a missing one is noted,
# not a failure (dump says what it couldn't read).
HOLT_TOOLS="blkid blockdev dmsetup losetup lsblk mount udevadm umount xfs_info dump.f2fs"

here=$(dirname "$(realpath "$0")")
die() { echo "make-nitrux: $*" >&2; exit 1; }

[[ $# -eq 4 ]] || die "usage: $0 NAME ISO TEST_IMG OUT_DIR"
name=$1
[[ $name =~ ^nitrux[a-z0-9._-]*$ ]] || die "NAME is a plain name that begins with nitrux (nitrux7), not '$name'"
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
for t in qemu-system-x86_64 qemu-img mkfs.xfs sfdisk openssl python3 ssh scp ssh-keygen; do
    command -v $t >/dev/null || die "needs $t"
done
grep -qw avx2 /proc/cpuinfo || die "this host's CPU has no AVX2: Nitrux's x86-64-v3 kernel won't boot under -cpu host"
DISK=$name.qcow2
mkdir -p "$4"
cd "$4"
wdir=$(pwd)
[[ -e $DISK ]] && die "$4/$DISK already exists; move it away to rebuild"
[[ -e internal.qcow2 ]] && die "$4/internal.qcow2 is left from an earlier build; move it away first"

work=$(mktemp -d)
qemu_pid=""
keep_evidence() {
    local d f
    d=$wdir/failed-$(date +%Y%m%dT%H%M%S)
    mkdir -p "$d"
    for f in "$work"/nq/*.log "$work"/nq/*.txt "$work"/nq/*.png "$work"/nq/grub.cfg; do
        if [[ -f $f ]]; then cp -p "$f" "$d/"; fi
    done
    echo "make-nitrux: the failure's logs and screens are in $d" >&2
}
cleanup() {
    local rc=$?
    [[ -z $qemu_pid ]] || kill "$qemu_pid" 2>/dev/null || :
    if ((rc != 0)); then keep_evidence || :; fi
    chmod -R u+w "$work"; rm -rf "$work"
}
trap cleanup EXIT

free_port() { python3 -c 'import socket; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", 0)); s.listen(); print(s.getsockname()[1])'; }

# --- Install, its boots, bs1-adopt: the rehearsal ------------------------------------
echo "Installing through the rescue stick (the rehearsal); its output goes to $wdir/install.log"
t0=$(date +%s)
rc=0
DISK_DIR=$wdir ADD_SSH_KEY=$add_key \
    bash "$here/realworld/nitrux-bootstrap-qemu.sh" "$img" "$iso" "$work/nq" "$(free_port)" \
    </dev/null >install.log 2>&1 || rc=$?
echo "The install took $(( $(date +%s) - t0 )) s (exit $rc)"
for f in "$work"/nq/*.log "$work"/nq/*.txt "$work"/nq/grub.cfg; do
    if [[ -f $f ]]; then cp -p "$f" .; fi
done
[[ $rc == 0 && $(tail -n 1 install.log) == PASS ]] || {
    tail -n 20 install.log >&2
    die "the install failed (exit $rc); see install.log, bootstrap.log and console-*.log"
}
K=$work/nq/keys
for f in "$K/disk-passphrase" "$K/id_ed25519" "$K/id_ed25519.pub" "$K/ssh_host_ed25519_key.pub" "$work/nq/vars.fd" internal.qcow2; do
    [[ -s $f ]] || die "the rehearsal left no $f"
done
mv internal.qcow2 "$DISK"
install -m 600 "$K/disk-passphrase" console-passphrase
install -m 600 "$K/id_ed25519" id_ed25519
install -m 644 "$K/id_ed25519.pub" id_ed25519.pub
install -m 644 "$K/ssh_host_ed25519_key.pub" ssh_host_ed25519_key.pub
install -m 644 "$work/nq/vars.fd" uefi-vars.fd
echo "$RUN_OPTIONS" >vm-run-options
# ht1.sh's GV_ENTRY: the store has an entry on a disk partition, which the
# source's and the restored disk's boots must come through.
if command -v virt-fw-vars >/dev/null; then
    virt-fw-vars -i uefi-vars.fd --print >uefi-vars.txt 2>&1 || :
    grep -qE '^Boot[0-9A-F]{4} .*devpath=Partition\(' uefi-vars.txt ||
        die "uefi-vars.fd has no boot entry on a disk partition (virt-fw-vars --print: uefi-vars.txt)"
else
    echo "note: no virt-fw-vars here; uefi-vars.fd's entries not read back"
fi

# --- The check boot -----------------------------------------------------------------
# As ht1.sh boots the guest: vm-run-options, the passphrase typed at GRUB
# by console-boot.py; --snapshot, so the disk and its store are not written.
echo "Check boot, as ht1.sh boots it (vm-run-options, --snapshot); the console goes to $wdir/check-boot-serial.log"
sport=$(free_port)
ssh_o=(-q -i id_ed25519 -o IdentitiesOnly=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null
    -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=30)
ssh_root=(ssh "${ssh_o[@]}" -p "$sport" root@127.0.0.1)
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
up_s=$((SECONDS - t0))
echo "root's SSH answered $up_s s after power-on"

# The checks, run by bash whatever root's login shell is (ht1.sh's own
# snippets run under that shell: it is recorded).
cat >"$work/check.sh" <<'SH'
exec 2>&1
fail=0
t() { if ( eval "$2" ); then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }
efi_at_boot=no; mountpoint -q /sys/firmware/efi/efivars && efi_at_boot=yes
echo "--- facts"
uname -r; cat /proc/cmdline
echo "PID 1: $(cat /proc/1/comm) ($(readlink /proc/1/exe))"
echo "root's login shell: $(getent passwd root | cut -d: -f7); /bin/sh: $(readlink -f /bin/sh)"
grep -E '^(ID|VERSION_ID)=' /etc/os-release
findmnt -R -o TARGET,SOURCE,FSTYPE,OPTIONS /; swapon --show
lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL
mountpoint -q /sys/firmware/efi/efivars || mount -t efivarfs efivarfs /sys/firmware/efi/efivars
efibootmgr -v | grep -Ev '^ +(dp|data):'
echo "--- rc-status -a, --crashed"
rc-status -a; rc-status --crashed
echo "--- checks"
if [ $efi_at_boot = yes ]; then echo "ok    efivarfs is mounted at boot (ht1.sh's NVBOOT runs efibootmgr without mounting it)"
else echo "note  efivarfs isn't mounted at boot: ht1.sh's NVBOOT (efibootmgr) will read no entry on either side"; fi
t "the firmware booted the NVRAM entry Nitrux: HD(1,GPT,...)/\\EFI\\Nitrux\\grubx64.efi" \
    'c=$(efibootmgr | sed -n "s/^BootCurrent: *//p"); [ -n "$c" ] && efibootmgr -v | grep -E "^Boot$c\*? " | grep -qiE "Nitrux.*HD\(1,GPT,.*EFI.Nitrux.grubx64\.efi"'
t "PID 1 is OpenRC's init, in its default runlevel" '[ "$(cat /proc/1/comm)" = init ] && [ "$(rc-status -r)" = default ]'
t "/ is overlayroot's overlay over /media/root-ro, the XFS NX_ROOT" \
    '[ "$(findmnt -no FSTYPE /)" = overlay ] && [ "$(findmnt -no FSTYPE /media/root-ro)" = xfs ] &&
     [ "$(blkid -s LABEL -o value "$(findmnt -no SOURCE /media/root-ro)")" = NX_ROOT ]'
t "/home and /var/lib are f2fs (NX_HOME, NX_VAR_LIB), the ESP vfat at /boot/efi, swap on" \
    '[ "$(findmnt -no FSTYPE /home)" = f2fs ] && [ "$(blkid -s LABEL -o value "$(findmnt -no SOURCE /home)")" = NX_HOME ] &&
     [ "$(findmnt -no FSTYPE /var/lib)" = f2fs ] && [ "$(blkid -s LABEL -o value "$(findmnt -no SOURCE /var/lib)")" = NX_VAR_LIB ] &&
     [ "$(findmnt -no FSTYPE /boot/efi)" = vfat ] && [ "$(grep -c . /proc/swaps)" -gt 1 ]'
t "every crypttab volume is open (ht1.sh's health)" \
    'n=0; for c in $(awk "\$1 !~ /^#/ && NF {print \$1}" /etc/crypttab); do cryptsetup status "$c" | grep -q "is active" || exit 1; n=$((n + 1)); done; [ $n = 4 ]'
t "ht1.sh's tools: $HT1_TOOLS" \
    'm=0; for x in $HT1_TOOLS; do command -v $x >/dev/null || { echo "  missing: $x"; m=1; }; done; [ $m = 0 ]'
for x in $HOLT_TOOLS; do command -v $x >/dev/null || echo "note  no $x (bko-holt reads with it where it can)"; done
exit $fail
SH
# shellcheck disable=SC2029  # the tool lists expand here, by design
timeout 900 "${ssh_root[@]}" "HT1_TOOLS='$HT1_TOOLS' HOLT_TOOLS='$HOLT_TOOLS' bash -s" <"$work/check.sh" >check-boot.txt || :
# scp, as ht1.sh's gput puts bko-holt in the guest (its fallback is cat over ssh).
echo "make-nitrux check" >"$work/scp-test"
if timeout 120 scp "${ssh_o[@]}" -P "$sport" "$work/scp-test" root@127.0.0.1:/run/make-nitrux-scp-test 2>/dev/null &&
    timeout 60 "${ssh_root[@]}" 'cat /run/make-nitrux-scp-test && rm -f /run/make-nitrux-scp-test' </dev/null 2>/dev/null | grep -qx 'make-nitrux check'; then
    echo "ok    scp to the guest (sftp-server)" >>check-boot.txt
else
    echo "FAIL  scp to the guest (sftp-server)" >>check-boot.txt
fi
n=$(grep -aciE 'enter passphrase for' check-boot-serial.log || :)
if [[ $n == 1 ]] && ! grep -aqiE 'please unlock disk' check-boot-serial.log; then
    echo "ok    GRUB asked for the passphrase once on the console, the initramfs nothing ($up_s s to SSH)" >>check-boot.txt
else
    echo "FAIL  GRUB asked $n times for the passphrase on the console$(grep -aqiE 'please unlock disk' check-boot-serial.log && echo ', and the initramfs too')" >>check-boot.txt
fi
# The services as compare's boot test reads them (informational: ht1.sh's
# BOOTSTATE is its own; both read OpenRC's rc-status).
timeout 600 "${ssh_root[@]}" 'T=120 sh -s' <"$here/compare/boot-state.sh" >check-bootstate.txt 2>&1 || :

# lsattr: the per-file flags in /home and /var/lib (f2fs) and the real root.
cat >"$work/lsattr.sh" <<'SH'
command -v lsattr >/dev/null || { echo "no lsattr on the guest"; exit 3; }
for d in /home /var/lib /media/root-ro; do
    fs=$(findmnt -no FSTYPE --target "$d")
    { lsattr -d "$d"; lsattr -R -a "$d"; } 2>/dev/null | awk -v d="$d" -v fs="$fs" '
        $1 ~ /^[-a-zA-Z]+$/ && length($1) >= 10 && NF >= 2 {
            p = substr($0, length($1) + 2)
            if (p ~ /\/\.\.?$/) next
            n++; g = $1; gsub(/[-e]/, "", g)
            if (g != "") { k++; print "flags " d " (" fs "): " $1 " " p }
            if (index($1, "c")) c++
        }
        END { printf "summary %s (%s): %d entries, %d with a flag other than e, %d with c\n", d, fs, n, k, c }'
done
SH
echo "Recording lsattr -R of /home, /var/lib and /media/root-ro (lsattr.txt)"
timeout 1800 "${ssh_root[@]}" 'bash -s' <"$work/lsattr.sh" >lsattr.txt 2>&1 || echo "note: the lsattr record failed (lsattr.txt)" >&2
grep -E '^summary |^no lsattr' lsattr.txt || :
if grep -qE '^summary /(home|var/lib) \(f2fs\): .*, [1-9][0-9]* with c$' lsattr.txt; then
    echo "note: f2fs files flagged c (compressed) in the guest: bko-holt's restore can't set +c again on a file with data (docs/design/nitrux.md); see lsattr.txt" | tee -a check-boot.txt
fi

timeout 60 "${ssh_root[@]}" 'sync; poweroff' </dev/null 2>/dev/null || :
for _ in $(seq 90); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 2; done
kill "$qemu_pid" 2>/dev/null && { sleep 5; die "the guest did not power off"; }
wait "$qemu_pid" 2>/dev/null || :
qemu_pid=""
grep -E '^(ok|FAIL|note)  ' check-boot.txt
grep -q '^FAIL' check-boot.txt && die "the check boot isn't right; see check-boot.txt"
grep -q '^ok    ht1.sh' check-boot.txt || die "the check boot's checks didn't run; see check-boot.txt"
# The passphrase in no file kept here (read by path, never a command line).
leaks=$(grep -laF -f console-passphrase ./*.log ./*.txt ./grub.cfg 2>/dev/null || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"

qemu-img snapshot -c fresh-install "$DISK"
echo "Done: $wdir/$DISK ($(du -h "$DISK" | cut -f1) on disk), snapshot \"fresh-install\""
