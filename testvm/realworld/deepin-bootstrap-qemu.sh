#!/usr/bin/env bash
# Rehearse deepin-bootstrap.sh end to end in QEMU: the rescue stick installs
# deepin 25.3.0 onto a blank NVMe disk with deepin's own installer backend
# and its "full disk encryption" (--luks), from the ISO on a fake mybig512;
# then that disk boots GRUB (shim) by the NVRAM entry the installer made, the
# passphrase typed blind on the keyboard for usec-askpass's Plymouth prompt.
# PASSed on 2026-12-13 (run 6, b6d24066, under umask 077;
# docs/design/deepin.md).  On a KVM host, through QEMU's user
# network (the bootstrap downloads openssh-server's debs once, into the
# drive, beside the ISO):
#
#   deepin-bootstrap-qemu.sh [--plain] TEST_IMG ISO WORK_DIR [PORT]
#
# --plain installs without encryption (below); the rest is about the encrypted
# install.
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO deepin-desktop-community-25.3.0-amd64.iso (its sha256 is
# checked by deepin-bootstrap.sh).  Everything is written in WORK_DIR: the
# stick's copy (with a fresh key added by stick/add-ssh-key.sh), an 80 GiB
# NVMe disk (serial BKODEEPINTEST; deepin's installer wants 64 GiB), a fake
# mybig512 (USB, GPT, one 16 GiB XFS partition labelled mybig512, as the
# A100's), OVMF's variables, keys, console logs, screendumps.  The drive
# is staged over SSH as mybig512 is: the ISO and the script in
# backshot1/deepin/, the keys in backshot1/keys/ with a fresh
# disk-passphrase (24 lower-case letters and digits, which QEMU's sendkey
# names as themselves; no final newline, as BackShot1 keeps it).  The
# firmware is OVMF's Secure Boot build with an empty store, so Secure Boot is
# off but supported, as on the A100.  8 GiB of RAM, as the A100 has
# (the installer sizes swap from it).  The boots (PASSed up to "settled", and
# "locked", in run 6; the others, from 2026-12-14, not run yet):
#
#   rescue  the stick, the blank disk and the drive: deepin-bootstrap.sh
#           --luks, under umask 077 (as x13's caller had, whose install was
#           unusable); then nothing of the disk or /run/bko-deepin still mounted
#           in any process's mount namespace, no LUKS mapping or VG left
#           active, no loop device the stick didn't have before, the
#           stick's own swap on again, an NVRAM entry for
#           \EFI\deepin\shimx64.efi, the passphrase in none of the logs
#           (bootstrap.log, which after a failed hook also has the mounts and
#           the disk as they were; the console's; the stick's journal,
#           journal-rescue.log), and the drive unmounts
#   deepin  the disk and the drive, from NVRAM, the passphrase typed on the
#           keyboard (omarchy/type-luks-passphrase.py) until root's SSH
#           answers with the fixed host key.  Then: the installer's first
#           boot work ended (deepin-installer-extra.service), the boot
#           finished with no failed unit (but the one deepin's own deploy
#           leaves, only_deepins_mask below), dbus, NetworkManager, logind and
#           the display manager (lightdm) active, programs run as uid 65534,
#           the firmware booted
#           \EFI\deepin\shimx64.efi,
#           os-release ID=deepin, the host name, /run/ostree-booted (the
#           marker bko-holt's ostree::detect reads), the layout (p3 LUKS2
#           labelled System with the usec-full-crypt token, luks_crypt0, one
#           VG on luks_crypt0 with the LVs SWAP, Roota and _dde_data in that
#           order, root=UUID= on the command line Roota's and Roota mounted
#           at /, persistent_uuid.conf's UUID _dde_data's and /persistent
#           mounted from it),
#           crypttab's one line, sshd and avahi enabled, the installer's
#           services off, the passphrase in no file of /etc, /root, /var/log,
#           /boot, /persistent/overlay or the ostree repos, and what
#           BackShot1's bs1-verify --unlock and the journal's lines about
#           usec-askpass and luks_crypt0 say (written down, not checked:
#           bs1-luks has no deepin family yet, see the design note)
#   settled the same again, typed: every check once more, and no failed unit
#           at all.  This is the system a backup would see: the first boot
#           wrote the initrds again, purged the installer and deployed.  Then
#           it waits for deepin-immutable-cleanup.service (5 minutes after
#           the kernel's start) to have run and ended, as x13's second boot
#           saw, and keeps the system's state (state-settled.log: the
#           deployments, grub.cfg, every file of /boot)
#   later   a third typed boot, the same checks: the state is the settled
#           boot's, and still is once the cleanup job has run again (does a
#           later boot make a new deployment by itself?)
#
# Then four experiments, "answers" to the design note's open questions (the
# plan's item 12).  Each runs on its own copy of the disk (a qcow2 overlay on
# it, which takes the writes) and of the NVRAM, so none sees another's
# changes, and each says PASS or FAIL for itself at the end, whatever the
# others did:
#
#   rollback  a typed boot, where `grub-reboot N` names the entry "Rollback to
#           ..."; the typed boot of that entry (kernel and initrd of
#           /boot/immutable/ID, ID's overlays, its own /var overlay), next_entry
#           spent; then a typed boot with nothing chosen, which must be the
#           default again with the state unchanged.  By grub-reboot since it is
#           what deepin's own "admin rollback" runs: it writes next_entry into
#           grubenv only, and GRUB (00_header's lines in grub.cfg) clears it as
#           it reads it.  Not by the menu: deepin's GRUB draws it with gfxterm
#           and has no serial terminal, so console-keys.py would see nothing,
#           and keys sent blind into its 5 s would be a guess
#   key     a typed boot, where BackShot1's keyscript (bs1-unlock-key, family
#           D's files, written here by hand: bs1-adopt isn't asked) takes
#           usec-askpass's place in crypttab, reading the key from the drive,
#           and deepin's own update-initramfs (the wrapper) remakes the
#           initrds; then a boot with the drive and nothing typed, which must
#           answer on SSH by itself (if it doesn't, the passphrase is typed
#           then, to see whether the prompt is there); then one without the
#           drive, typed at the keyscript's own prompt
#   token   a typed boot, where the LUKS2 token usec-full-crypt is removed;
#           then a typed boot without it, as after a restore that made the
#           LUKS volume anew
#   locked  nothing typed, usec-askpass: no SSH while QEMU runs for
#           the typed boots' time to SSH plus 2 minutes (at least 240 s), so
#           the disk waits for its passphrase and the typed boots'
#           unlock came from the typing (the screens show the prompt)
#
# All of those run whenever the first typed boot answered on SSH, whatever
# its checks said.  Of each typed boot, facts-NAME.log has the facts read there
# and journal-NAME.log its journal; state-*.log the states compared.  Outside
# the experiments' copies all that is read-only on the system.
# EXPERIMENTS="rollback key" runs those only (default: all four; "" none).
#
# GUEST_OUT=DIR also makes DIR, a GUEST_DIR for BackShot1's own rehearsal
# (backshot1/bs1-qemu.py; DIR's name is the guest's): a copy of the disk as
# the "later" boot left it, its NVRAM, root's key, the passphrase.  Then:
#
#   bs1-qemu.py TEST_IMG DIR TOOLS_DIR WORK --luks-typed --luks-monitor
#
# under `cmp-run.sh --reserve-ssd 45 8` with WORK on /bkoscratch (estimates:
# QEMU's 6 GiB; the repository, the restored disk and the stick), an hour;
# and for the hands-free one, once the "key" answer is PASS, the same with
# --deepin-unlock.
#
# This script itself does no backup, restore or verify, and runs no bs1-adopt.
#
# --plain (not run yet) is deepin's "full disk" install without encryption:
# deepin-bootstrap.sh without --luks, so no LUKS and no LVM either; SWAP, Roota
# and _dde_data are the partitions p3 to p5 (docs/design/deepin.md, "The
# layout").  No passphrase is made, put on the drive, typed or kept, and the
# boots come up by themselves.  The same boots (deepin, settled, later) and
# their checks, but for the layout's (plain_layout below: those five
# partitions and nothing on them, root= and persistent_uuid.conf by p4's and
# p5's UUIDs, fstab's swap p3, no line in crypttab) and without what is about
# the passphrase (its leaks, bs1-verify --unlock); the same rollback
# experiment.  key, token and locked are about the LUKS volume: the answers
# say they were skipped.  GUEST_OUT's folder has no luks-passphrase, which is
# how deepin-stick-qemu.py --plain-guest wants it, and its name has to begin
# with "deepin" (bs1-qemu.py gives only such a guest the virtio-vga it was
# installed on; without --luks-typed and --luks-monitor for this one).  Some
# 35 minutes (run 7, with all the experiments, took 43).
#
# DISK_DIR=DIR puts the NVMe disk's image in DIR (a cool disk) where a small
# host's RAM disk can't hold it.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh,
# where it isn't ../../stick's.  PORT (default 3013, which no other bootstrap
# rehearsal takes) must be free on 127.0.0.1; vm() checks it.
#
# Run it under `cmp-run.sh --reserve 10 16` with WEAR_TAG=deepin:rehearse,
# WORK_DIR /mnt/bko-ram/deepin-rehearse and DISK_DIR=/bkoscratch/deepin-rehearse,
# on a host `testvm/pick-host --reserve 10 16` gives (estimates: QEMU's 8 GiB
# and its overhead; in WORK_DIR the stick's copy and the fake mybig512
# holding the 7 GiB ISO; the 80G qcow2, which the install grows by some 15
# GiB, in DISK_DIR, with up to 5 GiB of the experiments' overlays, and
# GUEST_OUT's copy, another 15 GiB, where it is).  Some 50 minutes (run 6,
# without the new boots, 20).  This script can't tell whether it runs under a
# reservation.  A pass deletes the bulk (the fake drive with the ISO and the
# keys' copies, the NVMe image, the stick's copy); a failure keeps it all for
# a look: move its state to /bkoscratch/deepin-rehearse by hand.
# janitor-rules.tsv has both dirs, so put GUEST_OUT (guest/deepin25) and
# bs1-qemu.py's WORK (bs1) below the latter too.
#
# Ends with a line for each answer (PASS or FAIL); prints PASS and exits 0 if
# all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
# LUKS_ARG: deepin-bootstrap.sh's option; TYPED, BY: what the lines say of a boot.
PLAIN=no LUKS_ARG='--luks ' TYPED='typed ' BY='the passphrase typed on the keyboard'
if [[ ${1:-} == --plain ]]; then PLAIN=yes LUKS_ARG='' TYPED='' BY='no encryption, nothing typed'; shift; fi
IMG=${1:?usage: deepin-bootstrap-qemu.sh [--plain] TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-3013}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKODEEPINTEST HOST=deepintest
TDEV=nvme0n1 SIZE=80G
BIG=mybig512
B=/mnt/bs1-backup
P=$B/backshot1/deepin
KD=$B/backshot1/keys
EXPERIMENTS=${EXPERIMENTS-rollback key token locked}
GUEST_OUT=${GUEST_OUT:-}
for x in $EXPERIMENTS; do
    case $x in rollback | key | token | locked) ;; *) echo "EXPERIMENTS: no experiment $x (rollback key token locked)" >&2; exit 2 ;; esac
