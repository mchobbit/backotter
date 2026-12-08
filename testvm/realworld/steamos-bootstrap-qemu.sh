#!/usr/bin/env bash
# Rehearse steamos-bootstrap.sh, and BackShot1 on what it installs, end to end
# in QEMU (docs/design/steamos.md, S9): the rescue stick writes Valve's
# 3.8.14 system image onto a blank NVMe disk with the A100's serial and seeds
# it, the disk alone boots slot A from the NVRAM entry the script made, an
# update writes 3.9.x into slot B and boots it, and then bs1-qemu.py runs
# BackShot1 on that disk: adopt, the backup, the restore, bs1-verify, and the
# restored system's other slot and its default again, each booted by
# reboot-other.  On a KVM host with a route to Valve's update servers (the
# update downloads ~1-2 GB through QEMU's user network):
#
#   steamos-bootstrap-qemu.sh TEST_IMG SYSTEM_IMAGE TOOLS_DIR WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); SYSTEM_IMAGE steamdeck-oobe-system-image-20260707.10-3.8.14.img.zst
# (in /bkoscratch/rebuild-inputs/steamos3/ on the build hosts; its SHA-256 is
# checked by steamos-bootstrap.sh); TOOLS_DIR bko-holt and rustic-bko, for
# bs1-qemu.py.  Everything is written in WORK_DIR: the stick's copy (with a
# fresh key added by stick/add-ssh-key.sh), a 64 GiB NVMe disk with the
# A100's serial (S7XMNF0Y787118), a USB drive (ext4, label BKOSTEAMDRIVE)
# holding the image, the script and the keys in backshot1/'s places (as
# mybig512 does: backshot1/steamos/ and backshot1/keys/, with a random
# deck-password-hash), OVMF's variables (OVMF_CODE_4M.fd: no Secure Boot,
# as the A100 has to boot steamcl), console logs, and bs1/ for bs1-qemu.py.
# Steps:
#
#   rescue   the stick, the blank disk and the drive: "steamos-bootstrap.sh
#            --detach --desktop-session" (the A100's command, plus Plasma:
#            Game Mode's screen is black under QEMU), waited on by its exit
#            file; then: BKO-STEAMOS-INSTALL-OK, the log copied onto the
#            drive, nothing of the disk or the seed's mounts left, an NVRAM
#            entry SteamOS for \EFI\steamos\steamcl.efi first in BootOrder,
#            and the drive unmounts
#   first    the disk alone, from NVRAM: SSH as root with the fixed host
#            key, ID=steamos, slot A (rootfs-A) with /etc/bko-slot "a", the
#            hostname, A.conf's boot-attempts back to 0 after the boot unit
#   update   steamos-update check, then steamos-update over SSH (holo-update
#            on 3.9), reboot_for_update set; a reboot comes up in slot B on a
#            newer build with its own rootfs fsid, its boot-attempts 0, and
#            gets /etc/bko-slot "b"; nothing waits for a reboot or a sync
#   bs1      the disk as a guest dir (WORK_DIR/guest: the disk, root's key,
#            the NVRAM with SteamOS's entry, --no-secure-boot) for
#            bs1-qemu.py, whose own checks must PASS
#
# DISK_DIR=DIR puts the NVMe disk's image in DIR instead (a cool disk).
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016  # the guest's commands, expanded there
set -euo pipefail
IMG=${1:?usage: steamos-bootstrap-qemu.sh TEST_IMG SYSTEM_IMAGE TOOLS_DIR WORK_DIR [PORT]}
SYS=${2:?}
TOOLS=${3:?}
W=${4:?}
PORT=${5:-2991}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=S7XMNF0Y787118 LABEL=BKOSTEAMDRIVE HOST=steamostest
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "steamos-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $SYS ]] || die "no $IMG or $SYS"
[[ -x $TOOLS/bko-holt ]] || die "no $TOOLS/bko-holt"
command -v openssl >/dev/null || die "no openssl, for the deck password's hash"
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C steamos-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@steamos-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'steamos-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
# The image user's password: random, kept only here (mode 600).
(umask 077; openssl rand -base64 18 >"$K/deck-password")
openssl passwd -6 -stdin <"$K/deck-password" >"$K/deck-password-hash"

cp "$IMG" "$W/stick.img"
"$HERE/../../stick/add-ssh-key.sh" --host-key "$K/ssh_host_ed25519_key" "$W/stick.img" "$K/id_ed25519.pub" >/dev/null
qemu-img create -q -f qcow2 -F raw -b "$W/stick.img" "$W/stick.qcow2" 16G
D=${DISK_DIR:-$W}
mkdir -p "$D"
INTERNAL=$(cd "$D" && pwd)/internal.qcow2
rm -f "$INTERNAL"
qemu-img create -q -f qcow2 "$INTERNAL" 64G
cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"
# The drive: one ext4 partition, the image and the script in
# backshot1/steamos/, the keys in backshot1/keys/.
rm -rf "$W/drive.d" "$W/drive.raw"
mkdir -p "$W/drive.d/backshot1/steamos" "$W/drive.d/backshot1/keys"
cp "$SYS" "$HERE/steamos-bootstrap.sh" "$W/drive.d/backshot1/steamos/"
cp "$K/authorized_keys" "$K/ssh_host_ed25519_key" "$K/ssh_host_ed25519_key.pub" "$K/deck-password-hash" "$W/drive.d/backshot1/keys/"
truncate -s 8G "$W/drive.raw"
sfdisk -q --label gpt "$W/drive.raw" <<<",,L"
mkfs.ext4 -q -F -L "$LABEL" -E offset=1048576 -d "$W/drive.d" "$W/drive.raw" 8000M
rm -rf "$W/drive.d"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=steamos-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
on() { local who=$1; shift; timeout 4000 ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }

