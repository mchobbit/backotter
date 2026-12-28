#!/usr/bin/env bash
# Rehearse vendefoul-bootstrap.sh end to end in QEMU under OVMF: the rescue
# stick installs Vendefoul Wolf (Bspwm, 2026-05-31) onto a blank NVMe disk, as
# its installer Refracta does, from the ISO on a fake mybig512; that disk then
# starts alone, with empty firmware variables; then again with the drive, for
# BackShot1's bs1-adopt, twice; then the stick again.  On a KVM host, through
# QEMU's user network (no download is needed):
#
#   vendefoul-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO is VendefoulWolf-Bspwm-20260531_1352.iso (its sha256 is checked
# by vendefoul-bootstrap.sh).  Everything is written in WORK_DIR: the stick's
# copy (with a fresh key added by stick/add-ssh-key.sh), a 40 GiB NVMe disk
# (serial BKOVWTEST), a fake mybig512 (USB, GPT, one 12 GiB XFS partition
# labelled mybig512), keys, logs and screenshots.  The guest has 8 GiB of RAM.
# The firmware is OVMF's Secure Boot build with an empty variable store: Secure
# Boot is supported but off, as this unsigned kernel needs.  Four boots:
#
#   rescue     the stick, the blank disk and the drive.  First three runs of
#              vendefoul-bootstrap.sh that must refuse and change nothing: the
#              USB drive's serial, a serial that no disk has, and the disk with
#              a partition of it mounted (a small ext4, made for this and
#              left for the install to erase).  Then the install; then nothing
#              of it is left mounted, no loop device, the firmware's boot
#              entries are as before, and the partition table is as planned
#   alone      the disk alone, with a new empty variable store.  No entry names
#              Vendefoul Wolf, so the firmware must start EFI/BOOT/BOOTX64.EFI.
#              Root's SSH answers with the fixed host key; then the checks of
#              the installed system, and tester's password over SSH
#   adopt      the disk and the drive: bs1-adopt twice (the second changes
#              nothing, and neither installs a package)
#   rescue2    the stick with the installed disk, on the same variable store:
#              it starts, the disk's table and the loader are unchanged, and
#              e2fsck finds the root clean
#
# Look at the screenshots, WORK_DIR/screen-alone-*.png: the last one should
# show the login screen.  The run checks that LightDM's greeter and an X server
# stay up, not what they draw.
#
# Services.  A service of OpenRC's runlevels sysinit, boot and default that
# isn't started once the boot has finished fails the run, and so does one that
# crashed in any runlevel, unless PLAIN_DOWN names it.  "Stopped" counts: OpenRC
# keeps its list of failed starts (/run/openrc/failed) only while it works, and
# empties it as it ends, so afterwards rc-status says "stopped" of a service
# whose start failed.  PLAIN_DOWN is for services that a plain install can't
# start in QEMU either (for a device it hasn't, say): add a name only with the
# reason.  It is empty in a rehearsal, whose NVMe disk has SMART: there every
# service must start.  In a guest's install (VENDEFOUL_GUEST) it is
# smartmontools: smartd looks for disks named sd*, hd* and nvme* (DEVICESCAN,
# the image's smartd.conf), finds none beside the virtio disk vda, which has no
# SMART, and exits with an error, as it does by default without a disk to watch.
# (By its config and manual page: the image has no syslog that keeps its words.)
# Not seen: some of Devuan's scripts end well though their program didn't
# start, and OpenRC calls those started.  So what the boot's log says of
# failures is printed too, as notes to read (NAME-boot-notes.txt).
#
# The caller runs it under a reservation (cmp-run.sh --reserve 6 12): it
# cannot tell.  DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR
# instead: a cool disk, where a small host's RAM disk can't hold the install.
# ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it isn't ../../stick's.  PORT
# defaults to 3067, which no other bootstrap rehearsal uses (the second half
# takes PORT+1, 3068); vm() stops if it is taken.
#
# THE SECOND HALF IS OFF.  VENDEFOUL_BS1=TOOLS_DIR turns it on: after
# rescue2, backshot1/bs1-qemu.py on a copy-on-write layer of the installed
# disk, that is a backup, a WIPE and a RESTORE, and the restored system's
# boots.  It is a restore test, and those wait for the user's go-ahead for
# Vendefoul Wolf: never set it without that.  It has not run yet.  TOOLS_DIR
# holds bko-holt and rustic-bko; its directory is DISK_DIR/bs1, about 25 GiB
# more.
#
# VENDEFOUL_GUEST=NAME, for a later testvm/make-vendefoul.sh (a rehearsal never
# sets it), installs the test guest NAME: the rescue boot as above with all its
# checks, but with the host name NAME, a virtio disk (vda, the farm's bus; the
# same size and serial) and OVMF without Secure Boot (vm-run
# --no-secure-boot's firmware), and with smartmontools down (Services); then the
# boot "alone" with its checks, and at its end the script
# VENDEFOUL_GUEST_SETUP=FILE as root (bash -s, its output in
# WORK_DIR/guest-setup.log).  No other boot.  Prints INSTALLED in PASS's place;
# WORK_DIR/keys/id_ed25519 and DISK_DIR/internal.qcow2 are then the guest's.
#
# Prints PASS and exits 0 if all of that held, after deleting the bulk (the
# stick's copy, the drive, the disk); logs and keys stay.  On a failure all of
# it stays.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: vendefoul-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-3067}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOVWTEST HOST=vwtest
GUEST=${VENDEFOUL_GUEST:-}      # a guest's install (above)
BS1_TOOLS=${VENDEFOUL_BS1:-}    # the second half, a restore test: off (above)
TDEV=nvme0n1 TP=nvme0n1p        # the target disk, and its partitions' names without the number
PLAIN_DOWN=""                   # services a plain install can't start in QEMU either (above)
if [[ -n $GUEST ]]; then
    [[ -n ${VENDEFOUL_GUEST_SETUP:-} && -s $VENDEFOUL_GUEST_SETUP ]] ||
        { echo "vendefoul-bootstrap-qemu: VENDEFOUL_GUEST needs VENDEFOUL_GUEST_SETUP, the guest's setup script" >&2; exit 2; }
    [[ -z $BS1_TOOLS ]] || { echo "vendefoul-bootstrap-qemu: VENDEFOUL_GUEST and VENDEFOUL_BS1 don't go together" >&2; exit 2; }
    HOST=$GUEST TDEV=vda TP=vda
    PLAIN_DOWN="smartmontools"  # no SMART on a virtio disk, so smartd exits (above)