done
export PATH=$PATH:/usr/sbin:/sbin
fails=()
# The experiment running (empty: none), and each answer's line for the end.
EXP='' answers=()
# die WHY: ends the rehearsal; in an experiment only that one (false, for vm()).
die() {
    [[ -n ${EXP:-} ]] || { echo "deepin-bootstrap-qemu: $*" >&2; exit 1; }
    echo "  FAIL  $EXP: $*"
    fails+=("$EXP: $*")
    return 1
}
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# want_crypttab: the line generate_cryttab writes (deepin-bootstrap.sh's
# crypttab_ok has the same pattern).
want_crypttab() { echo '^luks_crypt0 UUID=[0-9a-f-]{36} +none +luks,initramfs,keyscript=/lib/usec-crypt-kit/usec-askpass$'; }

# new_loops BEFORE: the loop devices (stdin: losetup --raw -nO NAME,BACK-FILE)
# that aren't in the list BEFORE.  By comparison, not by name: the stick's
# root is itself squashfs files on loop devices, and a loop left on a layer
# whose mount is gone shows only the path inside the ISO.
new_loops() { grep -vxF -f "$1" || true; }
# no_new_loops BEFORE: none of them within 20 s (a loop device goes a moment
# after its umount, when udev lets go of it); prints those left.
no_new_loops() {
    local now left=
    for _ in $(seq 10); do
        now=$(on backotter 'sudo -n losetup --raw -nO NAME,BACK-FILE') || return 1
        left=$(new_loops "$1" <<<"$now")
        [[ -n $left ]] || return 0
        sleep 2
    done
    echo "        left: $left"
    return 1
}
# first_boot_done: waits (30 minutes at most) for the end of the installer's
# deepin-installer-extra.service on the installed system (Type=simple, so no
# boot waits for it): it writes the initrds again, purges deepin-installer
# and deploys a first backup, and a poweroff in the middle could break the
# boot entry that the locked boot tests.
first_boot_done() {
    local s=
    for _ in $(seq 180); do
        s=$(ON_TIMEOUT=30 on root 'systemctl is-active deepin-installer-extra.service' 2>/dev/null || true)
        case $s in
        inactive) return 0 ;;
        failed) break ;;
        esac
        sleep 10
    done
    echo "        it is \"$s\""
    return 1
}