qemu_pid=
vm() {      # vm NAME [rescue]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "nvme,drive=internal,serial=$SERIAL")
    [[ ${2:-} != rescue ]] || d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1"
                                  -drive "if=none,id=drive,format=raw,file=$W/drive.raw" -device "usb-storage,bus=usb.0,drive=drive,serial=$LABEL")
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none -monitor none -machine q35 \
        -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd" \
        -drive "if=pflash,format=raw,unit=1,file=$W/vars.fd" \
        -device qemu-xhci,id=usb -device virtio-rng-pci "${d[@]}" \
        -netdev "user,id=n,hostfwd=tcp:127.0.0.1:$PORT-:22" -device virtio-net-pci,netdev=n \
        -serial "file:$W/console-$1.log" </dev/null >"$W/qemu-$1.log" 2>&1 &
    qemu_pid=$!
}
wait_ssh() {     # wait_ssh USER SECONDS
    local end=$((SECONDS + $2))
    while ((SECONDS < end)); do
        kill -0 "$qemu_pid" 2>/dev/null || return 1
        on "$1" true 2>/dev/null && return 0
        sleep 5
    done
    return 1
}
vm_off() {      # vm_off USER CMD: CMD powers it off; then waits, and kills only this QEMU
    on "$1" "$2" >/dev/null 2>&1 || true
    for _ in $(seq 180); do kill -0 "$qemu_pid" 2>/dev/null || { qemu_pid=; return 0; }; sleep 1; done
    kill "$qemu_pid" 2>/dev/null; sleep 3; kill -9 "$qemu_pid" 2>/dev/null || true
    qemu_pid=
}
reboot_wait() {     # reboot_wait CMD: CMD reboots; then waits for a new boot ID
    local old new end
    old=$(on root cat /proc/sys/kernel/random/boot_id) || return 1
    on root "$1" >/dev/null 2>&1 || true
    end=$((SECONDS + 900))
    while ((SECONDS < end)); do
        kill -0 "$qemu_pid" 2>/dev/null || return 1
        new=$(on root cat /proc/sys/kernel/random/boot_id 2>/dev/null) || new=""
        [[ -z $new || $new == "$old" ]] || return 0
        sleep 5
    done
    return 1
}
trap '[[ -z $qemu_pid ]] || kill "$qemu_pid" 2>/dev/null || true' EXIT

# The running slot, its conf's boot-attempts back to 0 once the boot unit
# (holo-boot on 3.9, steamos-boot on 3.8) marked the boot good, and nothing
# waiting for a reboot or the booted slot's sync.
SLOT='s=$(lsblk -no PARTLABEL "$(findmnt -vno SOURCE /)"); echo "${s#rootfs-}"'
SETTLED='s=$(lsblk -no PARTLABEL "$(findmnt -vno SOURCE /)"); s=${s#rootfs-}; systemctl is-system-running --wait >/dev/null
for i in $(seq 90); do
    grep -qx "boot-attempts: 0" /esp/SteamOS/conf/$s.conf 2>/dev/null && [ ! -e /run/steamos-atomupd/reboot_for_update ] &&
        [ ! -e /run/steamos-atomupd/holo-booted-slot-sync-trigger ] && exit 0
    sleep 5
done
head -n 8 /esp/SteamOS/conf/$s.conf; ls -la /run/steamos-atomupd; exit 1'

echo "== rescue: the stick, a blank $SERIAL and the drive"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
B=/mnt/bs1-backup P=/mnt/bs1-backup/backshot1/steamos
t0=$SECONDS
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$LABEL $B && cd / && bash $P/steamos-bootstrap.sh --detach --desktop-session $SERIAL $HOST'" ||
    die "steamos-bootstrap.sh --detach didn't start"
rc=""
while ((SECONDS - t0 < 3600)); do
    rc=$(on backotter 'cat /run/bko-steamos/exit 2>/dev/null' || true)
    [[ -z $rc ]] || break
    sleep 15
