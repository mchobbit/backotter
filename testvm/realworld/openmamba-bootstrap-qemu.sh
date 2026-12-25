#!/usr/bin/env bash
# Rehearse openmamba-bootstrap.sh end to end in QEMU: the rescue stick
# installs openmamba 2026.11 (KDE Plasma) onto a blank NVMe disk the way its
# Calamares 3.4.3 does "Erase disk" with "Encrypt system", from the ISO on a
# fake mybig512; then that disk boots GRUB (no shim) by the NVRAM entry
# grub-install made, the passphrase typed twice: at GRUB's prompt, then at
# the initramfs's (its crypttab, dracut -H's rewrite of the installer's,
# says none, so systemd-cryptsetup asks, through Plymouth on the screen); then BackShot1's bs1-adopt, which can only record
# this install as attended (family A, for GRUB opening /boot inside LUKS1:
# bs1-luks's reason is grub_luks_reason's; docs/design/openmamba.md).  On a
# KVM host, through QEMU's user network (the install needs none: everything
# comes from the ISO):
#
#   openmamba-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO openmamba-livecd-en-snapshot-20261210.x86_64.iso (its sha256
# is checked by openmamba-bootstrap.sh).  Everything is written in WORK_DIR:
# the stick's copy (with a fresh key added by stick/add-ssh-key.sh), a 40 GiB
# NVMe disk (serial BKOMAMBATEST), a fake mybig512 (USB, GPT, one 12 GiB XFS
# partition labelled mybig512, as the A100's), OVMF's variables, keys,
# console logs, screens.  The drive is staged over SSH as mybig512 is: the
# ISO and the script in backshot1/openmamba/, the keys in backshot1/keys/
# with a fresh disk-passphrase (24 lower-case letters and digits, which
# QEMU's sendkey types as themselves; no final newline, as BackShot1 keeps
# it).  The firmware is OVMF's Secure Boot build with an empty store, so
# Secure Boot is off but supported, as on the A100 (openmamba-bootstrap.sh
# refuses Secure Boot on: sb-setup would sign GRUB).  8 GiB of RAM, as the
# A100 has.  Three boots:
#
#   rescue     the stick, the blank disk and the drive: openmamba-bootstrap.sh;
#              then the teardown: nothing of the disk or /run/bko-openmamba
#              still mounted, in any process's mount namespace, no LUKS
#              mapping left open, no loop device left on the ISO or its
#              squashfs, an NVRAM entry for \EFI\openmamba\grubx64.efi, and
#              the drive unmounts
#   mamba      the disk and the drive, from NVRAM.  GRUB's prompt is on
#              OVMF's console, which QEMU's serial carries: console-boot.py
#              types the passphrase there.  The initramfs's prompt is
#              Plymouth's, on the screen: once GRUB has opened the volume
#              ("Slot 0 opened" on the console), type-luks-passphrase.py
#              types it on the keyboard through QEMU's monitor, in rounds,
#              until root's SSH answers with the fixed host key.  Then the
#              boot finished with no failed unit, the firmware booted
#              \EFI\openmamba\grubx64.efi, and the installer's layout: the
#              ESP (GPT name EFI, 300 MiB at 2 MiB) vfat at /boot/efi, btrfs
#              on /dev/mapper/luks-<R> (LUKS1, GPT name root, two key slots:
#              the passphrase and /crypto_keyfile.bin) ending at the 4 KiB
#              boundary at or before the disk's end less 67 sectors, its
#              subvolumes at /, /home, /var/cache, /var/log, /.snapshots,
#              /swap, the swap file the only swap, /tmp a tmpfs; fstab's and
#              crypttab's lines (none); GRUB's command line,
#              GRUB_ENABLE_CRYPTODISK=y, GRUB_SAVEDEFAULT=false,
#              GRUB_DISTRIBUTOR 'openmamba'; EFI/openmamba/grubx64.efi and
#              its copy as EFI/boot/bootx64.efi; the initramfs
#              (/boot/initramfs-K.img) with the key file and dracut -H's
#              crypttab (luks-<R> /dev/disk/by-uuid/<R> none luks); no
#              installer or live user left; the user tester (sddm logs it
#              in); snapper's config, snapshot 1 and /.snapshots' ACL; / mode 555
#              (systemd-tmpfiles undoes postinstall's 755); ufw on with
#              22/tcp allowed; sshd.socket, avahi-daemon and NetworkManager
#              enabled.  Then BackShot1's scripts staged on the drive as
#              `backshot1 stage` does (bs1.conf: mambatest, BKOMAMBATEST,
#              mybig512); bs1-adopt (sshd -T lets root in by key; the record
#              family A, dracut, no volume own, GRUB's reason; crypttab as the
#              installer left it); bs1-adopt again (nothing changed); the
#              passphrase in neither log
#   mamba-nodrive  the disk alone, typed as above: it answers, no unit
#              failed, and bs1-verify --unlock says UNLOCK=attended; the
#              passphrase in no file of /etc, /root, /var/log or /boot
#
# With family A the drive unlocks nothing (backshot1's cycle refuses an
# attended run; the restore is done by hand, as OpenMandriva's and Parrot's
# GRUB cryptodisk installs are).
#
# DISK_DIR=DIR (the run's own) puts the internal disk's image in DIR instead: a
# cool disk, as cmp-run.sh's "!" does, where a small host's RAM disk can't
# hold the install.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it
# isn't ../../stick's.  PORT (default 3027, which no other bootstrap
# rehearsal takes) must be free on 127.0.0.1; vm() checks it.
#
# Run it under `cmp-run.sh --reserve 8 12` with WEAR_TAG=openmamba:rehearse,
# WORK_DIR on /mnt/bko-ram and DISK_DIR the run's own dir on /bkoscratch
# (never /bkoscratch itself: the disk is DISK_DIR/internal.qcow2, a name
# other rehearsals use, removed and made anew), e.g.
#   cd /mnt/bko-ram && WEAR_TAG=openmamba:rehearse DISK_DIR=/bkoscratch/openmamba-wt \
#     ~/backotter-work/cmp-run.sh --reserve 8 12 \
#     ~/backotter-work/openmamba-wt/testvm/realworld/openmamba-bootstrap-qemu.sh \
#     TEST_IMG ISO /mnt/bko-ram/openmamba-wt
# on a host `pick-host --reserve 8 12` gives
# (estimates, as OpenMandriva's: QEMU's 8 GiB and its overhead; in WORK_DIR
# the stick's copy and the fake mybig512 holding a copy of the 2.5 GB ISO;
# the 40G qcow2 on DISK_DIR).  This script can't tell whether it runs under
# a reservation.
#
# TARGET_BUS=virtio puts the internal disk on virtio-blk (serial
# BKOMAMBATEST still, /dev/vda) instead of NVMe; the install is the same,
# but for the fstab module's /tmp, which follows the disk's rotational flag.
#
# GUEST_OUT=DIR (TARGET_BUS virtio, its default then) builds HoltTest1's
# guest instead: DIR is ~/backotter-work/vms/openmamba on the one host that
# has it (the user's OS-branch exception, 2026-12-15, as KaOS's: not in the
# vm-store; docs/design/openmamba.md "HoltTest guest").  On virtio because
# dracut is host-only: an NVMe install's initramfs has no virtio_blk, and
# ht1.sh's boots are virtio (openmamba-bootstrap.sh checks the image for
# the drivers of the disk it was made on).  The firmware is vm-run
# --uefi --no-secure-boot's (OVMF_CODE_4M.fd on a plain q35, no SMM; with
# QEMU's HPET, as vm-run has it: systemd needs no hwclock service, and the
# rehearsals' boots had the HPET too), so grub-install's NVRAM entry is
# made in the variable store ht1.sh boots the guest on.  The boots: rescue
# as above; mamba without the drive, both prompts typed as above, with the
# same checks (/tmp a tmpfs only if the stick saw the disk as an SSD: the
# installer's rule); no BackShot1 (bs1-adopt changes the system, and
# HoltTest restores the installer's), no mamba-nodrive; then the installed
# system powers itself off.  On a PASS DIR gets, as ht1.sh reads a guest's
# folder (DIR's name is the guest's):
#   NAME.qcow2       the installed disk, after that one clean power-off
#   uefi-vars.fd     OVMF's variables, with grub-install's "openmamba" entry
#                    for \EFI\openmamba\grubx64.efi on a partition (ht1.sh's
#                    GV_ENTRY; EFI/boot/bootx64.efi, installEFIFallback's
#                    copy, is on the ESP too)
#   vm-run-options   --uefi --no-secure-boot
#   id_ed25519{,.pub}  root's login key
#   luks-passphrase  the volume's passphrase, as typed (no final newline);
#                    ht1.sh types it on the keyboard, through QEMU's monitor
# DIR must not exist, nor DIR.part; it is made as DIR.part and renamed at
# the end.
#
# Prints PASS and exits 0 if all of that held, after deleting the bulk (the
# stick's copy and overlay, the fake mybig512, the internal disk; logs,
# screens and keys stay).  On a failure all of it stays: move WORK_DIR to
# /bkoscratch (DISK_DIR is there already).

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: openmamba-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-3027}                  # a default no other bootstrap rehearsal uses (2026-12-15); vm() checks it is free
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOMAMBATEST HOST=mambatest
SIZE=40G                        # the target disk
GUEST_OUT=${GUEST_OUT:-}
TARGET_BUS=${TARGET_BUS:-$([[ -n $GUEST_OUT ]] && echo virtio || echo nvme)}
BIG=mybig512                   # bs1.conf's BACKUP_LABEL, as the A100's was
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/openmamba
KD=$B/backshot1/keys
EFI_ID=openmamba
NV_RE='EFI.openmamba.grubx64.efi'   # efibootmgr's path, as a pattern
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "openmamba-bootstrap-qemu: $*" >&2; exit 1; }
# ACL_PY, run by the guest's python3 with a path (the image has no getfacl):
# the path's access ACL as getfacl -c's lines joined by commas (named entries
# by name), from its system.posix_acl_access xattr (a 4-byte version, then
# 8-byte entries: tag, perm, id); no ACL raises, so it prints nothing.
ACL_PY='import grp, os, pwd, struct, sys
b = os.getxattr(sys.argv[1], "system.posix_acl_access")
tag = {1: "user", 2: "user", 4: "group", 8: "group", 16: "mask", 32: "other"}
out = []
for t, p, i in struct.iter_unpack("<HHI", b[4:]):
    q = pwd.getpwuid(i).pw_name if t == 2 else grp.getgrgid(i).gr_name if t == 8 else ""
    out.append("%s:%s:%s" % (tag[t], q, "".join(c if p & m else "-" for c, m in (("r", 4), ("w", 2), ("x", 1)))))