# cleanup_ran: waits (20 minutes at most) until deepin-immutable-cleanup.service
# has run and ended since this boot (its timer: 5 minutes after the kernel
# started; Type=simple, "admin deploy --auto-refresh --wait-boot").
cleanup_ran() {
    local s=
    for _ in $(seq 120); do
        s=$(ON_TIMEOUT=30 on root 'systemctl show -p ActiveState,Result,ExecMainStartTimestampMonotonic,ExecMainStatus deepin-immutable-cleanup.service' 2>/dev/null | tr '\n' ' ' || true)
        if [[ $s == *ExecMainStartTimestampMonotonic=[1-9]* && $s =~ ActiveState=(inactive|failed) ]]; then
            [[ $s == *ActiveState=inactive* && $s == *Result=success* ]] && return 0
            break
        fi
        sleep 10
    done
    echo "        it is: $s"
    return 1
}
# section FILE NAME: the lines of a state file (STATE, below) under "== NAME".
section() { awk -v n="$2" '/^== / { on = ($0 == "== " n); next } on' "$1"; }
# same_state A B SECTION...: those sections of two state files are there and the
# same; prints what differs.
same_state() {
    local a=$1 b=$2 s d r=0
    shift 2
    for s in "$@"; do
        if [[ -z $(section "$a" "$s") || -z $(section "$b" "$s") ]]; then echo "        $s: not recorded"; r=1; continue; fi
        d=$(diff <(section "$a" "$s") <(section "$b" "$s")) && continue
        echo "        $s changed ($(basename "$a") <, $(basename "$b") >):"
        head -n 12 <<<"$d" | cut -c1-220 | sed 's/^/          /'
        r=1
    done
    return $r
}
# guest_out_ok DIR: DIR can be made a guest's folder: a plain guest name,
# and neither DIR nor DIR.part there yet.
guest_out_ok() {
    [[ $(basename "$1") =~ ^[a-z0-9][a-z0-9._-]*$ ]] || { echo "GUEST_OUT $1: its name isn't a plain guest name" >&2; return 1; }
    [[ ! -e $1 && ! -L $1 ]] || { echo "GUEST_OUT $1 exists already: move it away first" >&2; return 1; }
    [[ ! -e $1.part && ! -L $1.part ]] || { echo "GUEST_OUT: $1.part is left from an earlier run: remove it first" >&2; return 1; }
}
# guest_dir DISK VARS KEYS PASS DIR: the guest's folder DIR, as
# alma-bootstrap-qemu.sh's, made in DIR.part, then renamed.  --guest-vars with
# no --no-secure-boot keeps it on the firmware it was installed on, OVMF's
# Secure Boot build (its store has no keys, so Secure Boot stays off).  PASS
# is empty for a system without encryption: no luks-passphrase then.
guest_dir() {
    local disk=$1 vars=$2 keys=$3 pass=$4 out=$5 tmp name
    name=$(basename "$out") tmp=$out.part
    guest_out_ok "$out" || return 1
    mkdir -p "$(dirname "$out")" && mkdir -m 755 "$tmp" || return 1
    qemu-img convert -O qcow2 "$disk" "$tmp/$name.qcow2" &&
        install -m 644 "$vars" "$tmp/uefi-vars.fd" &&
        echo "--uefi --guest-vars uefi-vars.fd --memory 4096" >"$tmp/vm-run-options" &&
        install -m 600 "$keys/id_ed25519" "$tmp/id_ed25519" &&
        install -m 644 "$keys/id_ed25519.pub" "$tmp/id_ed25519.pub" &&
        { [[ -z $pass ]] || install -m 600 "$pass" "$tmp/luks-passphrase"; } &&
        mv "$tmp" "$out"
}