done
on backotter 'sudo -n cat /run/bko-steamos/install.log' >"$W/bootstrap.log" 2>&1 || true
echo "  steamos-bootstrap.sh: exit ${rc:-none} after $((SECONDS - t0)) s (bootstrap.log)"
tail -n 3 "$W/bootstrap.log"
check "steamos-bootstrap.sh ran to the end" grep -qx BKO-STEAMOS-INSTALL-OK "$W/bootstrap.log"
check "it exited 0" test "$rc" = 0
check "its log is on the drive (backshot1/steamos/install-*-exit0.log)" on backotter "ls $P/install-*-exit0.log >/dev/null"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -q nvme0n1"
check "nothing of the seed's /run/bko-steamos-seed is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-steamos-seed' && ! test -e /run/bko-steamos-seed"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
entry=$(awk '/^Boot[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f]\*? SteamOS/ { print substr($1, 5, 4); exit }' "$W/efibootmgr-rescue.txt")
check "an NVRAM entry SteamOS for \\EFI\\steamos\\steamcl.efi" sh -c "grep -E '^Boot${entry:-none}' '$W/efibootmgr-rescue.txt' | grep -qi 'EFI.steamos.steamcl.efi'"
check "SteamOS is first in BootOrder" grep -qE "^BootOrder: ${entry:-none}" "$W/efibootmgr-rescue.txt"
check "the drive unmounts (the image isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

if ((${#fails[@]} == 0)); then
    echo "== first: the disk alone, from NVRAM"
    t0=$SECONDS
    vm first
    # The first boot grows home and makes the offload binds: slow.
    if wait_ssh root 900; then
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        on root 'cat /etc/os-release; cat /etc/steamos-atomupd/manifest.json; echo; lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL,UUID,PARTUUID;
                 findmnt; efibootmgr -v | grep -Ev "^ +(dp|data):"; systemctl --failed --no-legend --plain' >"$W/first-facts.txt" 2>&1 || true
        check "os-release says ID=steamos" grep -qx 'ID=steamos' "$W/first-facts.txt"
        check "slot A booted" test "$(on root "$SLOT")" = A
        check "/etc/bko-slot is a" test "$(on root cat /etc/bko-slot)" = a
        check "the hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "the boot settled: A.conf's boot-attempts 0, nothing pending" on root "$SETTLED"
        cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'")
        check "the firmware booted Boot$cur, SteamOS's entry" test "$cur" = "$entry"
        fa=$(on root 'lsblk -no UUID /dev/disk/by-partlabel/rootfs-A')

        echo "== update: into slot B"
        on root 'u=$(command -v holo-update || command -v steamos-update); "$u" check' >"$W/update-check.log" 2>&1 && urc=0 || urc=$?
        check "an update is offered (steamos-update check: exit $urc)" test "$urc" = 0
        t1=$SECONDS
        on root 'u=$(command -v holo-update || command -v steamos-update); "$u"' >"$W/update.log" 2>&1 && urc=0 || urc=$?
        echo "  steamos-update: exit $urc after $((SECONDS - t1)) s (update.log)"
        check "steamos-update wrote slot B and waits for its reboot" on root 'test -e /run/steamos-atomupd/reboot_for_update'
        check "the reboot comes up" reboot_wait 'systemctl reboot'
        check "slot B booted" test "$(on root "$SLOT")" = B
        check "the boot settled: B.conf's boot-attempts 0, nothing pending" on root "$SETTLED"
        fb=$(on root 'lsblk -no UUID /dev/disk/by-partlabel/rootfs-B')
        check "rootfs-B has its own fsid ($fb, A's $fa)" test -n "$fb" -a "$fb" != "$fa"
        on root 'cat /etc/os-release; cat /etc/steamos-atomupd/manifest.json; echo; systemctl --failed --no-legend --plain;
                 cat /etc/atomic-update.conf.d/bko.conf' >"$W/b-facts.txt" 2>&1 || true
        check "B is another build than A's 20260707.10" sh -c "! grep -q 'BUILD_ID=20260707.10' '$W/b-facts.txt'"
        check "B keeps the seed: sshd on, the keep file" on root 'systemctl is-enabled -q sshd.service && test -s /etc/atomic-update.conf.d/bko.conf'
        check "/etc/bko-slot b, in B's upper" on root 'echo b >/etc/bko-slot && sync && test "$(cat /etc/bko-slot)" = b'
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the installed disk never answered on SSH (console-first.log)"
        fails+=(first-boot)
        vm_off root 'systemctl poweroff'
    fi
fi

if ((${#fails[@]} == 0)); then
    echo "== bs1: bs1-qemu.py on the installed disk"
    G=$W/guest
    rm -rf "$G"; mkdir -p "$G"
    ln -s "$INTERNAL" "$G/steamos3-a100.qcow2"
    cp "$K/id_ed25519" "$G/id_ed25519"
    cp "$W/vars.fd" "$G/uefi-vars.fd"
    echo --no-secure-boot >"$G/vm-run-options"
    set +e
    python3 "$HERE/backshot1/bs1-qemu.py" "$IMG" "$G" "$TOOLS" "$W/bs1" --port $((PORT + 1)) >"$W/bs1-qemu.log" 2>&1
    rc=$?
    set -e
    grep -E '^(==|  FAIL|PASS|FAILED)' "$W/bs1-qemu.log" | tail -n 40
    check "bs1-qemu.py passes (exit $rc; bs1-qemu.log)" test "$rc" = 0
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