fi
if [[ -n $BS1_TOOLS ]]; then
    [[ -x $BS1_TOOLS/bko-holt && -x $BS1_TOOLS/rustic-bko ]] ||
        { echo "vendefoul-bootstrap-qemu: VENDEFOUL_BS1=$BS1_TOOLS has no bko-holt and rustic-bko" >&2; exit 2; }
fi
SIZE=40G SIZE_MIB=40960
KVER=$(sed -n 's/^KVER=//p' "$HERE/vendefoul-bootstrap.sh")
BIG=mybig512                    # bs1.conf's BACKUP_LABEL
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/vendefoul
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "vendefoul-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt needs none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi hold xcheck zimaos"

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "${W:?}/keys"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C vendefoul-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@vendefoul-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'vendefoul-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"

cp "$IMG" "$W/stick.img"
"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}" --host-key "$K/ssh_host_ed25519_key" "$W/stick.img" "$K/id_ed25519.pub" >/dev/null
qemu-img create -q -f qcow2 -F raw -b "$W/stick.img" "$W/stick.qcow2" 16G
D=${DISK_DIR:-$W}
mkdir -p "$D"
INTERNAL=$(cd "$D" && pwd)/internal.qcow2
rm -f "${INTERNAL:?}"
qemu-img create -q -f qcow2 "$INTERNAL" "$SIZE"
cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars-rescue.fd"
# The installed disk's own store, never seen by the install: empty.
cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars-disk.fd"
# The fake mybig512: GPT, one 12 GiB XFS partition labelled mybig512 at 1
# MiB (made apart and copied in: mkfs.xfs has no offset), empty until staged
# over SSH (the rescue boot, below).
rm -f "${W:?}/${BIG:?}.raw" "${W:?}/${BIG:?}.part"
truncate -s 12G "$W/$BIG.part"
mkfs.xfs -q -L "$BIG" "$W/$BIG.part"
truncate -s 12290M "$W/$BIG.raw"
sfdisk -q --label gpt "$W/$BIG.raw" <<<"start=2048,size=25165824,type=L"
dd if="$W/$BIG.part" of="$W/$BIG.raw" bs=1M seek=1 conv=notrunc,sparse status=none
rm -f "${W:?}/${BIG:?}.part"
rm -f "${W:?}"/screen-*.png "${W:?}"/firmware-*.txt "${W:?}"/refusal-*    # an earlier run's

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=vendefoul-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=vendefoul-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
OFF=
# vm NAME VARS [stick] [big]: starts QEMU in the background with the disk, and
# the stick (which it then boots) and the drive if they are named.
vm() {
    local n=$1 vars=$2
    shift 2
    # Secure Boot's firmware with an empty store (off, but supported); a
    # guest's: vm-run --no-secure-boot's.
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "nvme,drive=internal,serial=$SERIAL")
    if [[ -n $GUEST ]]; then
        d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "virtio-blk-pci,drive=internal,serial=$SERIAL")
        fw=(-machine q35 -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd")
    fi
    [[ " $* " != *" big "* ]] || d+=(-drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512")
    [[ " $* " != *" stick "* ]] || d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1")
    rm -f "${W:?}/qmp-$n.sock"      # QMP, for the screendumps
    # The port free, so another session's VM on this host is never reached
    # (SO_REUSEADDR: the last boot's TIME_WAIT sockets are no conflict).
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$PORT" 2>/dev/null ||
        die "127.0.0.1:$PORT is taken (another session's VM?): give another PORT"
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none \
        -vga std -monitor none -qmp "unix:$W/qmp-$n.sock,server,nowait" \
        "${fw[@]}" -drive "if=pflash,format=raw,unit=1,file=$vars" \
        -device qemu-xhci,id=usb -device virtio-rng-pci "${d[@]}" \
        -netdev "user,id=n,hostfwd=tcp:127.0.0.1:$PORT-:22" -device virtio-net-pci,netdev=n \
        -serial "file:$W/console-$n.log" </dev/null >"$W/qemu-$n.log" 2>&1 &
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
vm_off() {      # vm_off USER CMD: CMD powers it off; then waits, and kills only this QEMU (OFF: whether it went off by itself)
    ON_TIMEOUT=60 on "$1" "$2" >/dev/null 2>&1 || true
    for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
    OFF=yes
    ! kill -0 "$qemu_pid" 2>/dev/null || OFF=no
    vm_kill
}
# vm_kill: this QEMU surely gone (TERM, then KILL) and reaped, its
# screendumps stopped; only then is qemu_pid cleared (a boot that never
# answers must not leave QEMU holding the port and the disks' locks).
vm_kill() {
    shots_stop
    [[ -n $qemu_pid ]] || return 0
    if kill -0 "$qemu_pid" 2>/dev/null; then
        kill "$qemu_pid" 2>/dev/null || true
        for _ in $(seq 10); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
        kill -9 "$qemu_pid" 2>/dev/null || true
    fi
    wait "$qemu_pid" 2>/dev/null || true
    qemu_pid=
}
# shot NAME TAG: the screen as WORK_DIR/screen-NAME-TAG.png, through QMP;
# shots NAME SECONDS...: one after each (in the background; they write
# nothing to our stdout, so a caller reading it never waits on them).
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
trap vm_kill EXIT

# table: the partitions as planned, "NUMBER START SIZE TYPE" in sectors: an
# ESP of 512 MiB at 1 MiB, and the root up to the disk's last MiB;
# sfdisk_table: "sfdisk -d" so.
table() {
    printf '1 2048 1048576 c12a7328-f81f-11d2-ba4b-00a0c93ec93b\n'
    printf '2 1050624 %s 0fc63daf-8483-4772-8e79-3d69d8477de4\n' $(((SIZE_MIB - 514) * 2048))
}
sfdisk_table() {
    tr 'A-F' 'a-f' | sed -nE 's/^\/dev\/[^ ]*[^0-9]([0-9]+) : start= *([0-9]+), size= *([0-9]+), type=([0-9a-f-]+).*/\1 \2 \3 \4/p'
}

# firmware USER TAG: the firmware's boot entries into firmware-TAG.txt, by
# BackShot1's bs1-efi.
firmware() {
    local sudo=
    [[ $1 == root ]] || sudo='sudo -n '
    on "$1" "${sudo}python3 - list" <"$HERE/backshot1/bs1-efi" >"$W/firmware-$2.txt" 2>"$W/firmware-$2.err" || true
}
boot_entries() { grep -E '^(BootOrder:|Boot[0-9A-F]{4}[* ])' "$W/firmware-$1.txt"; }
# same_entries TAG TAG: both lists have entries, and the same ones in the same
# order.
same_entries() {
    local a b
    a=$(boot_entries "$1") && b=$(boot_entries "$2") && [[ $a == "$b" ]]
}
# no_disk_entry TAG: no entry names the installed disk's ESP (by its partition
# UUID, whatever the entry's label is).
no_disk_entry() {
    local a
    a=$(boot_entries "$1") && [[ $ESP_PARTUUID =~ ^[0-9a-f-]{36}$ ]] && ! grep -qiF -- "$ESP_PARTUUID" <<<"$a"
}
# own_disk_entry NUMBER: the disk alone came up through the firmware's own
# entry for it: no partition or file in it, and not the network's, the
# firmware's menu or its shell.  (A virtio disk's entry has no serial.)
own_disk_entry() {
    local a
    [[ -n $1 ]] && a=$(grep "^Boot$1[* ]" "$W/firmware-alone.txt") && ! grep -qE 'HD\(|File\(|PXE|HTTP|UiApp|Shell' <<<"$a" &&
        { [[ -n $GUEST ]] || grep -qF "$SERIAL" <<<"$a"; }
}
# esp_partuuid: p1's, from "sfdisk -d" on stdin.
esp_partuuid() { tr 'A-F' 'a-f' | sed -nE 's/^\/dev\/[^ ]*[^0-9]1 : .* uuid=([0-9a-f-]{36}).*/\1/p'; }

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue "$W/vars-rescue.fd" stick big
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
# The drive staged as mybig512 is (backshot1/README.md): the script and the
# ISO in backshot1/vendefoul/, the keys in backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/vendefoul-bootstrap.sh" "$P/vendefoul-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"

BOOTSTRAP="cd / && bash $P/vendefoul-bootstrap.sh"
REST="$P/$(basename "$ISO") $KD $HOST"
# disk_state: what a refusal must leave as it was: the sectors ever written to
# the disk (the kernel's count), its first 64 MiB, and both disks' tables.
disk_state() {
    on backotter "sudo -n sh -s $TDEV $BIG" <<'EOS'
set -e
echo "sectors written: $(awk '{ print $7 }' "/sys/block/$1/stat")"
dd if="/dev/$1" bs=1M count=64 iflag=direct status=none | sha256sum
sfdisk -d "/dev/$1"
sfdisk -d "$(lsblk -npo PKNAME "$(blkid -L "$2")")"
echo complete
EOS
}
refusal() { [[ $1 -eq 1 && $2 == *"$3"* ]]; }
# refused TAG SERIAL REASON: the script stops with REASON, and nothing changes.
refused() {
    local rc=0 f=$W/refusal-$1 why
    disk_state >"$f-before.txt" 2>&1 || true
    on backotter "sudo -n bash -c '$BOOTSTRAP $2 $REST' 2>&1" >"$f.log" 2>&1 || rc=$?
    disk_state >"$f-after.txt" 2>&1 || true
    why=$(sed -n 's/^vendefoul-bootstrap: //p' "$f.log" | head -n 1)
    echo "  $1: exit $rc: $why"
    check "it refuses $1" refusal "$rc" "$why" "$3"
    check "that changed nothing on either disk" sh -c "grep -qx complete '$f-after.txt' && cmp -s '$f-before.txt' '$f-after.txt'"
}
echo "== rescue: three runs that must refuse"
on backotter "sudo -n sh -es /dev/$TDEV /dev/$TP" <<'EOS' || die "couldn't make a partition to mount on the blank disk"
echo 'start=2048,size=409600,type=L' | sfdisk -q --label gpt "$1"
udevadm settle
mkfs.ext4 -q -E lazy_itable_init=0,lazy_journal_init=0 "${2}1"
udevadm settle
sync
EOS
BIG_SERIAL=$(on backotter "lsblk -dnro SERIAL \"\$(lsblk -npo PKNAME \"\$(sudo -n blkid -L $BIG)\")\"") || BIG_SERIAL=
check "the drive has a serial ($BIG_SERIAL)" test -n "$BIG_SERIAL"
refused usb-drive "${BIG_SERIAL:-none}" "is a USB disk"
refused unknown-serial BKONOSUCHDISK "not exactly one disk has serial BKONOSUCHDISK (found: none)"
# Read-only: the mount itself then writes nothing.
on backotter "sudo -n sh -c 'mkdir -p /run/refusal && mount -o ro /dev/${TP}1 /run/refusal'" || die "couldn't mount the disk's partition"
refused mounted-disk "$SERIAL" "something on /dev/$TDEV is mounted"
on backotter "sudo -n sh -c 'umount /run/refusal && rmdir /run/refusal'" || die "couldn't unmount the disk's partition"

echo "== rescue: the install"
firmware backotter before
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c '$BOOTSTRAP $SERIAL $REST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  vendefoul-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^(layout: |copied |image: |  FAIL )' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "vendefoul-bootstrap.sh ran to the end" grep -qx BKO-VENDEFOUL-INSTALL-OK "$W/bootstrap.log"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -q '$TDEV'"
check "nothing of the bootstrap's /run/bko-vendefoul is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-vendefoul' && ! test -e /run/bko-vendefoul"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-vendefoul /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-vendefoul|filesystem.squashfs\")\"'"
check "the rescue still has its own host name" on backotter "test \"\$(cat /proc/sys/kernel/hostname)\" != vendefoulwolf"
on backotter "sudo -n sfdisk -d /dev/$TDEV" >"$W/sfdisk-rescue.txt" 2>&1 || true
ESP_PARTUUID=$(esp_partuuid <"$W/sfdisk-rescue.txt")
firmware backotter after
check "the firmware's boot entries are as before the install" same_entries before after
check "none names the new ESP (${ESP_PARTUUID:-no UUID})" no_disk_entry after
check "the disk's table is as planned, to the sector" test "$(sfdisk_table <"$W/sfdisk-rescue.txt")" = "$(table)"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

# What the checks on the installed system share, run before each: the
# partitions' names without the number (d) and their UUIDs.
PRE="d=/dev/$TP"'
R=$(blkid -p -s UUID -o value ${d}2); E=$(blkid -p -s UUID -o value ${d}1)
has() { case " $1 " in *" $2 "*) return 0 ;; esac; return 1; }
'
# wolf TEXT CMD: a check of CMD, run by bash on the installed system after PRE.
wolf() { check "$1" on root 'bash -s' <<<"$PRE$2"; }
# BOOTED: the boot has finished: sysvinit's init as PID 1, OpenRC in its
# default runlevel, and neither /etc/init.d/rc nor openrc still at work.
BOOTED='test "$(cat /proc/1/comm)" = init && test "$(rc-status -r)" = default && ! pgrep -x "openrc|rc" >/dev/null'
wait_booted() {
    local end=$((SECONDS + 180))
    while ((SECONDS < end)); do
        ! on root "$BOOTED" || return 0
        sleep 3
    done
    return 1
}
# bad_services: from "rc-status -C -a" on stdin, "NAME STATE" of each service
# that is down (the header), but for PLAIN_DOWN's: not started in a runlevel
# that this boot went through, or crashed in any.
bad_services() {
    awk '/Runlevel: / { up = $NF ~ /^(sysinit|boot|default)$/; next }
         match($0, /\[[^]]*\][[:space:]]*$/) {
             split(substr($0, RSTART + 1), s, /[] \t]+/); state = s[1] == "" ? s[2] : s[1]
             if (up ? state != "started" : state ~ /^(crashed|failed|unsupervised)$/) print $1, state
         }' | LC_ALL=C sort -u |
        while read -r s state; do
            case " $PLAIN_DOWN " in *" $s "*) echo "  note: $s $state, as expected here (PLAIN_DOWN)" >&2 ;; *) echo "$s $state" ;; esac
        done
}
# services NAME: the boot has finished, and no service is down.
services() {
    local n=$1
    check "PID 1 is init, OpenRC's default runlevel, and the boot has finished" wait_booted
    on root 'rc-status -C -a 2>&1' >"$W/$n-services.txt" || true
    bad_services <"$W/$n-services.txt" >"$W/$n-down.txt"
    check "OpenRC lists its services, sysinit's and default's too" \
        sh -c 'grep -qE "\[ *started" "$1" && grep -qE "Runlevel: sysinit *$" "$1" && grep -qE "Runlevel: default *$" "$1"' sh "$W/$n-services.txt"
    check "every service of the boot is started, and none crashed: $(tr '\n' ' ' <"$W/$n-down.txt")" test ! -s "$W/$n-down.txt"
    if [[ -s $W/$n-down.txt ]]; then
        cut -d' ' -f1 "$W/$n-down.txt" | on root 'while read -r s; do echo "== $s"; rc-service "$s" status 2>&1 </dev/null | tail -n 5; done
            tail -n 40 /var/log/boot /var/log/rc.log; dmesg --level=err,warn | tail -n 40' >"$W/$n-down-why.txt" 2>&1 || true
        echo "        why: $W/$n-down-why.txt"
    fi
    on root 'grep -aiE "fail|error" /var/log/boot | head -n 40' >"$W/$n-boot-notes.txt" 2>&1 || true
    sed 's/^/  note: the boot log: /' "$W/$n-boot-notes.txt"
    check "ssh and avahi-daemon run, in the default runlevel" \
        on root 'for s in ssh avahi-daemon; do rc-service $s status >/dev/null 2>&1 && test -L /etc/runlevels/default/$s || exit 1; done'
}
# password_login: tester's password works, over SSH, with the password from
# /root/tester-password; it goes through a file that is deleted at once.
password_login() {
    local rc=0
    (umask 077; on root 'cat /root/tester-password' >"$K/tester-password"
     printf '#!/bin/sh\nexec cat "%s"\n' "$K/tester-password" >"$K/askpass")
    chmod 700 "$K/askpass"
    SSH_ASKPASS=$K/askpass SSH_ASKPASS_REQUIRE=force timeout --foreground 60 ssh -o ConnectTimeout=10 -o PubkeyAuthentication=no \
        -o PreferredAuthentications=password -o NumberOfPasswordPrompts=1 -o HostKeyAlias=vendefoul-bootstrap-qemu \
        -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT" tester@127.0.0.1 'test "$(id -un)" = tester' </dev/null >"$W/password-login.log" 2>&1 || rc=$?
    rm -f "${K:?}/tester-password" "${K:?}/askpass"
    return "$rc"
}
PACKAGES='dpkg-query -W -f "\${db:Status-Abbrev} \${Package} \${Version}\n"'
LOADERS='cd /boot/efi/EFI/BOOT && sha256sum *'