print(",".join(out))'
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# target_dev BUS: "TDEV PART" for the internal disk on BUS, as the stick and
# the installed system both name it (the stick's own disks are USB): the
# disk, and its partitions' names less their number.
target_dev() {
    case $1 in
    nvme) echo "nvme0n1 nvme0n1p" ;;
    virtio) echo "vda vda" ;;
    *) return 1 ;;
    esac
}
# guest_out_ok DIR: DIR can be made a guest's folder: a plain guest name,
# and neither DIR nor DIR.part there yet.
guest_out_ok() {
    [[ $(basename "$1") =~ ^[a-z0-9][a-z0-9._-]*$ ]] || { echo "GUEST_OUT $1: its name isn't a plain guest name" >&2; return 1; }
    [[ ! -e $1 && ! -L $1 ]] || { echo "GUEST_OUT $1 exists already: move it away first" >&2; return 1; }
    [[ ! -e $1.part && ! -L $1.part ]] || { echo "GUEST_OUT: $1.part is left from an earlier run: remove it first" >&2; return 1; }
}
# guest_dir DISK VARS KEYS PASS DIR: ht1.sh's guest folder DIR (NAME, DIR's
# name): NAME.qcow2 from DISK, uefi-vars.fd from VARS, vm-run-options, root's
# key KEYS/id_ed25519{,.pub}, luks-passphrase from PASS; made in DIR.part,
# then renamed.
guest_dir() {
    local disk=$1 vars=$2 keys=$3 pass=$4 out=$5 tmp name
    name=$(basename "$out") tmp=$out.part
    guest_out_ok "$out" || return 1
    mkdir -p "$(dirname "$out")" && mkdir -m 755 "$tmp" || return 1
    qemu-img convert -O qcow2 "$disk" "$tmp/$name.qcow2" &&
        install -m 644 "$vars" "$tmp/uefi-vars.fd" &&
        echo "--uefi --no-secure-boot" >"$tmp/vm-run-options" &&
        install -m 600 "$keys/id_ed25519" "$tmp/id_ed25519" &&
        install -m 644 "$keys/id_ed25519.pub" "$tmp/id_ed25519.pub" &&
        install -m 600 "$pass" "$tmp/luks-passphrase" &&
        mv "$tmp" "$out"
}
tdev=$(target_dev "$TARGET_BUS") || die "TARGET_BUS=$TARGET_BUS: nvme or virtio"
read -r TDEV PART <<<"$tdev"
ROOTP=/dev/${PART}2
if [[ -n $GUEST_OUT ]]; then
    [[ $TARGET_BUS == virtio ]] || die "GUEST_OUT needs TARGET_BUS=virtio: dracut is host-only, so an NVMe install boots on NVMe only"
    [[ $GUEST_OUT == /* ]] || GUEST_OUT=$PWD/$GUEST_OUT
    guest_out_ok "$GUEST_OUT" || exit 1
fi
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi hold xcheck zimaos"
# The record's fields as the rehearsal prints them (REC_FIELDS, run on the
# guest after sourcing /etc/backshot1/luks-unlock), and what bs1-adopt must
# have written (want_family_a ROOT_UUID, a pattern): family A, dracut, no
# volume own (crypttab's none: the key file in the initramfs opens nothing),
# GRUB's reason alone.
REC_FIELDS='echo "family=$family generator=$generator volumes=$volumes own=$own reason=$reason"'
want_family_a() {
    printf '^family=A generator=dracut volumes= own= reason=GRUB asks for the passphrase of luks-%s before Linux: /boot is inside LUKS \\(GRUB_ENABLE_CRYPTODISK=y in /etc/default/grub\\)$\n' \
        "$1"
}
# want_crypttab UUID: the crypttab line as the installer wrote it, which
# family A leaves alone.
want_crypttab() { printf '^luks-%s +UUID=%s +none +luks$\n' "$1" "$1"; }
# want_initrd_crypttab UUID: the initramfs's etc/crypttab, exactly: dracut
# -H's crypt module rewrites the installer's line (openmamba-bootstrap.sh's
# initrd_crypttab_text).
want_initrd_crypttab() { printf 'luks-%s /dev/disk/by-uuid/%s none luks\n' "$1" "$1"; }

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C openmamba-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@openmamba-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'openmamba-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
PASS=$K/disk-passphrase
(umask 077; openssl rand -base64 64 | tr -dc 'a-z0-9' | head -c 24 >"$PASS")
[[ $(wc -c <"$PASS") -eq 24 ]] || die "a short passphrase came out of openssl; run again"

cp "$IMG" "$W/stick.img"
"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}" --host-key "$K/ssh_host_ed25519_key" "$W/stick.img" "$K/id_ed25519.pub" >/dev/null
qemu-img create -q -f qcow2 -F raw -b "$W/stick.img" "$W/stick.qcow2" 16G
D=${DISK_DIR:-$W}
mkdir -p "$D"
INTERNAL=$(cd "$D" && pwd)/internal.qcow2
rm -f "$INTERNAL"
qemu-img create -q -f qcow2 "$INTERNAL" "$SIZE"
cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"
# The fake mybig512: GPT, one 12 GiB XFS partition labelled mybig512 at 1
# MiB (made apart and copied in: mkfs.xfs has no offset), empty until staged
# over SSH (the rescue boot, below).
rm -rf "$W/$BIG.raw" "$W/$BIG.part"
truncate -s 12G "$W/$BIG.part"
mkfs.xfs -q -L "$BIG" "$W/$BIG.part"
truncate -s 12290M "$W/$BIG.raw"
sfdisk -q --label gpt "$W/$BIG.raw" <<<"start=2048,size=25165824,type=L"
dd if="$W/$BIG.part" of="$W/$BIG.raw" bs=1M seek=1 conv=notrunc,sparse status=none
rm -f "$W/$BIG.part"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=openmamba-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=openmamba-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
vm() {      # vm NAME [rescue|drive|-] [typed]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL")
    case $TARGET_BUS in
    nvme) d+=(-device "nvme,drive=internal,serial=$SERIAL") ;;
    virtio) d+=(-device "virtio-blk-pci,drive=internal,serial=$SERIAL") ;;
    esac
    local big=(-drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512")
    # Secure Boot's firmware with an empty store (off, but supported, as on
    # the A100).
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    # The guest's: vm-run --uefi --no-secure-boot's firmware, whose store
    # uefi-vars.fd is (OVMF_CODE_4M.fd: no SMM, so no secure flash).
    # shellcheck disable=SC2054
    [[ -z $GUEST_OUT ]] || fw=(-machine q35 -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd")
    case ${2:-} in
    rescue) d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1" "${big[@]}") ;;
    drive) d+=("${big[@]}") ;;
    esac
    # typed: the installed disk, GRUB's prompt on the serial console, where
    # console-boot.py types the passphrase and logs the console.
    local serial=(-serial "file:$W/console-$1.log") wrap=()
    if [[ ${3:-} == typed ]]; then
        serial=(-serial stdio)
        wrap=(python3 "$HERE/../console-boot.py" "$W/console-$1.log" "$PASS" --)
    fi
    # The monitor, for the initramfs's prompt (sendkey); QMP, for
    # screendumps.
    rm -f "$W/monitor-$1.sock" "$W/qmp-$1.sock"
    # The port free, so another session's VM on this host is never reached.
    # SO_REUSEADDR: the last boot's TIME_WAIT sockets on the port (its ssh
    # sessions through the forward) are no conflict, as they are none to
    # QEMU's forward; a listening socket (another VM's forward) still is.
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$PORT" 2>/dev/null ||
        die "127.0.0.1:$PORT is taken (another session's VM?): give another PORT"
    ${wrap[@]+"${wrap[@]}"} qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none \
        -monitor "unix:$W/monitor-$1.sock,server,nowait" -qmp "unix:$W/qmp-$1.sock,server,nowait" \
        "${fw[@]}" -drive "if=pflash,format=raw,unit=1,file=$W/vars.fd" \
        -device qemu-xhci,id=usb -device virtio-rng-pci "${d[@]}" \
        -netdev "user,id=n,hostfwd=tcp:127.0.0.1:$PORT-:22" -device virtio-net-pci,netdev=n \
        "${serial[@]}" </dev/null >"$W/qemu-$1.log" 2>&1 &
    qemu_pid=$!
}
wait_ssh() {     # wait_ssh USER SECONDS
    local end=$((SECONDS + $2))
    while ((SECONDS < end)); do
        kill -0 "$qemu_pid" 2>/dev/null || return 1
        ON_TIMEOUT=30 on "$1" true 2>/dev/null && return 0
        sleep 5
    done
    return 1
}
off_clean=0
vm_off() {      # vm_off USER CMD: CMD powers it off; then waits, and kills only this QEMU (off_clean=1: it went by itself)
    typer_stop
    ON_TIMEOUT=60 on "$1" "$2" >/dev/null 2>&1 || true
    off_clean=0
    for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || { off_clean=1; break; }; sleep 1; done
    vm_kill
}
# vm_kill: this QEMU (or console-boot.py, which passes TERM on to it) surely
# gone and reaped, the screendumps and the typing stopped.
vm_kill() {
    shots_stop
    typer_stop
    [[ -n $qemu_pid ]] || return 0
    if kill -0 "$qemu_pid" 2>/dev/null; then
        kill "$qemu_pid" 2>/dev/null || true
        for _ in $(seq 70); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
        kill -9 "$qemu_pid" 2>/dev/null || true
    fi
    wait "$qemu_pid" 2>/dev/null || true
    qemu_pid=
}
# typer NAME: the initramfs's prompt, typed through the monitor: once GRUB
# has opened the volume (its "Slot N opened" in the console log; or, if that
# never shows, 120 s after GRUB's prompt), the passphrase and Enter after
# each of TYPE_ROUNDS s.  Not before: a key at GRUB's menu (its 5 s timeout,
# the theme's gfxterm) would stop it there, and "e" or "c" would open its
# editor or command line.  Keys typed after the unlock land in the desktop
# sddm logs tester into, which is harmless; the rounds stop when root's SSH
# answers.
TYPE_ROUNDS="20 35 50 70 95 125 160 200"
typer_pid=
typer() {
    local n=$1
    (   set +e
        t=0 asked=''
        while ((t < 600)); do
            grep -qaE 'Slot.{0,8}opened' "$W/console-$n.log" 2>/dev/null && break
            if [[ -z $asked ]] && grep -qaiE 'enter passphrase for' "$W/console-$n.log" 2>/dev/null; then asked=$t; fi
            [[ -z $asked ]] || ((t - asked < 120)) || break
            sleep 1; t=$((t + 1))
        done
        echo "typer: GRUB's unlock seen after ${t} s (prompt at ${asked:-never} s); rounds at $TYPE_ROUNDS s"
        # shellcheck disable=SC2086
        exec python3 "$HERE/../omarchy/type-luks-passphrase.py" "$W/monitor-$n.sock" "$PASS" $TYPE_ROUNDS
    ) </dev/null >"$W/typer-$n.log" 2>&1 &
    typer_pid=$!
}
typer_stop() { [[ -z ${typer_pid:-} ]] || kill "$typer_pid" 2>/dev/null || true; typer_pid=; }
# shot NAME TAG: the screen as WORK_DIR/screen-NAME-TAG.png, through QMP;
# shots NAME SECONDS...: one after each (in the background).
shot() {
    python3 - "$W/qmp-$1.sock" "$W/screen-$1-$2.png" <<'PY' >/dev/null 2>&1 || true
import json, socket, sys
s = socket.socket(socket.AF_UNIX)
s.settimeout(20)
s.connect(sys.argv[1])
f = s.makefile("rw")
def cmd(c, **a):
    f.write(json.dumps({"execute": c, **({"arguments": a} if a else {})}) + "\n")
    f.flush()
    while True:
        r = json.loads(f.readline())
        if "return" in r or "error" in r:
            return r
f.readline()
cmd("qmp_capabilities")
r = cmd("screendump", filename=sys.argv[2], format="png")
sys.exit("error" in r)
PY
}
shots_pid=
shots() {
    local n=$1 t0=$SECONDS t s; shift
    shots_stop
    ( trap '[[ -z ${s:-} ]] || kill "$s" 2>/dev/null; exit 0' TERM
      for t in "$@"; do
          sleep $((t0 + t - SECONDS > 0 ? t0 + t - SECONDS : 0)) & s=$!; wait "$s" || true; s=
          shot "$n" "${t}s"
      done ) </dev/null >/dev/null 2>&1 &
    shots_pid=$!
}
shots_stop() { [[ -z $shots_pid ]] || kill "$shots_pid" 2>/dev/null || true; shots_pid=; }
# no_leak DIR...: the passphrase (sent on ssh's stdin, never a command
# line) in no file under the installed system's DIRs.
no_leak() {
    local out
    out=$(on root "grep -rlaF -f /dev/stdin $* 2>/dev/null" <"$PASS" || true)
    [[ -z $out ]] || echo "        in: $out"
    [[ -z $out ]]
}
# unpass: the passphrase out of the console logs (console-boot.py doesn't
# echo it, but a stray echo would put it there).
# The passphrase is read from its file, never put on a command line.
unpass() {
    python3 -I -c 'import sys
p = open(sys.argv[1], "rb").read()
for f in sys.argv[2:]:
    try:
        b = open(f, "rb").read()
    except OSError:
        continue
    if p and p in b:
        open(f, "wb").write(b.replace(p, b"<disk-passphrase>"))' "$PASS" "$W"/console-*.log "$W"/typer-*.log 2>/dev/null || true
}
trap 'vm_kill' EXIT

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
# The drive staged as mybig512 is (backshot1/README.md;
# docs/design/openmamba.md, "Real run"): the script and the ISO in
# backshot1/openmamba/, the keys in backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/openmamba-bootstrap.sh" "$P/openmamba-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/openmamba-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  openmamba-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^copy took|^mount module: |^initramfs: |^note: |^disk drivers' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "openmamba-bootstrap.sh ran to the end" grep -qx BKO-OPENMAMBA-INSTALL-OK "$W/bootstrap.log"
check "the initramfs has dracut -H's crypttab, none: it asks for the passphrase" grep -qE '^initramfs: /boot/initramfs-[^ ]+\.img has luks-[0-9a-f-]+ /dev/disk/by-uuid/[0-9a-f-]+ none luks: the initramfs asks for the passphrase \([0-7]+\)$' "$W/bootstrap.log"
# The installer's /tmp rule (fstab.conf's tmpOptions ssd): an SSD's root
# gets /tmp on a tmpfs.  NVMe always is one; a virtio disk may not be.
ssd=$(sed -n "s/^mount module: .*; fstab module: $TDEV ssd=\(yes\|no\)\$/\1/p" "$W/bootstrap.log" | tail -n 1)
if [[ $TARGET_BUS == nvme ]]; then
    check "the fstab module took the NVMe disk for an SSD (/tmp a tmpfs)" test "$ssd" = yes
else
    check "the fstab module read $TDEV's rotational flag (ssd=${ssd:-none})" test -n "$ssd"
    [[ $ssd != no ]] || echo "  note  the stick sees $TDEV as rotational: no /tmp line in fstab, as the installer does"
fi
# dracut -H: the initramfs has the drivers of the disk it was made on
# (openmamba-bootstrap.sh's check), virtio_blk on virtio.
drv=$([[ $TARGET_BUS == nvme ]] && echo nvme || echo virtio_blk)
check "the initramfs has $TDEV's driver $drv (or the kernel has it built in)" \
    grep -qE "^initramfs: /boot/initramfs-[^ ]+\.img has the drivers \(or the kernel has them built in\): (.* )?$drv( |\$)" "$W/bootstrap.log"
check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|/dev/mapper/luks-'"
check "no LUKS mapping is left open" on backotter "! ls /dev/mapper | grep -q '^luks-'"
check "nothing of the bootstrap's /run/bko-openmamba is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-openmamba' && ! test -e /run/bko-openmamba"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-openmamba /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-openmamba|squashfs.img\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "grub-install made an NVRAM entry for \\EFI\\$EFI_ID\\grubx64.efi" grep -qi "$NV_RE" "$W/efibootmgr-rescue.txt"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/crypttab /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/systemd/sleep.conf.d/* /root/.ssh/authorized_keys /etc/backshot1/luks-unlock /boot/initramfs-*.img 2>&1'
uuid=''
# volumes: uuid, the root's LUKS UUID.
volumes() { uuid=$(on root "cryptsetup luksUUID $ROOTP" || true); }
# adopt NAME: BackShot1 staged on the drive, as `backshot1 stage` does on
# mybig512 (the keys are there already, from the rescue boot), then
# bs1-adopt twice.
adopt() {
    local n=$1 names=() rc x f0=${#fails[@]}
    volumes
    on root 'cat /etc/crypttab' >"$W/crypttab.installed" 2>&1 || true
    check "the drive mounts on the installed system" on root "$MOUNT_BIG && mkdir -p $BS1/bin $BS1/runs"
    printf 'SOURCE_HOST=%s\nINTERNAL_SERIAL=%s\nBACKUP_LABEL=%s\n' "$HOST" "$SERIAL" "$BIG" >"$W/bs1.conf"
    for x in $BS1_SCRIPTS; do names+=("$HERE/backshot1/bs1-$x"); done
    check "BackShot1's scripts staged on the drive" timeout --foreground 600 scp "${SCP_OPTS[@]}" "${names[@]}" "$HERE/../ostree_paths.py" "$W/bs1.conf" "root@127.0.0.1:$BS1/"
    ((${#fails[@]} == f0)) || return 0
    on root "chmod 755 $BS1/bs1-*; chmod 700 $BS1/keys; chmod 600 $BS1/keys/*"
    set +e
    on root "sh $BS1/bs1-adopt" >"$W/adopt.log" 2>&1
    rc=$?
    set -e
    echo "  bs1-adopt: exit $rc (adopt.log)"
    grep -E '^luks: |^bs1-adopt: |^ufw: ' "$W/adopt.log" | tail -n 12 || true
    check "bs1-adopt passes" test "$rc" = 0
    on root 'sshd -T | grep -i "^permitrootlogin"' >"$W/$n-sshd.txt" 2>&1 || true
    check "sshd -T: permitrootlogin prohibit-password/without-password (root by key only)" grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/$n-sshd.txt"
    on root ". /etc/backshot1/luks-unlock && $REC_FIELDS" >"$W/luks-record.txt" 2>&1 || true
    cat "$W/luks-record.txt"
    check "the record: family A (attended), dracut, no volume own, GRUB's reason" grep -qE "$(want_family_a "$uuid")" "$W/luks-record.txt"
    on root 'cat /etc/crypttab' >"$W/crypttab.adopted" 2>&1 || true
    check "crypttab as the installer wrote it: luks-<R>, none, luks" \
        sh -c 'cmp -s "$1" "$2" && test "$(grep -cv "^#" "$2")" = 1 && grep -v "^#" "$2" | grep -qE "$3"' sh \
            "$W/crypttab.installed" "$W/crypttab.adopted" "$(want_crypttab "$uuid")"
    on root "$ADOPT_FILES" >"$W/adopt-files.txt" || true
    set +e
    on root "sh $BS1/bs1-adopt" >"$W/adopt-2.log" 2>&1
    rc=$?
    set -e
    on root "$ADOPT_FILES" >"$W/adopt-files-2.txt" || true
    check "a second bs1-adopt passes and changes nothing" sh -c "test $rc = 0 && cmp -s '$W/adopt-files.txt' '$W/adopt-files-2.txt'"
    check "the passphrase is in neither adopt log" sh -c "! grep -qaF -f '$PASS' '$W/adopt.log' '$W/adopt-2.log'"
}

# booted NAME: a boot's checks (facts in WORK_DIR/NAME-facts.txt).
booted() {
    local n=$1 cur
    ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/$n-state.txt" 2>&1 || true
    on root 'systemctl --failed --no-legend --plain' >"$W/$n-failed.txt" 2>&1 || true
    on root 'efibootmgr -v | grep -Ev "^ +(dp|data):"; findmnt -R /; cat /etc/crypttab /proc/cmdline; swapon --show;
             journalctl -b -o cat | grep -iE "passphrase|cryptsetup|crypto_keyfile" | head -n 20' >"$W/$n-facts.txt" 2>&1 || true
    check "the boot finished: $(cat "$W/$n-state.txt")" grep -qxE 'running|degraded' "$W/$n-state.txt"
    check "no unit failed: $(tr '\n' ' ' <"$W/$n-failed.txt")" test ! -s "$W/$n-failed.txt"
    check "/ is subvol /@ on /dev/mapper/luks-$uuid; the swap file the only swap" \
        on root "findmnt -no SOURCE / | grep -qx '/dev/mapper/luks-$uuid\[/@\]' && test \"\$(swapon --show=NAME --noheadings --raw)\" = /swap/swapfile"
    check "GRUB asked for the passphrase on the console" grep -qaiE 'enter passphrase for' "$W/console-$n.log"
    check "GRUB opened the volume, then the typer typed at the initramfs's prompt" \
        sh -c "grep -qaE 'Slot.{0,8}opened' '$W/console-$n.log' && grep -q 'typer: GRUB.s unlock seen' '$W/typer-$n.log'"
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, \\EFI\\$EFI_ID\\grubx64.efi" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qi '$NV_RE'"
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    if [[ -n $GUEST_OUT ]]; then
        echo "== mamba: the disk alone (HoltTest's guest), from NVRAM, the passphrase typed at GRUB and at the initramfs"
        vm mamba - typed
    else
        echo "== mamba: the disk and $BIG, from NVRAM, the passphrase typed at GRUB and at the initramfs"
        vm mamba drive typed
    fi
    typer mamba
    shots mamba 30 60 90 150 300
    if wait_ssh root 900; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        volumes
        booted mamba
        on root "R=$ROOTP; "'cat /etc/os-release; hostname; systemctl is-enabled sshd.socket avahi-daemon.service NetworkManager.service ufw.service snapper-cleanup.timer;
                 findmnt -R /; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE; cat /etc/fstab /etc/crypttab;
                 cryptsetup luksDump $R | grep -E "^(Version|Cipher|Hash|MK bits|Payload)|^Key Slot";
                 ls -la / /boot /crypto_keyfile.bin /swap; find /boot/efi -type f | sort; grep -E "^GRUB_" /etc/default/grub;
                 grep -E "^\s*(menuentry|submenu|cryptomount|set lang)" /boot/grub/grub.cfg; cat /proc/cmdline;
                 lsinitrd /boot/initramfs-$(uname -r).img | grep -E "crypto_keyfile|crypttab"; lsinitrd -f etc/crypttab /boot/initramfs-$(uname -r).img;
                 id tester; ls -la /home/tester /home/tester/.config/autostart; grep -E "^\[|Session|User=" /etc/sddm.conf;
                 cat /etc/locale.conf /etc/vconsole.conf /etc/default/keyboard /etc/timezone; readlink /etc/localtime;
                 btrfs subvolume list /; snapper --no-dbus -c root list; lsattr /swap/swapfile; ufw status verbose;
                 systemctl list-unit-files --state=enabled --no-legend | head -n 80' >"$W/mamba-facts-2.txt" 2>&1 || true
        cat "$W/mamba-facts-2.txt" >>"$W/mamba-facts.txt"
        check "it is openmamba 2026.11" sh -c "grep -qx 'ID=openmamba' '$W/mamba-facts.txt' && grep -qx 'VERSION_ID=\"2026.11\"' '$W/mamba-facts.txt'"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "sshd.socket, avahi-daemon, NetworkManager, ufw and snapper-cleanup.timer are enabled" \
            on root 'for u in sshd.socket avahi-daemon.service NetworkManager.service ufw.service snapper-cleanup.timer; do systemctl is-enabled -q $u || exit 1; done'
        check "btrfs on luks-<R>: LUKS1, GPT name root, two key slots, the key file opens it" \
            on root "d=$ROOTP; "'test "$(findmnt -no FSTYPE /)" = btrfs && test "$(lsblk -dno PARTLABEL $d)" = root &&
                     test -z "$(blkid -s LABEL -o value /dev/mapper/luks-$(cryptsetup luksUUID $d))" &&
                     test "$(cryptsetup luksDump $d | sed -n "s/^Version:\s*//p")" = 1 &&
                     test "$(cryptsetup luksDump $d | grep -c "^Key Slot [0-7]: ENABLED")" = 2 &&
                     cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin $d'
        check "the subvolumes: / @, /home @home, /var/cache @cache, /var/log @log, /.snapshots @snapshots, /swap @swap" \
            on root 'for e in /:/@ /home:/@home /var/cache:/@cache /var/log:/@log /.snapshots:/@snapshots /swap:/@swap; do
                         findmnt -no SOURCE "${e%%:*}" | grep -q "\[${e#*:}\]\$" || exit 1; done'
        check "the ESP is vfat at /boot/efi (GPT p1, name EFI, 300 MiB at 2 MiB); p2 at 618496 ends at the 4 KiB boundary at or before the end less 67 sectors; two partitions" \
            on root "k=$TDEV p=$PART; "'test "$(findmnt -no FSTYPE /boot/efi)" = vfat && test "$(findmnt -no SOURCE /boot/efi)" = /dev/${p}1 &&
                     test "$(lsblk -dno PARTLABEL /dev/${p}1)" = EFI && test ! -e /sys/class/block/${p}3 &&
                     test "$(cat /sys/class/block/${p}1/start)" = 4096 && test "$(cat /sys/class/block/${p}1/size)" = 614400 &&
                     n=$(cat /sys/class/block/$k/size) && s=$(cat /sys/class/block/${p}2/start) && z=$(cat /sys/class/block/${p}2/size) &&
                     e=$((n - 67)) && e=$((e - (e + 1) % 8)) && test $((s + z - 1)) = $e && test "$s" = 618496'
        # /tmp: fstab's line, a tmpfs, only when the stick saw an SSD (the
        # fstab module's rule; NVMe always is one).
        if [[ $ssd == yes ]]; then
            check "/tmp a tmpfs" on root 'test "$(findmnt -no FSTYPE /tmp)" = tmpfs'
            tmp_lines=9 tmp_test="grep -qE '^tmpfs +/tmp +tmpfs +defaults,noatime,mode=1777 +0 0$' /etc/fstab" tmp_said="/tmp tmpfs"
        else
            tmp_lines=8 tmp_test="! grep -qE '^\S+ +/tmp ' /etc/fstab" tmp_said="no /tmp (not an SSD)"
        fi
        check "fstab: the ESP check 2, six btrfs subvolume lines, the swap file, $tmp_said" \
            on root "test \"\$(grep -cv '^#' /etc/fstab)\" = $tmp_lines &&
                     grep -qE '^UUID=\S+ +/boot/efi +vfat +defaults,umask=0077 +0 2$' /etc/fstab &&
                     grep -qE '^/dev/mapper/luks-$uuid +/ +btrfs +subvol=/@,defaults,compress=zstd:1 +0 0$' /etc/fstab &&
                     grep -qE '^/dev/mapper/luks-$uuid +/swap +btrfs +subvol=/@swap,defaults,noatime +0 0$' /etc/fstab &&
                     grep -qE '^/swap/swapfile +swap +swap +defaults +0 0$' /etc/fstab &&
                     $tmp_test"
        check "the swap file: 512 MiB, 600, no copy-on-write, no compression" \
            on root 'test "$(stat -c %a.%s /swap/swapfile)" = 600.536870912 && lsattr /swap/swapfile | cut -d" " -f1 | grep -q C &&
                     lsattr /swap/swapfile | cut -d" " -f1 | grep -q m'
        check "crypttab: the volume, none, luks; /crypto_keyfile.bin (600, 2048 bytes)" \
            on root "test \"\$(grep -cv '^#' /etc/crypttab)\" = 1 && grep -qE '$(want_crypttab "$uuid")' /etc/crypttab &&
                     test \"\$(stat -c %a.%s /crypto_keyfile.bin)\" = 600.2048"
        check "GRUB: quiet rd.luks.uuid= splash, GRUB_ENABLE_CRYPTODISK=y, GRUB_SAVEDEFAULT=false, GRUB_DISTRIBUTOR 'openmamba'; cryptomount; no other system listed" \
            on root "grep -qx \"GRUB_CMDLINE_LINUX_DEFAULT='quiet rd.luks.uuid=$uuid splash'\" /etc/default/grub &&
                     grep -qx GRUB_ENABLE_CRYPTODISK=y /etc/default/grub && grep -qx GRUB_SAVEDEFAULT=false /etc/default/grub &&
                     grep -qx \"GRUB_DISTRIBUTOR='openmamba'\" /etc/default/grub &&
                     grep -qE '^\s*cryptomount -u ' /boot/grub/grub.cfg && ! grep -q '(on /dev/' /boot/grub/grub.cfg && grep -q 'rd.luks.uuid=$uuid' /proc/cmdline"
        check "the ESP: EFI/$EFI_ID/grubx64.efi, its copy as EFI/boot/bootx64.efi, no shim" \
            on root "e='/boot/efi/EFI/$EFI_ID' && test -s \"\$e/grubx64.efi\" &&
                     test \"\$(sha256sum <\"\$e/grubx64.efi\")\" = \"\$(sha256sum </boot/efi/EFI/boot/bootx64.efi)\" &&
                     test -z \"\$(find /boot/efi -iname 'shim*' -o -iname 'mm*.efi')\""
        check "the initramfs /boot/initramfs-K.img: the key file, dracut -H's crypttab: $(want_initrd_crypttab "$uuid")" \
            on root 'i=/boot/initramfs-$(uname -r).img && l=$(lsinitrd "$i") && grep -qE "(^|\s)crypto_keyfile\.bin$" <<<"$l" &&
                     grep -qE "(^|\s)etc/crypttab$" <<<"$l" && test "$(lsinitrd -f etc/crypttab "$i")" = "'"$(want_initrd_crypttab "$uuid")"'"'
        check "no installer or live user left: no calamares, livecd-tools, live-user-environment, liveuser; sddm logs tester in (plasma)" \
            on root '! rpm -q calamares >/dev/null && ! rpm -q livecd-tools >/dev/null && ! rpm -q live-user-environment >/dev/null &&
                     ! getent passwd liveuser >/dev/null && test ! -e /home/liveuser &&
                     grep -qx User=tester /etc/sddm.conf && grep -qx Session=plasma /etc/sddm.conf'
        check "the user tester (users.conf's groups), /home/tester 711 tester:users, its password in /root/tester-password (600); root's and its hashes by the same method, salted apart" \
            on root 'g=" $(id -nG tester) " && for x in users lp video filesharing sysadmin lpadmin audio systemd-journal; do case $g in *" $x "*) ;; *) exit 1 ;; esac; done &&
                     test "$(stat -c %a.%U.%G /home/tester)" = 711.tester.users && test "$(stat -c %a /root/tester-password)" = 600 &&
                     a=$(getent shadow tester | cut -d: -f2) && b=$(getent shadow root | cut -d: -f2) &&
                     case $a in "\$"?*"\$"*) ;; *) exit 1 ;; esac && test "$a" != "$b" && test "$(cut -d"\$" -f2 <<<"$a")" = "$(cut -d"\$" -f2 <<<"$b")"'
        # openmamba-postinstall's chmod 0755 / holds only until the first
        # boot: systemd's tmpfiles.d/root.conf (z / 555) sets / back to 555
        # at every boot (the bootstrap checks the 755 at the install's end).
        check "/ is 555 at boot (openmamba-postinstall's 755 undone by systemd-tmpfiles)" on root 'test "$(stat -c %a.%U.%G /)" = 555.root.root'
        check "systemd's tmpfiles.d/root.conf: z / 555" on root 'grep -qxE "z +/ +555 +- +- +-" /usr/lib/tmpfiles.d/root.conf'
        check "snapper's config root: 640 root:root" on root 'test "$(stat -c %a.%U.%G /etc/snapper/configs/root)" = 640.root.root'
        check "snapper's config root: SYNC_ACL yes, ALLOW_GROUPS sysadmin (the template's)" \
            on root 'grep -qx "SYNC_ACL=\"yes\"" /etc/snapper/configs/root && grep -qx "ALLOW_GROUPS=\"sysadmin\"" /etc/snapper/configs/root'
        check "/etc/sysconfig/snapper: SNAPPER_CONFIGS=\"root\"" on root 'grep -qx "SNAPPER_CONFIGS=\"root\"" /etc/sysconfig/snapper'
        check "/.snapshots 750 root:root" on root 'test "$(stat -c %a.%U.%G /.snapshots)" = 750.root.root'
        # snapper syncs it (SYNC_ACL): the group sysadmin r-x, the mask r-x.
        check "/.snapshots' ACL: snapper's, group:sysadmin r-x" \
            test "$(on root 'python3 -I - /.snapshots' <<<"$ACL_PY")" = "user::rwx,group::r-x,group:sysadmin:r-x,mask::r-x,other::---"
        # snapper 0.13's --no-dbus table: │ between the columns (| in a
        # locale that isn't UTF-8); # Type Pre# Date User Cleanup Description Userdata.
        check "snapper's snapshot 1: single, by root, no cleanup, \"after installation\", important=yes" \
            on root 'snapper --no-dbus -c root list | grep -qE "^1 +(│|\|) single +(│|\|) +(│|\|) .+ (│|\|) root +(│|\|) +(│|\|) after installation +(│|\|) important=yes\$"'
        check "ufw is on and lets in 22/tcp" on root 'ufw status | grep -q "^Status: active" && ufw status | grep -qE "^22/tcp +ALLOW"'
        check "the passphrase is in no file of /etc, /root or /boot" no_leak /etc /root /boot
        if [[ -z $GUEST_OUT ]]; then
            echo "== mamba: BackShot1's bs1-adopt, twice"
            adopt mamba
            on root "umount $B" || true
        fi
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the installed disk never answered on SSH (console-mamba.log, typer-mamba.log, screen-mamba-*.png)"
        fails+=(mamba-boot)
    fi
    vm_kill
    unpass