if [[ -n $GUEST_OUT ]]; then
    [[ $GUEST_OUT == /* ]] || GUEST_OUT=$PWD/$GUEST_OUT
    guest_out_ok "$GUEST_OUT" || exit 1
    [[ $PLAIN == no || $(basename "$GUEST_OUT") == deepin* ]] ||
        { echo "GUEST_OUT $GUEST_OUT: its name has to begin with deepin (bs1-qemu.py's virtio-vga)" >&2; exit 1; }
fi
mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -p -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C deepin-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@deepin-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'deepin-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
PASS=
if [[ $PLAIN == no ]]; then
    PASS=$K/disk-passphrase
    (umask 077; openssl rand -base64 64 | tr -dc 'a-z0-9' | head -c 24 >"$PASS")
    [[ $(wc -c <"$PASS") -eq 24 ]] || die "a short passphrase came out of openssl; run again"
fi

cp "$IMG" "$W/stick.img"
"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}" --host-key "$K/ssh_host_ed25519_key" "$W/stick.img" "$K/id_ed25519.pub" >/dev/null
qemu-img create -q -f qcow2 -F raw -b "$W/stick.img" "$W/stick.qcow2" 16G
D=${DISK_DIR:-$W}
mkdir -p "$D"
D=$(cd "$D" && pwd)
INTERNAL=$D/internal.qcow2
rm -f "$INTERNAL" "$D"/disk-*.qcow2 "$W"/vars-*.fd
qemu-img create -q -f qcow2 "$INTERNAL" "$SIZE"
cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"
# The fake mybig512: GPT, one 16 GiB XFS partition labelled mybig512 at 1
# MiB (made apart and copied in: mkfs.xfs has no offset), empty until staged.
rm -rf "$W/$BIG.raw" "$W/$BIG.part"
truncate -s 16G "$W/$BIG.part"
mkfs.xfs -q -L "$BIG" "$W/$BIG.part"
truncate -s 16386M "$W/$BIG.raw"
sfdisk -q --label gpt "$W/$BIG.raw" <<<"start=2048,size=33554432,type=L"
dd if="$W/$BIG.part" of="$W/$BIG.raw" bs=1M seek=1 conv=notrunc,sparse status=none
rm -f "$W/$BIG.part"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=deepin-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=deepin-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900).
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
boot_s=0
# The disk and the NVRAM vm() boots: the installed ones, or, after fork NAME,
# copies of them (the disk's an overlay on it: it isn't written again while
# any overlay is used).
DISK=$INTERNAL VARS=$W/vars.fd
fork() {
    DISK=$D/disk-$1.qcow2 VARS=$W/vars-$1.fd
    rm -f "$DISK"
    qemu-img create -q -f qcow2 -F qcow2 -b "$INTERNAL" "$DISK" && cp "$W/vars.fd" "$VARS"
}
vm() {      # vm NAME [rescue|drive|-]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$DISK" -device "nvme,drive=internal,serial=$SERIAL")
    local big=(-drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512")
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    case ${2:-} in
    rescue) d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1" "${big[@]}") ;;
    drive) d+=("${big[@]}") ;;
    esac
    rm -f "$W/monitor-$1.sock" "$W/qmp-$1.sock"
    # SO_REUSEADDR: the last boot's TIME_WAIT sockets on the port (its ssh
    # sessions through the forward) are no conflict, as they are none to
    # QEMU's forward; a listening socket (another VM's forward) still is.
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$PORT" 2>/dev/null ||
        die "127.0.0.1:$PORT is taken (another session's VM?): give another PORT" || return 1
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none \
        -monitor "unix:$W/monitor-$1.sock,server,nowait" -qmp "unix:$W/qmp-$1.sock,server,nowait" \
        "${fw[@]}" -drive "if=pflash,format=raw,unit=1,file=$VARS" \
        -device qemu-xhci,id=usb -device virtio-rng-pci -device virtio-vga "${d[@]}" \
        -netdev "user,id=n,hostfwd=tcp:127.0.0.1:$PORT-:22" -device virtio-net-pci,netdev=n \
        -serial "file:$W/console-$1.log" </dev/null >"$W/qemu-$1.log" 2>&1 &
    qemu_pid=$!
}
wait_ssh() {     # wait_ssh USER SECONDS
    local end=$((SECONDS + $2))
    while ((SECONDS < end)); do
        [[ -n $qemu_pid ]] && kill -0 "$qemu_pid" 2>/dev/null || return 1
        ON_TIMEOUT=30 on "$1" true 2>/dev/null && return 0
        sleep 5
    done
    return 1
}
vm_off() {      # vm_off USER CMD: CMD powers it off; then waits, and kills only this QEMU
    ON_TIMEOUT=60 on "$1" "$2" >/dev/null 2>&1 || true
    for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
    vm_kill
}
vm_kill() {
    typer_stop
    shots_stop
    [[ -n $qemu_pid ]] || return 0
    if kill -0 "$qemu_pid" 2>/dev/null; then
        kill "$qemu_pid" 2>/dev/null || true
        for _ in $(seq 70); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
        kill -9 "$qemu_pid" 2>/dev/null || true
    fi
    wait "$qemu_pid" 2>/dev/null || true
    qemu_pid=
}
# typer NAME DELAY...: the passphrase and Enter typed on the keyboard after
# each DELAY s (usec-askpass asks through Plymouth; nothing says when).
typer_pid=
typer() {
    local n=$1; shift
    python3 "$HERE/../omarchy/type-luks-passphrase.py" "$W/monitor-$n.sock" "$PASS" "$@" >"$W/typer-$n.log" 2>&1 &
    typer_pid=$!
}
typer_stop() { [[ -z $typer_pid ]] || kill "$typer_pid" 2>/dev/null || true; typer_pid=; }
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
# no_leak DIR...: the passphrase (sent on ssh's stdin) in no file under DIRs.
no_leak() {
    local out
    out=$(on root "grep -rlaF -f /dev/stdin $* 2>/dev/null" <"$PASS" || true)
    [[ -z $out ]] || echo "        in: $out"
    [[ -z $out ]]
}
# only_deepins_mask FILE: FILE ("systemctl --failed --plain --no-legend") has
# no failed unit, or only deepin-immutable-cleanup.timer, masked.  That one is
# deepin's own: every "deepin-immutable-ctl admin deploy --backup", which
# deepin-installer-extra ends with on any install, first runs "systemctl mask
# --runtime deepin-immutable-cleanup.timer" and never unmasks it, and the
# running timer then counts as failed.  The mask is in /run, so the next boot
# has neither (the settled boot's check).
only_deepins_mask() {
    ! awk '{ $1 = $1 } NF && $0 !~ /^deepin-immutable-cleanup\.timer masked failed failed( |$)/' "$1" | grep -q .
}
# facts: what the booted system shows, for the design note's unknowns.  It only
# reads: no touch, no apt-get (deepin's is a wrapper that enters
# deepin-immutable-ctl; apt-get.real -s, with no cache written, isn't), and
# access(2) says whether /usr can be written.
FACTS='r() { echo "--- $*"; "$@" 2>&1; }
r cat /usr/lib/os-release; r cat /proc/cmdline; r cat /etc/fstab; r cat /etc/crypttab; r hostname
echo "--- efibootmgr"; efibootmgr -v | grep -Ev "^ +(dp|data):"
r findmnt -R / -o TARGET,SOURCE,FSTYPE,OPTIONS
r lsblk -o NAME,SIZE,TYPE,FSTYPE,FSVER,LABEL,PARTLABEL,UUID
echo "--- luksDump"; cryptsetup luksDump /dev/nvme0n1p3 | grep -E "^(Version|Label)|cipher:|PBKDF:|usec"
r lvs --units m; r swapon --show
r cat /usr/share/initramfs-tools/conf.d/persistent_uuid.conf
r cat /persistent/ostree/data/status.list; r deepin-immutable-ctl admin status; r deepin-immutable-ctl --immutable-status
r ls -la /boot /boot/immutable /boot/usec-crypt /run/ostree-booted /persistent /persistent/overlay/data
echo "--- grub.cfg"; grep -E "^\s*(menuentry|submenu|linux|initrd)\s" /boot/grub/grub.cfg | cut -c1-400
r ls /etc/default/grub.d
for d in / /usr /etc /opt /var /usr/local /boot; do [ -w "$d" ] && echo "--- $d: writable" || echo "--- $d: read-only"; done
r stat -c "%a %U:%G %n" / /dev /etc /home /mnt /opt /proc /run /srv /sys /sysroot /tmp /usr /usr/bin /usr/local /var /var/lib /ostree /ostree/deploy/deepin/deploy /ostree/deploy/deepin/deploy/* /ostree/deploy/deepin/deploy/*/* /persistent/ostree/data /persistent/ostree/data/* /persistent/overlay/data /persistent/overlay/data/* /persistent/overlay/data/*/*
r systemctl show -p Id,ActiveState,SubState dbus.service NetworkManager.service systemd-logind.service display-manager.service
r grep -H . /sys/module/overlay/parameters/index /sys/module/overlay/parameters/metacopy /sys/module/overlay/parameters/redirect_dir
r ls -ld /var/lib/dpkg /usr/lib/dpkg/var /usr/bin/apt-get /usr/bin/apt-get.real; r readlink -f /var/lib/dpkg/status; r dpkg-query -W openssh-server deepin-immutable-ctl
echo "--- apt-get.real -s"; apt-get.real -s -o Dir::Cache::pkgcache= -o Dir::Cache::srcpkgcache= install --reinstall openssh-server 2>&1 | tail -n 8
r systemctl list-unit-files --no-pager --no-legend "lastore*" "deepin-immutable*" "deepin-installer*" "apt-daily*" ssh.service avahi-daemon.service
r systemctl list-timers --all --no-pager
r ls -la /run/systemd/system/deepin-immutable-cleanup.timer
echo "--- mount-root in the initramfs"; journalctl -b -k -o cat --no-pager | grep deepin-immutable-mount-root | cut -c1-400 | head -n 40
echo "--- the initrd"; lsinitramfs "/boot/initrd.img-$(uname -r)" | grep -E "persistent_uuid|usec|deepin-immutable|cryptroot|overlay\.ko|conf/conf\.d"
echo "--- deepin-installer-extra.log"; base64 -d /var/log/deepin-installer/deepin-installer-extra.log 2>/dev/null | grep -aiE "update-initramfs|first backup|finalize|warning|error" | cut -c1-300 | head -n 40
echo "--- TPM"; ls /dev | grep -E "tpm|tcm" || echo none
echo "--- files under /persistent written since this boot"; find /persistent -xdev -type f -newermt "@$(sed -n "s/^btime //p" /proc/stat)" 2>/dev/null | cut -d/ -f1-6 | sort | uniq -c | sort -rn | head -n 40'
[[ $PLAIN == no ]] || FACTS=$(sed '/^echo "--- luksDump"/d' <<<"$FACTS")

# luks_layout NAME: system_checks' layout: LVM on LUKS2, and crypttab.
luks_layout() {
    local n=$1
    check "$n: p3 is LUKS2 labelled System with a usec-full-crypt token, open as luks_crypt0" \
        on root 'd=/dev/nvme0n1p3; test "$(cryptsetup luksDump $d | sed -n "s/^Version:\s*//p")" = 2 &&
                 test "$(cryptsetup luksDump $d | sed -n "s/^Label:\s*//p")" = System &&
                 cryptsetup luksDump $d | grep -q usec-full-crypt && test -e /dev/mapper/luks_crypt0'
    check "$n: one VG on luks_crypt0 holds the LVs SWAP, Roota and _dde_data, in that order" \
        on root 'vg=$(pvs --noheadings -o vg_name /dev/mapper/luks_crypt0 | tr -d " ") && test -n "$vg" &&
                 test "$(lvs --noheadings -o lv_name,seg_start_pe --sort seg_start_pe "$vg" | awk "{print \$1}" | tr "\n" " ")" = "SWAP Roota _dde_data "'
    check "$n: root=UUID= is Roota's, mounted at /" \
        on root 'vg=$(pvs --noheadings -o vg_name /dev/mapper/luks_crypt0 | tr -d " ") && test -n "$vg" &&
                 r=$(blkid -o value -s UUID "/dev/$vg/Roota") && test -n "$r" && grep -qE "(^| )root=UUID=$r( |\$)" /proc/cmdline &&
                 test "$(findmnt -nro UUID,FSROOT -M /)" = "$r /"'
    # deepin-immutable-grub-generate writes no persistent= (its line is "linux
    # %s/vmlinuz-%s root=%s %s"): the installer puts the UUID in this file, the
    # initramfs-tools copy it into the initrd, and scripts/ostree there takes
    # it before any persistent= of the command line.
    check "$n: persistent_uuid.conf names _dde_data, mounted whole at /persistent" \
        on root 'vg=$(pvs --noheadings -o vg_name /dev/mapper/luks_crypt0 | tr -d " ") && test -n "$vg" &&
                 p=$(blkid -o value -s UUID "/dev/$vg/_dde_data") && test -n "$p" &&
                 test "$(cat /usr/share/initramfs-tools/conf.d/persistent_uuid.conf)" = "PERSISTENT=UUID=$p" &&
                 test "$(findmnt -nro UUID,FSROOT -M /persistent)" = "$p /"'
    on root 'cat /etc/crypttab' >"$W/crypttab.txt" 2>&1 || true
    check "$n: crypttab is luks_crypt0 UUID=... none luks,initramfs,keyscript=usec-askpass, its only line" \
        sh -c 'test "$(grep -cvE "^\s*(#|$)" "$1")" = 1 && grep -vE "^\s*(#|$)" "$1" | grep -qE "$2"' sh "$W/crypttab.txt" "$(want_crypttab)"
}
# plain_layout NAME: the same on an install without encryption:
# deepin's partitions, each a filesystem (or swap) itself.
PLAIN_DISK="${TDEV}p1 part vfat EFI
${TDEV}p2 part ext4 Boot
${TDEV}p3 part swap SWAP
${TDEV}p4 part ext4 Roota
${TDEV}p5 part ext4 _dde_data"
plain_layout() {
    local n=$1
    check "$n: the disk is p1 EFI, p2 Boot, p3 SWAP, p4 Roota and p5 _dde_data, with no LUKS volume and no LVM" \
        test "$(on root "lsblk -nro NAME,TYPE,FSTYPE,LABEL /dev/$TDEV" | awk 'NR > 1 { print $1, $2, $3, $4 }' | LC_ALL=C sort)" = "$PLAIN_DISK"
    check "$n: root=UUID= is Roota's, p4, mounted at /" \
        on root 'r=$(blkid -o value -s UUID /dev/nvme0n1p4) && test -n "$r" && grep -qE "(^| )root=UUID=$r( |\$)" /proc/cmdline &&
                 test "$(findmnt -nro UUID,FSROOT -M /)" = "$r /"'
    check "$n: persistent_uuid.conf names _dde_data, p5, mounted whole at /persistent" \
        on root 'p=$(blkid -o value -s UUID /dev/nvme0n1p5) && test -n "$p" &&
                 test "$(cat /usr/share/initramfs-tools/conf.d/persistent_uuid.conf)" = "PERSISTENT=UUID=$p" &&
                 test "$(findmnt -nro UUID,FSROOT -M /persistent)" = "$p /"'
    check "$n: fstab's one swap is SWAP, p3" \
        on root 's=$(blkid -o value -s UUID /dev/nvme0n1p3) && test -n "$s" &&
                 test "$(awk "\$1 !~ /^#/ && \$3 == \"swap\" { print \$1 }" /etc/fstab)" = "UUID=$s"'
    check "$n: crypttab has no line" on root '! grep -qvE "^\s*(#|$)" /etc/crypttab'
}

# system_checks NAME: the checks of the booted system, its facts and its
# journal, as facts-NAME.log and journal-NAME.log.
system_checks() {
    local n=$1 state cur
    state=$(ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' 2>/dev/null || true)
    on root 'systemctl --failed --no-legend --plain' >"$W/failed-$n.log" 2>&1 || echo "systemctl --failed didn't run" >>"$W/failed-$n.log"
    on root "$FACTS" >"$W/facts-$n.log" 2>&1 || true
    on root 'journalctl -b -o short-precise --no-pager' >"$W/journal-$n.log" 2>&1 || true
    check "$n: the boot finished: $state" grep -qxE 'running|degraded' <<<"$state"
    if [[ $n == deepin ]]; then
        check "$n: no unit failed but deepin's own masked timer: $(tr '\n' ' ' <"$W/failed-$n.log")" only_deepins_mask "$W/failed-$n.log"
        if [[ -s $W/failed-$n.log ]]; then
            check "$n: that mask is in /run only, gone with this boot" \
                on root 'u=deepin-immutable-cleanup.timer; test "$(readlink /run/systemd/system/$u)" = /dev/null && ! test -e /etc/systemd/system/$u && ! test -L /etc/systemd/system/$u'
        fi
    else
        check "$n: no unit failed: $(tr '\n' ' ' <"$W/failed-$n.log")" test ! -s "$W/failed-$n.log"
    fi
    # What umask 077 broke on x13.  display-manager.service is a link to
    # lightdm.service (the ISO's /etc; ddm is installed too).
    check "$n: dbus, NetworkManager, logind and the display manager are active" \
        on root 'r=0; for u in dbus NetworkManager systemd-logind display-manager; do s=$(systemctl is-active $u.service); [ "$s" = active ] || { echo "        $u.service: $s"; r=1; }; done; exit $r'
    check "$n: the display manager is lightdm" on root 'test "$(systemctl show -p Id --value display-manager.service)" = lightdm.service'
    check "$n: uid 65534 can run programs" \
        on root 'setpriv --reuid=65534 --regid=65534 --clear-groups /usr/bin/dbus-daemon --version >/dev/null'
    check "$n: the host key, root's authorized_keys and the kept hooks' log are 0600" \
        on root 'test "$(stat -c %a /etc/ssh/ssh_host_ed25519_key /root/.ssh/authorized_keys /var/log/bko-deepin-install/hooks.log | sort -u)" = 600'
    check "$n: os-release says ID=deepin" grep -qx 'ID=deepin' "$W/facts-$n.log"
    check "$n: hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
    check "$n: /run/ostree-booted is there (what ostree::detect reads)" on root 'test -e /run/ostree-booted'
    if [[ $PLAIN == yes ]]; then plain_layout "$n"; else luks_layout "$n"; fi
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "$n: the firmware booted Boot$cur, \\EFI\\deepin\\shimx64.efi" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/facts-$n.log' | grep -qi 'EFI.deepin.shimx64.efi'"
    check "$n: sshd and avahi are enabled, the installer's services aren't" \
        on root 'systemctl is-enabled -q ssh.service && systemctl is-enabled -q avahi-daemon.service &&
                 ! systemctl is-enabled -q deepin-installer.service 2>/dev/null && ! systemctl is-enabled -q deepin-installer-first-boot.service 2>/dev/null &&
                 ! systemctl is-enabled -q deepin-installer-extra.service 2>/dev/null'
    check "$n: the installed config holds no DI_CRYPT_PASSWORD" on root '! grep -qE "^DI_CRYPT_PASSWORD *= *\"?[^\" ]" /etc/deepin-installer/deepin-installer.conf'
    [[ $PLAIN == yes ]] || check "$n: the passphrase is in no file of /etc, /root, /var/log, /boot, /persistent/overlay or the ostree repos" \
        no_leak /etc /root /var/log /boot /persistent/overlay /ostree /persistent/ostree
}
# state NAME: what a deploy would change, as state-NAME.log, in sections:
# the deployments (status.list, admin status, the checkouts), grub.cfg and all
# of /boot but grubenv (no mtimes, and the ESP apart); then what may differ
# from boot to boot.
STATE='s() { echo "== $1"; }
s status.list; cat /persistent/ostree/data/status.list
s admin-status; deepin-immutable-ctl admin status
s deployments; ls -d /ostree/deploy/deepin/deploy/*.[0-9]* /persistent/ostree/data/*.[0-9]*; grep -H . /persistent/ostree/data/*.[0-9]*/config
s grub.cfg; sha256sum </boot/grub/grub.cfg; grep -E "^[[:space:]]*(menuentry|submenu|linux|initrd)[[:space:]]" /boot/grub/grub.cfg
s boot; cd /boot && { find . -xdev ! -path ./grub/grubenv \( -type f -printf "%y %m %u:%g links=%n %s %p\n" -o -printf "%y %m %u:%g %p %l\n" \) | LC_ALL=C sort
    find . -xdev -type f ! -path ./grub/grubenv -print0 | LC_ALL=C sort -z | xargs -0 sha256sum; }
s grubenv; grub-editenv /boot/grub/grubenv list
s booted; deepin-immutable-ctl admin status -d booted
s layers; ls -d /persistent/overlay/data/* /persistent/overlay/data/*/*
s sizes; du -sm /persistent/overlay/data/*/* 2>/dev/null
s flags; ls -la /persistent/ostree/data/*.[0-9]*/ | grep -v checkout; cat /etc/deepin-immutable-ctl/writable.json
s history; tail -n 20 /var/log/deepin-immutable-ctl/history.log'
SAME="status.list admin-status deployments grub.cfg boot"
state() { on root "$STATE" >"$W/state-$1.log" 2>&1 || true; }
# typed_boot NAME [rescue|drive|- [DELAY...]]: the disk and the drive (or what
# vm() makes of the second word) from NVRAM, the passphrase typed (after each
# DELAY s; with --plain nothing is typed); fails if root's SSH doesn't answer.
typed_boot() {
    local n=$1 t=$SECONDS with=${2:-drive} at
    shift; [[ $# -eq 0 ]] || shift
    at=("$@"); [[ $# -gt 0 ]] || at=(20 30 40 55 70 90 120 160 200)
    vm "$n" "$with" || return 1
    [[ $PLAIN == yes ]] || typer "$n" "${at[@]}"
    shots "$n" 20 45 90 150 240
    if ! wait_ssh root 900; then
        echo "  FAIL  $n: the installed disk never answered on SSH (console-$n.log, screen-$n-*.png, typer-$n.log)"
        fails+=("$n-boot")
        return 1
    fi
    typer_stop
    t=$((SECONDS - t))
    ((t <= boot_s)) || boot_s=$t
    echo "  ok    $n: root's SSH, with the fixed host key, $t s after power-on"
}
# experiment NAME WHAT: x_NAME on its own copy of the disk; its answer is FAIL
# if any check of it failed, and the next one runs either way (called by `||`,
# which also keeps errexit out of x_NAME).
experiment() {
    local n=$1 what=$2 f0=${#fails[@]} r=PASS
    [[ " $EXPERIMENTS " == *" $n "* ]] || { answers+=("$n: not run (EXPERIMENTS)"); return 0; }
    if [[ $PLAIN == yes && $n != rollback ]]; then answers+=("$n: skipped (--plain: there is no LUKS volume)"); return 0; fi
    echo "== $n: $what"
    EXP=$n NOTE=
    if fork "$n"; then "x_$n" || check "$n: it ran to its end" false
    else check "$n: a copy of the disk" false
    fi
    vm_kill
    EXP=
    ((${#fails[@]} == f0)) || r=FAIL
    answers+=("$n: $r: $what${NOTE:+ ($NOTE)}")
}
NOTE=
# off_root: the booted system off, its QEMU gone.
off_root() { vm_off root 'systemctl poweroff'; }

# ROLLBACK_ENTRY: "INDEX ID" of grub.cfg's rollback entry: its place among the
# entries before the first submenu (grub-reboot's number), and the deployment
# its kernel is under.
ROLLBACK_ENTRY='awk "BEGIN { n = -1 } /^submenu / { exit }
    /^menuentry / { n++; r = (index(\$0, \"Rollback to \") > 0) }
    r && /^[ \t]*linux[ \t]/ { split(\$2, a, \"/\"); if (a[3] == \"immutable\") print n, a[4]; exit }" /boot/grub/grub.cfg'
x_rollback() {
    local e i id
    typed_boot rb-set || return 0
    state rb-set
    e=$(on root "$ROLLBACK_ENTRY" || true)
    read -r i id <<<"$e" || true
    check "rollback: grub.cfg has a rollback entry of a deployment: \"$e\"" test -n "${id:-}"
    [[ -n ${id:-} ]] || return 0
    check "rollback: that deployment is status.list's second" test "$(section "$W/state-rb-set.log" status.list | sed -n 2p)" = "$id"
    check "rollback: grub-reboot $i puts next_entry=$i in grubenv" \
        on root "grub-reboot $i && grub-editenv /boot/grub/grubenv list | grep -qx next_entry=$i"
    off_root
    typed_boot rollback || return 0
    ON_TIMEOUT=300 on root 'systemctl is-system-running --wait; systemctl --failed --no-legend --plain' >"$W/failed-rollback.log" 2>&1 || true
    on root "$FACTS" >"$W/facts-rollback.log" 2>&1 || true
    on root 'journalctl -b -o short-precise --no-pager' >"$W/journal-rollback.log" 2>&1 || true
    state rollback
    check "rollback: the kernel came from /boot/immutable/$id" on root "grep -q '^BOOT_IMAGE=/boot/immutable/$id/vmlinuz-' /proc/cmdline"
    check "rollback: admin status says $id is booted" \
        on root "deepin-immutable-ctl admin status | grep -A1 '^\*' | grep -qF 'ExtCommitIdIdx: $id'"
    check "rollback: /usr, /etc and /opt are $id's overlays" \
        on root "for d in usr etc opt; do findmnt -no OPTIONS /\$d | grep -qF '/persistent/ostree/data/$id/checkout/'\$d || { echo \"        /\$d isn't\"; exit 1; }; done"
    check "rollback: /var is an overlay with $id's var-upper" \
        on root "test \"\$(stat -f -c %T /var)\" = overlayfs && findmnt -rno FSTYPE,OPTIONS /var | grep '^overlay ' | grep -qF '/persistent/overlay/data/$id/var-upper'"
    check "rollback: dbus, NetworkManager, logind and the display manager are active" \
        on root 'r=0; for u in dbus NetworkManager systemd-logind display-manager; do s=$(systemctl is-active $u.service); [ "$s" = active ] || { echo "        $u.service: $s"; r=1; }; done; exit $r'
    check "rollback: GRUB has spent next_entry" on root "! grub-editenv /boot/grub/grubenv list | grep -q '^next_entry=.'"
    NOTE="its state and failed units: $(tr '\n' ' ' <"$W/failed-rollback.log" | cut -c1-200)"
    off_root
    typed_boot rb-back || return 0
    state rb-back
    check "rollback: the next boot is the default again, its kernel /boot/vmlinuz-*" on root "grep -q '^BOOT_IMAGE=/boot/vmlinuz-' /proc/cmdline"
    # shellcheck disable=SC2086  # the sections, one word each
    check "rollback: the deployments, grub.cfg and /boot are as before the visit" same_state "$W/state-rb-set.log" "$W/state-rb-back.log" $SAME
    same_state "$W/state-rb-set.log" "$W/state-rb-back.log" grubenv booted layers | sed 's/^ */  (not checked) /' || true
    off_root
}

# The keyscript's files, as bs1-adopt's family D writes them (bs1-luks's
# lk_record and lk_files), for the drive $BIG, XFS; run on the guest as
# `sh FILE KEYSCRIPT`, KEYSCRIPT the path to install it at.
key_install() {
    cat <<SH
set -e
ks=\$1
u=\$(awk '\$1 == "luks_crypt0" { sub(/^UUID=/, "", \$2); print \$2 }' /etc/crypttab)
[ -n "\$u" ]
mkdir -p "\$(dirname "\$ks")" /etc/backshot1
install -m 755 /run/bs1-check/bs1-unlock-key "\$ks"
cat >/etc/backshot1/luks-unlock <<REC
family=D
generator=initramfs-tools
label=$BIG
path=/backshot1/keys/disk-passphrase
fstype=xfs
wait=30
volumes='luks_crypt0:\$u:D'
own=''
reason=''
REC
cat >/etc/initramfs-tools/hooks/backshot1 <<'HOOK'
#!/bin/sh
PREREQ=""
prereqs() { echo "\$PREREQ"; }
case \$1 in prereqs) prereqs; exit 0 ;; esac
. /usr/share/initramfs-tools/hook-functions
mkdir -p "\$DESTDIR/etc/backshot1"
cp /etc/backshot1/luks-unlock "\$DESTDIR/etc/backshot1/luks-unlock"
for m in xhci_pci usb_storage uas sd_mod xfs; do manual_add_modules "\$m"; done
HOOK
chmod 755 /etc/initramfs-tools/hooks/backshot1
sed "/^luks_crypt0[[:space:]]/s|keyscript=[^,[:space:]]*|keyscript=\$ks|" /etc/crypttab >/run/bs1-check/crypttab
cat /run/bs1-check/crypttab >/etc/crypttab
cat /etc/crypttab
readlink -f "\$(command -v update-initramfs)"
update-initramfs -u -k all
echo "BKO-INITRD-REMADE"
lsinitramfs "/boot/initrd.img-\$(uname -r)" >/run/bs1-check/initrd.lst
grep -E 'unlock-key|luks-unlock|/xfs\.ko|cryptsetup/askpass|cryptroot/crypttab' /run/bs1-check/initrd.lst
SH
}
# in_initrd KEYSCRIPT: the remade initrd has it and the record.
in_initrd() {
    on root "grep -qxE '(\./)?${1#/}' /run/bs1-check/initrd.lst && grep -qxE '(\./)?etc/backshot1/luks-unlock' /run/bs1-check/initrd.lst"
}
x_key() {
    local ks ok=no t
    key_install >"$W/key-install.sh"
    typed_boot key-set || return 0
    state key-set
    on root 'mkdir -p -m 700 /run/bs1-check' || true
    check "key: BackShot1's keyscript is copied to the system" \
        timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-unlock-key" "$W/key-install.sh" root@127.0.0.1:/run/bs1-check/
    # bs1-adopt's own place first; /usr/local is a bind of /var/usrlocal, which
    # the wrapper's private /usr may not have, so then one in /etc.
    for ks in /usr/local/lib/backshot1/unlock-key /etc/backshot1/unlock-key; do
        ON_TIMEOUT=1800 on root "sh /run/bs1-check/key-install.sh $ks" >"$W/key-install-$(cut -d/ -f2 <<<"$ks").log" 2>&1 || true
        if in_initrd "$ks"; then ok=yes; break; fi
        echo "  (the initrd hasn't got $ks: key-install-$(cut -d/ -f2 <<<"$ks").log)"
    done
    check "key: deepin's update-initramfs put the keyscript and its record into the initrd ($ks)" test "$ok" = yes
    NOTE="keyscript at $ks"
    state key-made
    same_state "$W/state-key-set.log" "$W/state-key-made.log" status.list grub.cfg boot | sed 's/^ */  (what remaking the initrd changed) /' || true
    off_root
    # What the next two boots say doesn't hang on the checks above.
    vm key drive || return 0
    shots key 30 60 120 180
    t=$SECONDS
    if wait_ssh root $((boot_s + 180)); then
        echo "  ok    key: untyped, root's SSH $((SECONDS - t)) s after power-on"
        check "key: the keyscript says the drive's key opened luks_crypt0" on root 'tail -n 1 /run/backshot1-unlock | grep -qx "luks_crypt0 drive"'
        state key-drive
        on root 'journalctl -b -o short-precise --no-pager' >"$W/journal-key.log" 2>&1 || true
        on root 'systemctl is-system-running --wait; systemctl --failed --no-legend --plain' >"$W/failed-key.log" 2>&1 || true
        echo "  its state and failed units (not checked): $(tr '\n' ' ' <"$W/failed-key.log" | cut -c1-200)"
        off_root
    else
        echo "  FAIL  key: untyped, with the drive, no SSH in $((SECONDS - t)) s (screen-key-*.png, console-key.log)"
        fails+=(key-untyped)
        NOTE+="; untyped it didn't unlock"
        shot key untyped
        # Is there a prompt, at least?
        typer key 1 15 40 80
        if wait_ssh root 300; then
            echo "  (typed then, the passphrase unlocked it: the prompt was there)"
            NOTE+=", typed it did"
            on root 'cat /run/backshot1-unlock; journalctl -b -o short-precise --no-pager' >"$W/journal-key.log" 2>&1 || true
            off_root
        else
            NOTE+=", nor typed"
        fi
        shot key typed
    fi
    vm_kill
    # The keyscript waits 30 s for the drive before it asks.
    typed_boot key-nodrive - 45 60 75 95 120 150 200 || { NOTE+="; without the drive the prompt didn't take the passphrase"; return 0; }
    check "key: without the drive its prompt took the typed passphrase (the fallback)" on root 'tail -n 1 /run/backshot1-unlock | grep -qx "luks_crypt0 typed"'
    off_root
}

x_token() {
    local slots
    typed_boot token-set || return 0
    slots=$(on root 'cryptsetup luksDump /dev/nvme0n1p3 | sed -n "/^Keyslots:/,/^Tokens:/p"' || true)
    check "token: the LUKS2 header has the token usec-full-crypt, its only one" \
        on root 'test "$(cryptsetup luksDump /dev/nvme0n1p3 | sed -n "/^Tokens:/,/^Digests:/p" | grep -E "^ +[0-9]+: ")" = "  0: usec-full-crypt"'
    check "token: cryptsetup token remove takes it away" on root 'cryptsetup token remove --token-id 0 /dev/nvme0n1p3 && ! cryptsetup luksDump /dev/nvme0n1p3 | grep -q usec-full-crypt'
    check "token: the keyslots are as they were" test "$(on root 'cryptsetup luksDump /dev/nvme0n1p3 | sed -n "/^Keyslots:/,/^Tokens:/p"' || true)" = "$slots"
    off_root
    typed_boot notoken || return 0
    check "token: that boot's header has no token, and the typed passphrase opened it" \
        on root '! cryptsetup luksDump /dev/nvme0n1p3 | grep -q usec-full-crypt && test -e /dev/mapper/luks_crypt0'
    check "token: nothing put the token back, and the crypttab is the installer's" \
        sh -c 'grep -vE "^\s*(#|$)" | grep -qE "$1"' sh "$(want_crypttab)" < <(on root 'cat /etc/crypttab')
    on root 'journalctl -b -o short-precise --no-pager' >"$W/journal-notoken.log" 2>&1 || true
    off_root
}

x_locked() {
    # Long enough for the slowest typed boot's time to SSH and two minutes more.
    local wait_s=$((boot_s + 120 > 240 ? boot_s + 120 : 240)) locked=no
    vm locked drive || return 0
    shots locked 60 150 $((wait_s - 10))
    if ! wait_ssh root "$wait_s" && kill -0 "$qemu_pid" 2>/dev/null; then locked=yes; fi
    shot locked end
    vm_kill
    check "untyped, the disk waits for its passphrase: no SSH in $wait_s s, QEMU up (screen-locked-*.png)" test "$locked" = yes
}
trap 'vm_kill' EXIT

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/deepin-bootstrap.sh" "$P/deepin-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub ${PASS:+disk-passphrase}; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
on backotter 'sudo -n losetup --raw -nO NAME,BACK-FILE' >"$W/loops-before.txt" || die "no losetup on the stick"
on backotter 'cat /proc/swaps' >"$W/swaps-before.txt"
echo "  staged in $((SECONDS - t0)) s"
t0=$SECONDS
set +e
# umask 077: the caller's must not matter (it did on x13).
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'umask 077 && cd / && bash $P/deepin-bootstrap.sh $LUKS_ARG$SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  deepin-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
# The whole journal of the stick, with the kernel's messages (udev, device
# mapper, overlayfs, AppArmor): the poweroff below ends it.
on backotter 'sudo -n journalctl -b -o short-precise --no-pager' >"$W/journal-rescue.log" 2>&1 || true
grep -E '^the hooks took|^BKO-HOOK-FAILED|^NVRAM:' "$W/bootstrap.log" || true
if ((rc)); then grep -E '^BKO-ERR ' "$W/bootstrap.log" | tail -n 5 || true; fi
grep -E '^deepin-bootstrap: ' "$W/bootstrap.log" | tail -n 1 || true
tail -n 3 "$W/bootstrap.log"
check "deepin-bootstrap.sh ran to the end" grep -qx BKO-DEEPIN-INSTALL-OK "$W/bootstrap.log"
check "every hook job ran (BKO-HOOKS-OK)" grep -qx BKO-HOOKS-OK "$W/bootstrap.log"
[[ $PLAIN == yes ]] || check "the passphrase is in none of the three logs" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log' '$W/journal-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|/dev/mapper/(luks_crypt|vg)'"
check "no LUKS mapping or LV is left open" on backotter "! ls /dev/mapper | grep -qE '^(luks_crypt|vg[0-9])'"
check "no process's mount namespace holds /run/bko-deepin" on backotter "sudo -n sh -c '! grep -qs /run/bko-deepin /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" no_new_loops "$W/loops-before.txt"
on backotter 'cat /proc/swaps' >"$W/swaps-after.txt" || true
check "the stick's own swap is on again" test "$(awk '{ print $1, $5 }' "$W/swaps-after.txt")" = "$(awk '{ print $1, $5 }' "$W/swaps-before.txt")"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "grub-install made an NVRAM entry for \\EFI\\deepin\\shimx64.efi" grep -qi 'EFI.deepin.shimx64.efi' "$W/efibootmgr-rescue.txt"
check "openssh-server's debs were kept beside the ISO" on backotter "sudo -n test -s $P/$(basename "$ISO" .iso).debs/SHA256SUMS"
check "bko's password on $BIG and the hooks' log on the stick are 0600" \
    on backotter "test \"\$(sudo -n stat -c %a $KD/deepin-password /var/log/bko-deepin-install.log | sort -u)\" = 600"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

reached=no
if ((${#fails[@]} == 0)); then
    echo "== deepin: the disk and $BIG, from NVRAM, $BY"
    if typed_boot deepin; then
        reached=yes
        t1=$SECONDS
        check "the installer's first boot work ended (deepin-installer-extra.service)" first_boot_done
        echo "  it took $((SECONDS - t1)) s"
        system_checks deepin
        if [[ $PLAIN == no ]]; then
            on root 'journalctl -b -o cat --no-pager | grep -iE "usec-askpass|luks_crypt0|ask-password|cryptsetup" | head -n 20' >"$W/unlock-journal.txt" 2>&1 || true
            echo "  the journal on the unlock (not checked): $(tr '\n' ' ' <"$W/unlock-journal.txt" | cut -c1-600)"
            on root 'mkdir -p -m 700 /run/bs1-check' || true
            printf 'SOURCE_HOST=%s\nINTERNAL_SERIAL=%s\nBACKUP_LABEL=%s\n' "$HOST" "$SERIAL" "$BIG" >"$W/bs1.conf"
            timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/ || true
            on root 'bash /run/bs1-check/bs1-verify --unlock' >"$W/unlock.txt" 2>&1 || true
            echo "  bs1-verify --unlock (not checked): $(tr '\n' ' ' <"$W/unlock.txt")"
        fi
        vm_off root 'systemctl poweroff'
    fi
    vm_kill
fi

# The boots below don't wait for the checks above: a failed one must not hide
# their results.
later=no
if [[ $reached == yes ]]; then
    echo "== settled: the same again, after the installer's first boot work"
    if typed_boot settled; then
        # Within 5 minutes of the boot: then deepin-immutable-cleanup.timer
        # may start a deploy, which masks it (only_deepins_mask).
        system_checks settled
        state settled-early
        check "settled: deepin-immutable-cleanup.service has run and ended well" cleanup_ran
        state settled
        # shellcheck disable=SC2086  # the sections, one word each
        check "settled: that job left the deployments, grub.cfg and /boot alone" same_state "$W/state-settled-early.log" "$W/state-settled.log" $SAME
        vm_off root 'systemctl poweroff'
    fi
    vm_kill

    echo "== later: a third ${TYPED}boot, past deepin-immutable-cleanup"
    f0=${#fails[@]}
    if typed_boot later; then
        later=yes
        state later-early
        system_checks later
        # shellcheck disable=SC2086
        check "later: the deployments, grub.cfg and /boot are the settled boot's" same_state "$W/state-settled.log" "$W/state-later-early.log" $SAME
        check "later: deepin-immutable-cleanup.service has run and ended well" cleanup_ran
        state later
        # shellcheck disable=SC2086
        check "later: and still are after that job: no new deployment" same_state "$W/state-settled.log" "$W/state-later.log" $SAME
        same_state "$W/state-settled.log" "$W/state-later.log" grubenv booted layers sizes flags history | sed 's/^ */  (not checked) /' || true
        vm_off root 'systemctl poweroff'
    fi
    vm_kill
    if ((${#fails[@]} == f0)); then r=PASS; else r=FAIL; fi
    answers+=("later: $r: a third boot past the cleanup job changes no deployment, grub.cfg or /boot")

    experiment rollback "the entry \"Rollback to ...\" boots, and the default after it"
    experiment key "BackShot1's keyscript unlocks from the drive, its prompt is the fallback"
    experiment token "without the LUKS2 token the typed passphrase still unlocks"
    experiment locked "with nothing typed the disk stays locked"
    DISK=$INTERNAL VARS=$W/vars.fd
fi
if [[ -n $GUEST_OUT ]]; then
    # As the "later" boot left it: the experiments wrote to their copies.
    if [[ $later == yes ]]; then
        check "the guest's folder is made: $GUEST_OUT" guest_dir "$INTERNAL" "$W/vars.fd" "$K" "$PASS" "$GUEST_OUT"
    else
        check "the guest's folder $GUEST_OUT (no: the third boot didn't come up)" false
    fi
fi
[[ $PLAIN == yes ]] || check "the passphrase is in none of the logs kept" sh -c "! grep -qaF -f '$PASS' '$W'/*.log"

if ((${#answers[@]})); then echo "== answers"; printf '  %s\n' "${answers[@]}"; fi
if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
# A pass deletes the bulk (and the copies of the keys on the fake drive).
rm -f "$W/$BIG.raw" "$D"/disk-*.qcow2 "$INTERNAL" "$W/stick.qcow2" "$W/stick.img"
echo PASS