if ((${#fails[@]} == 0)); then
    echo "== alone: the disk alone, with an empty variable store"
    t0=$SECONDS
    vm alone "$W/vars-disk.fd"
    shots alone 15 30 60 90 120
    if wait_ssh root 400; then
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        services alone
        firmware root alone
        on root 'bash -s' >"$W/alone-facts.txt" 2>&1 <<<"$PRE"'cat /etc/os-release /etc/devuan_version /proc/cmdline; hostname; uname -r; runlevel; cat /etc/fstab /etc/hosts /etc/default/locale;
            lsblk -o NAME,MAJ:MIN,START,SIZE,FSTYPE,FSVER,LABEL,PARTTYPE,UUID; findmnt -R /; swapon --show; tune2fs -l ${d}2; find /boot/efi -type f; ls -la / /boot /boot/grub;
            cat /boot/efi/EFI/BOOT/grub.cfg /boot/grub/grub.cfg; efibootmgr -v; lsmod; id tester; passwd -S root; passwd -S tester; ls -l /etc/runlevels/*; ps -eo pid,user,args;
            ls -l /etc/resolv.conf; cat /etc/resolv.conf; ip -br addr; dmesg --level=err,warn | tail -n 80' || true
        cur=$(sed -n 's/^BootCurrent: *//p' "$W/firmware-alone.txt" | head -n 1)
        # OVMF without Secure Boot (a guest's) may have no such variable at all.
        wolf "booted by UEFI, 64-bit, with Secure Boot off" \
            'test "$(cat /sys/firmware/efi/fw_platform_size)" = 64 || exit 1
             for f in /sys/firmware/efi/efivars/SecureBoot-*; do test ! -e "$f" || { v=$(od -An -tu1 -v "$f") && set -- $v && test "$5" = 0; } || exit 1; done'
        check "the firmware booted Boot$cur, its own entry for the disk (so EFI/BOOT/BOOTX64.EFI)" own_disk_entry "$cur"
        # The store was empty: an entry with a partition (HD) in its path would
        # be one that Vendefoul Wolf made.
        check "every boot entry is the firmware's own" sh -c "grep -qE '^Boot[0-9A-F]{4}[* ]' '$W/firmware-alone.txt' && ! grep -qF 'HD(' '$W/firmware-alone.txt'"
        check "none names the disk's ESP" no_disk_entry alone
        wolf "sysvinit's runlevel is 2" 'set -- $(runlevel) && test "$2" = 2'
        wolf "os-release says Vendefoul Wolf 6, over Devuan excalibur" \
            'grep -qx ID=vendefoul /etc/os-release && grep -qx "VERSION_ID=\"6\"" /etc/os-release && test "$(cat /etc/devuan_version)" = excalibur'
        wolf "the running kernel is $KVER" "test \"\$(uname -r)\" = $KVER"
        wolf "the host name is $HOST, also in /etc/hosts" \
            "test \"\$(cat /proc/sys/kernel/hostname)\" = $HOST && test \"\$(cat /etc/hostname)\" = $HOST && grep -qE '^127\.0\.1\.1[[:space:]]+$HOST\$' /etc/hosts && ! grep -q vendefoulwolf /etc/hosts"
        on root "sfdisk -d /dev/$TDEV" >"$W/sfdisk-alone.txt" 2>&1 || true
        check "the partitions, to the sector" test "$(sfdisk_table <"$W/sfdisk-alone.txt")" = "$(table)"
        wolf "/ is p2, ext4 without a label, read/write, noatime; /boot is on it" \
            'test "$(findmnt -no SOURCE,FSTYPE /)" = "${d}2 ext4" && test -z "$(blkid -p -s LABEL -o value ${d}2)" &&
             o=$(findmnt -no OPTIONS / | tr , " ") && has "$o" rw && has "$o" noatime && ! mountpoint -q /boot && ! mountpoint -q /home'
        wolf "the ESP is p1, FAT32, at /boot/efi" \
            'test "$(findmnt -no SOURCE,FSTYPE /boot/efi)" = "${d}1 vfat" && test "$(blkid -p -s VERSION -o value ${d}1)" = FAT32'
        wolf "the ESP holds EFI/BOOT alone: shim, GRUB and its stub" \
            'cd /boot/efi && test "$(find . -type f | LC_ALL=C sort | tr "\n" " ")" = "./EFI/BOOT/BOOTX64.CSV ./EFI/BOOT/BOOTX64.EFI ./EFI/BOOT/grub.cfg ./EFI/BOOT/grubx64.efi ./EFI/BOOT/mmx64.efi "'
        wolf "fstab as the installer writes it, to the byte" \
            'printf "UUID=%s\t/\text4\tdefaults,noatime\t0\t1\n/swapfile\tnone\tswap\tsw\t0\t0\nUUID=%s\t/boot/efi\tvfat\tumask=0077\t0\t1\n" "$R" "$E" | cmp -s - /etc/fstab'
        wolf "the swap in use is /swapfile, 256 MiB, mode 600, the only one" \
            'test "$(swapon --show=NAME,TYPE --noheadings --raw)" = "/swapfile file" && test "$(stat -c "%s %a" /swapfile)" = "268435456 600"'
        wolf "the kernel's command line is the image's, with this root" \
            'test "$(tr -s " " </proc/cmdline)" = "BOOT_IMAGE=/boot/vmlinuz-$(uname -r) root=UUID=$R ro quiet tpm_tis.interrupts=0"'
        wolf "grub.cfg lists no other disk's system, and os-prober's switch is the image's" \
            '! grep -qE "^[[:space:]]*menuentry .*\(on /dev/" /boot/grub/grub.cfg && test -z "$(ls /etc/default/grub.d)"'
        wolf "a machine-id of its own" 'grep -qxE "[0-9a-f]{32}" /var/lib/dbus/machine-id || grep -qxE "[0-9a-f]{32}" /etc/machine-id'
        wolf "tester, uid 1000, not in sudo; no lobo; root and tester have passwords; their files are 600" \
            'test "$(id -u tester)" = 1000 && ! has "$(id -nG tester)" sudo && ! getent passwd lobo && test ! -e /home/lobo &&
             for u in root tester; do test "$(passwd -S $u | cut -d" " -f2)" = P && test "$(stat -c "%a %U" /root/$u-password)" = "600 root" || exit 1; done'
        # The same greeter and X server for 10 s: one that is started again and
        # again has a new PID.
        wolf "the login screen runs and stays up (LightDM, its greeter, an X server), and nobody is logged in" \
            'up() { g=$(pgrep -o -u lightdm -f "(^|/)lightdm-gtk-greeter( |\$)") && x=$(pgrep -o -x "Xorg|X") && echo "$g $x"; }
             for i in $(seq 30); do a=$(up) && break; sleep 2; done
             test -n "$a" && sleep 10 && test "$(up)" = "$a" &&
             rc-service lightdm status >/dev/null 2>&1 && test -z "$(who)" && ! pgrep -u tester >/dev/null'
        wolf "a login prompt on tty1, none that logs in by itself" 'grep -q "^1:.*getty.*tty1" /etc/inittab && ! grep -q "login -f" /etc/inittab'
        wolf "the locale en_US.UTF-8 and the time zone Europe/Paris" \
            'test "$(grep -v "^#" /etc/default/locale)" = LANG=en_US.UTF-8 && test "$(readlink /etc/localtime)" = /usr/share/zoneinfo/Europe/Paris'
        wolf "Lupinus is gone; dpkg --audit is clean" '! dpkg-query -W -f "\${db:Status-Status}\n" lupinus-installer 2>/dev/null | grep -qx installed && test -z "$(dpkg --audit)"'
        check "tester logs in over SSH with the password in /root/tester-password" password_login
        on root "$LOADERS" >"$W/loaders-alone.txt" 2>&1 || true
        shot alone last
        shots_stop
        check "the screen was photographed: look at $W/screen-alone-last.png" test -s "$W/screen-alone-last.png"
        if [[ -n $GUEST ]] && ((${#fails[@]} == 0)); then
            echo "== $GUEST: the guest's setup (guest-setup.log)"
            set +e
            ON_TIMEOUT=600 on root 'bash -s' <"$VENDEFOUL_GUEST_SETUP" >"$W/guest-setup.log" 2>&1
            rc=$?
            set -e
            check "the guest's setup ran (exit $rc)" test "$rc" = 0
        fi
        vm_off root poweroff
        check "Vendefoul Wolf powered off by itself" test "$OFF" = yes
    else
        shot alone no-ssh
        echo "  FAIL  the installed disk never answered on SSH (screen-alone-*.png, console-alone.log)"
        fails+=(alone-boot)
    fi
    vm_kill
fi
if [[ -n $GUEST ]]; then
    if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
    echo INSTALLED
    exit 0
fi

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
# What bs1-adopt may touch, but for the packages.
ADOPT_FILES='ls -l /etc/runlevels/*/ | sed "s/^total .*//"; sha256sum /etc/hostname /etc/hosts /etc/fstab /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /root/.ssh/authorized_keys /boot/grub/grub.cfg /etc/ssh/ssh_host_*'
# adopt: BackShot1 staged on the drive, as `backshot1 stage` does on
# mybig512 (the keys are there already, from the rescue boot), then
# bs1-adopt twice.
adopt() {
    local names=() rc x f0=${#fails[@]}
    on root "$PACKAGES" >"$W/packages-before.txt" 2>"$W/packages-before.err" || true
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
    grep -E '^bs1-adopt: ' "$W/adopt.log" | tail -n 12 || true
    check "bs1-adopt passes" test "$rc" = 0
    on root 'sshd -T -C user=root,host=localhost,addr=127.0.0.1 | grep -iE "^(permitrootlogin|authorizedkeysfile)"' >"$W/adopt-sshd.txt" 2>&1 || true
    check "sshd for root: by key only" grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/adopt-sshd.txt"
    check "ssh and avahi-daemon still run" on root 'rc-service ssh status >/dev/null 2>&1 && rc-service avahi-daemon status >/dev/null 2>&1'
    on root "$ADOPT_FILES" >"$W/adopt-files.txt" || true
    set +e
    on root "sh $BS1/bs1-adopt" >"$W/adopt-2.log" 2>&1
    rc=$?
    set -e
    on root "$ADOPT_FILES" >"$W/adopt-files-2.txt" || true
    check "a second bs1-adopt passes and changes nothing" sh -c "test $rc = 0 && grep -q ' /etc/ssh/ssh_host_ed25519_key.pub\$' '$W/adopt-files.txt' && cmp -s '$W/adopt-files.txt' '$W/adopt-files-2.txt'"
    on root "$PACKAGES" >"$W/packages-after.txt" 2>"$W/packages-after.err" || true
    check "bs1-adopt installed and changed no package ($(grep -c '^ii ' "$W/packages-after.txt" || true) installed)" \
        sh -c "grep -q '^ii  openrc ' '$W/packages-before.txt' && cmp -s '$W/packages-before.txt' '$W/packages-after.txt'"
}
if ((${#fails[@]} == 0)); then
    echo "== adopt: the disk and $BIG; BackShot1's bs1-adopt, twice"
    vm adopt "$W/vars-disk.fd" big
    if wait_ssh root 400; then
        services adopt
        adopt
        on root "umount $B" || true
        firmware root adopt
        check "still no boot entry names the disk's ESP" no_disk_entry adopt
        on root "$LOADERS" >"$W/loaders-adopt.txt" 2>&1 || true
        on root "sfdisk -d /dev/$TDEV" >"$W/sfdisk-adopt.txt" 2>&1 || true
        vm_off root poweroff
        check "Vendefoul Wolf powered off by itself" test "$OFF" = yes
    else
        shot adopt no-ssh
        echo "  FAIL  the disk never answered on SSH with the drive beside it (screen-adopt-*.png, console-adopt.log)"
        fails+=(adopt-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)); then
    echo "== rescue2: the stick again, the installed disk beside it"
    vm rescue2 "$W/vars-disk.fd" stick
    if wait_ssh backotter 400; then
        check "the stick booted" on backotter 'test -f /cdrom/.disk/backotter.json'
        on backotter "sudo -n sfdisk -d /dev/$TDEV" >"$W/sfdisk-rescue2.txt" 2>&1 || true
        for n in rescue adopt rescue2; do
            check "the disk's table in the boot $n is as in the boot alone" sh -c "test -s '$W/sfdisk-alone.txt' && cmp -s '$W/sfdisk-alone.txt' '$W/sfdisk-$n.txt'"
        done
        check "e2fsck finds the root clean" on backotter "sudo -n e2fsck -fn /dev/${TP}2 >/dev/null 2>&1"
        on backotter "sudo -n sh -c 'mkdir -p /run/vwesp && mount -o ro /dev/${TP}1 /run/vwesp && cd /run/vwesp/EFI/BOOT && sha256sum *; cd /; umount /run/vwesp'" >"$W/loaders-rescue2.txt" 2>&1 || true
        for n in adopt rescue2; do
            check "the loader's files in the boot $n are as in the boot alone" sh -c "grep -q BOOTX64.EFI '$W/loaders-alone.txt' && cmp -s '$W/loaders-alone.txt' '$W/loaders-$n.txt'"
        done
        firmware backotter rescue2
        check "still no boot entry names the disk's ESP" no_disk_entry rescue2
        vm_off backotter 'sudo -n systemctl poweroff'
    else
        echo "  FAIL  the stick never answered on SSH with the installed disk beside it (console-rescue2.log)"
        fails+=(rescue2-boot)
    fi
    vm_kill
fi

# The second half (the header): only when it is asked for by VENDEFOUL_BS1.
if [[ -z $BS1_TOOLS ]]; then
    echo "== bs1: not run (a restore test: VENDEFOUL_BS1=TOOLS_DIR, once the user has said go)"
elif ((${#fails[@]} == 0)); then
    echo "== bs1: bs1-qemu.py on the installed disk: backup, wipe, restore (bs1-qemu.log)"
    G=$W/guest
    rm -rf "${G:?}"; mkdir -m 700 "$G"
    ln -s "$INTERNAL" "$G/vendefoul.qcow2"
    cp "$K/id_ed25519" "$G/id_ed25519"
    # An empty store again, and the firmware above: --guest-vars without
    # --no-secure-boot.
    cp "$OVMF/OVMF_VARS_4M.fd" "$G/uefi-vars.fd"
    echo "--uefi --guest-vars uefi-vars.fd --memory 8192" >"$G/vm-run-options"
    set +e
    python3 "$HERE/backshot1/bs1-qemu.py" "$IMG" "$G" "$BS1_TOOLS" "$D/bs1" --port "$((PORT + 1))" \
        --discard-on-pass >"$W/bs1-qemu.log" 2>&1
    rc=$?
    set -e
    grep -E '^(==|  FAIL|PASS|FAILED)' "$W/bs1-qemu.log" | tail -n 60 || true
    check "bs1-qemu.py passes (exit $rc; bs1-qemu.log, $D/bs1)" test "$rc" = 0
fi

echo "screenshots to look at: $W/screen-alone-*.png"
if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
# A pass deletes the bulk (and the copies of the keys on the stick and the drive).
rm -f "${W:?}/stick.img" "${W:?}/stick.qcow2" "${W:?}/${BIG:?}.raw" "${INTERNAL:?}"
echo PASS