fi

if ((${#fails[@]} == 0)) && [[ -n $GUEST_OUT ]]; then
    # HoltTest's guest: the disk as that boot left it (powered off by
    # systemd), and the store it booted from.
    echo "== guest: $GUEST_OUT"
    check "the installed system powered itself off (a clean disk to copy)" test "$off_clean" = 1
    if command -v virt-fw-vars >/dev/null; then
        check "the store has \"$EFI_ID\" for \\EFI\\$EFI_ID\\grubx64.efi on a partition (ht1.sh's GV_ENTRY)" \
            sh -c "virt-fw-vars -i '$W/vars.fd' --print 2>/dev/null | grep -E '^Boot[0-9A-F]{4} .*devpath=Partition\(' | grep -F 'title=\"$EFI_ID\"' | grep -qi 'devpath=Partition(.*$NV_RE'"
    else
        echo "  note  no virt-fw-vars here: the store's entry not read back (the boot above came through it)"
    fi
    ((${#fails[@]})) ||
        check "the guest's folder is made (NAME.qcow2, uefi-vars.fd, vm-run-options, id_ed25519, luks-passphrase)" \
            guest_dir "$INTERNAL" "$W/vars.fd" "$K" "$PASS" "$GUEST_OUT"
fi

if ((${#fails[@]} == 0)) && [[ -z $GUEST_OUT ]]; then
    echo "== mamba-nodrive: the disk alone, the passphrase typed at GRUB and at the initramfs"
    t0=$SECONDS
    vm mamba-nodrive - typed
    typer mamba-nodrive
    shots mamba-nodrive 30 60 90 150 300
    if wait_ssh root 900; then
        typer_stop
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed"
        volumes
        booted mamba-nodrive
        on root 'mkdir -p -m 700 /run/bs1-check' || true
        timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/ || true
        on root 'bash /run/bs1-check/bs1-verify --unlock' >"$W/unlock-nodrive.txt" 2>&1 || true
        cat "$W/unlock-nodrive.txt"
        check "bs1-verify --unlock: UNLOCK=attended" grep -qx UNLOCK=attended "$W/unlock-nodrive.txt"
        check "the passphrase is in no file of /etc, /root, /var/log or /boot" no_leak /etc /root /var/log /boot
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the disk alone never answered on SSH with the passphrase typed (console-mamba-nodrive.log, typer-mamba-nodrive.log, screen-mamba-nodrive-*.png)"
        fails+=(mamba-nodrive-boot)
    fi
    vm_kill
    unpass
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
# A pass deletes the bulk (and the copies of the keys and the ISO on the fake
# drive): the stick's copy and its overlay, the fake mybig512, the internal
# disk (GUEST_OUT's folder has its copy).
rm -f "$W/$BIG.raw" "$INTERNAL" "$W/stick.qcow2" "$W/stick.img"
echo PASS
