#!/usr/bin/env bash
# Rehearse vitruvian-bootstrap.sh end to end in QEMU under OVMF: the rescue
# stick installs VitruvianOS (V\OS) 0.7.0 onto a blank NVMe disk with the
# ISO's own installer script and its default layout, from the ISO on a fake
# mybig512; that disk then starts by itself with empty firmware variables;
# then BackShot1's bs1-adopt, twice; then the stick again.  On a KVM host,
# through QEMU's user network (no download is needed):
#
#   vitruvian-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO is vos-0.7.0-trixie-amd64-uefi.iso (its sha256 is checked by
# vitruvian-bootstrap.sh).  Everything is written in WORK_DIR: the stick's copy
# (with a fresh key added by stick/add-ssh-key.sh), a 40 GiB NVMe disk (serial
# BKOVOSTEST), a fake mybig512 (USB, GPT, one 12 GiB XFS partition labelled
# mybig512), keys, logs and screenshots.  The guest has 8 GiB of RAM and a
# virtio graphics card, which has a DRM driver in V\OS's kernel (its desktop
# draws through DRM alone).  The firmware is OVMF's Secure Boot build with an
# empty variable store: Secure Boot is supported but off, as V\OS needs.
# Three boots:
#
#   rescue     the stick, the blank disk and the drive.  First three runs of
#              vitruvian-bootstrap.sh that must refuse and change nothing: the
#              USB drive's serial, a serial that no disk has, and the disk with
#              a partition of it mounted (a small ext4, made for this and
#              left for the install to erase).  Then the install; then nothing
#              of it is left mounted, no loop device, the firmware's boot
#              entries are as before, and the partition table is the installer's
#   vitruvian  the disk and the drive, with a new empty variable store.  No
#              entry names V\OS, so the firmware must start
#              EFI/BOOT/BOOTX64.EFI.  Root's SSH answers with the fixed host
#              key; then the checks of the installed system; bs1-adopt twice
#              (the second changes nothing, and neither installs a package);
#              then tester logs in at the login screen, by key presses through
#              QEMU's monitor, and the desktop's programs must run
#   rescue2    the stick with the installed disk, on the same variable store:
#              it starts, the disk's table is unchanged, both loader files are
#              the ones the disk started from, and e2fsck finds the root clean
#
# Look at the screenshots: WORK_DIR/screen-vitruvian-*.png.  "login" is the
# login screen, "desktop" is tester's desktop.  V\OS's kernel says nothing on
# the serial port, so console-vitruvian.log only has the firmware's lines.
#
# What the checks expect of V\OS was read in its source and in the ISO.  A
# check that fails may show that a reading was wrong, not that the install is.
#
# The caller runs it under a reservation: it cannot tell.  DISK_DIR=DIR (the
# run's own) puts the NVMe disk's image in DIR instead: a cool disk, where a
# small host's RAM disk can't hold the install.  ADD_SSH_KEY=FILE is
# stick/add-ssh-key.sh, where it isn't ../../stick's.  PORT defaults to 3063,
# which no other bootstrap rehearsal uses; vm() stops if it is taken.
#
# VITRUVIAN_GUEST=NAME, for testvm/make-vitruvian.sh (a rehearsal never sets
# it), installs the test guest NAME: the rescue boot as above with all its
# checks, but with the host name NAME, a virtio disk (vda, the farm's bus; the
# same size and serial) and OVMF without Secure Boot (vm-run
# --no-secure-boot's firmware); then the vitruvian boot with the disk alone and
# its checks.  In place of bs1-adopt and tester's login, the script
# VITRUVIAN_GUEST_SETUP=FILE runs as root on it (bash -s, its output in
# WORK_DIR/guest-setup.log).  No rescue2 boot.  Prints INSTALLED in PASS's
# place; WORK_DIR/keys/id_ed25519 and DISK_DIR/internal.qcow2 are then the
# guest's.  (Not WORK_DIR/vars-disk.fd: this VM's firmware variables don't
# start the disk in vm-run's.)
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: vitruvian-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-3063}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOVOSTEST HOST=vostest
GUEST=${VITRUVIAN_GUEST:-}      # a guest's install (above)
TDEV=nvme0n1 TP=nvme0n1p        # the target disk, and its partitions' names without the number
if [[ -n $GUEST ]]; then
    [[ -n ${VITRUVIAN_GUEST_SETUP:-} && -s $VITRUVIAN_GUEST_SETUP ]] ||
        { echo "vitruvian-bootstrap-qemu: VITRUVIAN_GUEST needs VITRUVIAN_GUEST_SETUP, the guest's setup script" >&2; exit 2; }
    HOST=$GUEST TDEV=vda TP=vda
fi
SIZE=40G SIZE_MIB=40960
KVER=6.12.121+deb13-amd64
BIG=mybig512                    # bs1.conf's BACKUP_LABEL
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/vitruvian
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "vitruvian-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt needs none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi hold xcheck zimaos"

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "${W:?}/keys"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C vitruvian-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@vitruvian-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'vitruvian-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"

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
rm -f "${W:?}"/screen-vitruvian-*.png "${W:?}"/typer-vitruvian.log "${W:?}"/firmware-*.txt "${W:?}"/refusal-*    # an earlier run's

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=vitruvian-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=vitruvian-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
OFF=
vm() {      # vm NAME rescue|disk VARS: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "nvme,drive=internal,serial=$SERIAL")
    local big=(-drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512")
    # Secure Boot's firmware with an empty store (off, but supported); a
    # guest's: vm-run --no-secure-boot's.
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    if [[ -n $GUEST ]]; then
        d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "virtio-blk-pci,drive=internal,serial=$SERIAL")
        fw=(-machine q35 -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd")
        [[ $2 == rescue ]] || big=()        # its first boot: the disk alone
    fi
    d+=("${big[@]}")
    [[ $2 != rescue ]] || d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1")
    # The monitor, for the keyboard (type-luks-passphrase.py), and QMP, for
    # screendumps.
    rm -f "${W:?}/monitor-$1.sock" "${W:?}/qmp-$1.sock"
    # The port free, so another session's VM on this host is never reached
    # (SO_REUSEADDR: the last boot's TIME_WAIT sockets are no conflict).
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$PORT" 2>/dev/null ||
        die "127.0.0.1:$PORT is taken (another session's VM?): give another PORT"
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none \
        -vga none -device virtio-vga \
        -monitor "unix:$W/monitor-$1.sock,server,nowait" -qmp "unix:$W/qmp-$1.sock,server,nowait" \
        "${fw[@]}" -drive "if=pflash,format=raw,unit=1,file=$3" \
        -device qemu-xhci,id=usb -device virtio-rng-pci "${d[@]}" \
        -netdev "user,id=n,hostfwd=tcp:127.0.0.1:$PORT-:22" -device virtio-net-pci,netdev=n \
        -serial "file:$W/console-$1.log" </dev/null >"$W/qemu-$1.log" 2>&1 &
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
# type_line NAME FILE: FILE's one line and Enter, on the guest's keyboard.
type_line() { timeout 60 python3 "$HERE/../omarchy/type-luks-passphrase.py" "$W/monitor-$1.sock" "$2" 0 >>"$W/typer-$1.log" 2>&1; }
trap vm_kill EXIT

# table ROOT_MIB SWAP_MIB: the partitions as the installer's plan makes them,
# "NUMBER START SIZE TYPE" in sectors; sfdisk_table: "sfdisk -d" so.
table() {
    printf '1 2048 2048 21686148-6449-6e6f-744e-656564454649\n2 4096 1048576 c12a7328-f81f-11d2-ba4b-00a0c93ec93b\n'
    printf '3 1052672 %s 0fc63daf-8483-4772-8e79-3d69d8477de4\n4 %s %s 0657fd6d-a4ab-43c4-84e5-0933c84b4f4f\n' \
        $(($1 * 2048)) $(((514 + $1) * 2048)) $(($2 * 2048))
}
sfdisk_table() {
    tr 'A-F' 'a-f' | sed -nE 's/^\/dev\/[^ ]*[^0-9]([0-9]+) : start= *([0-9]+), size= *([0-9]+), type=([0-9a-f-]+).*/\1 \2 \3 \4/p'
}

# firmware USER TAG: the firmware's boot entries into firmware-TAG.txt, by
# BackShot1's bs1-efi (V\OS has no efibootmgr).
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
# own_disk_entry NUMBER: a guest's first boot came through the firmware's own
# entry for its one disk: no partition or file in it, and not the network's,
# the firmware's menu or its shell.
own_disk_entry() {
    local a
    [[ -n $1 ]] && a=$(grep "^Boot$1[* ]" "$W/firmware-vitruvian.txt") && ! grep -qE 'HD\(|File\(|PXE|HTTP|UiApp|Shell' <<<"$a"
}
# esp_partuuid: p2's, from "sfdisk -d" on stdin.
esp_partuuid() { tr 'A-F' 'a-f' | sed -nE 's/^\/dev\/[^ ]*[^0-9]2 : .* uuid=([0-9a-f-]{36}).*/\1/p'; }

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue rescue "$W/vars-rescue.fd"
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
# The drive staged as mybig512 is (backshot1/README.md): the script and the
# ISO in backshot1/vitruvian/, the keys in backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/vitruvian-bootstrap.sh" "$P/vitruvian-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"

BOOTSTRAP="cd / && bash $P/vitruvian-bootstrap.sh"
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
    why=$(sed -n 's/^vitruvian-bootstrap: //p' "$f.log" | head -n 1)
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
echo "  vitruvian-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^(layout: |udevadm settle |note: |the helper took |the ISO: |  FAIL |    WARNING: |    lost or changed: |  mode: )' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
ROOT_MIB=$(sed -nE 's/^layout: root ([0-9]+) MiB, swap ([0-9]+) MiB.*/\1/p' "$W/bootstrap.log" | head -n 1)
SWAP_MIB=$(sed -nE 's/^layout: root ([0-9]+) MiB, swap ([0-9]+) MiB.*/\2/p' "$W/bootstrap.log" | head -n 1)
check "vitruvian-bootstrap.sh ran to the end" grep -qx BKO-VITRUVIAN-INSTALL-OK "$W/bootstrap.log"
check "udevadm settle worked in the live root" grep -qE '^udevadm settle in the live root: exit 0 ' "$W/bootstrap.log"
check "it printed the sizes (root ${ROOT_MIB:-none} MiB, swap ${SWAP_MIB:-none} MiB), which fill the disk" \
    test "$((${ROOT_MIB:-0} + ${SWAP_MIB:-0} + 515))" = "$SIZE_MIB"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -q '$TDEV'"
check "nothing of the bootstrap's /run/bko-vitruvian is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-vitruvian' && ! test -e /run/bko-vitruvian"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-vitruvian /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-vitruvian|filesystem.squashfs\")\"'"
on backotter "sudo -n sfdisk -d /dev/$TDEV" >"$W/sfdisk-rescue.txt" 2>&1 || true
ESP_PARTUUID=$(esp_partuuid <"$W/sfdisk-rescue.txt")
firmware backotter after
check "the firmware's boot entries are as before the install" same_entries before after
check "none names the new ESP (${ESP_PARTUUID:-no UUID})" no_disk_entry after
check "the disk's table is the installer's, to the sector" \
    test "$(sfdisk_table <"$W/sfdisk-rescue.txt")" = "$(table "${ROOT_MIB:-0}" "${SWAP_MIB:-0}")"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
# What bs1-adopt may touch, and the packages: it must install none here (V\OS's
# own package source is a nightly one).
ADOPT_FILES='sha256sum /etc/hostname /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/systemd/sleep.conf.d/* /root/.ssh/authorized_keys /etc/ssh/ssh_host_ed25519_key.pub'
PACKAGES='dpkg-query -W -f "\${db:Status-Abbrev} \${Package} \${Version}\n"'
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
    on root 'sshd -T -C user=root,host=localhost,addr=127.0.0.1 | grep -iE "^(permitrootlogin|authorizedkeysfile)"' >"$W/vitruvian-sshd.txt" 2>&1 || true
    check "sshd for root: by key only, from /root/.ssh/authorized_keys" \
        sh -c "grep -qixE 'permitrootlogin (prohibit-password|without-password)' '$W/vitruvian-sshd.txt' && grep -qix 'authorizedkeysfile /root/.ssh/authorized_keys' '$W/vitruvian-sshd.txt'"
    check "ssh and avahi-daemon still run" on root 'systemctl is-active -q ssh.service && systemctl is-active -q avahi-daemon.service'
    on root "$ADOPT_FILES" >"$W/adopt-files.txt" || true
    set +e
    on root "sh $BS1/bs1-adopt" >"$W/adopt-2.log" 2>&1
    rc=$?
    set -e
    on root "$ADOPT_FILES" >"$W/adopt-files-2.txt" || true
    check "a second bs1-adopt passes and changes nothing" sh -c "test $rc = 0 && grep -q ' /etc/ssh/ssh_host_ed25519_key.pub\$' '$W/adopt-files.txt' && cmp -s '$W/adopt-files.txt' '$W/adopt-files-2.txt'"
    on root "$PACKAGES" >"$W/packages-after.txt" 2>"$W/packages-after.err" || true
    check "bs1-adopt installed and changed no package ($(grep -c '^ii ' "$W/packages-after.txt" || true) installed)" \
        sh -c "grep -q '^ii  vos ' '$W/packages-before.txt' && cmp -s '$W/packages-before.txt' '$W/packages-after.txt'"
}

# What the checks on the installed system share, run before each: the
# partitions' names without the number (d), their UUIDs, one file's attributes
# as vitruvian-bootstrap.sh sums them, and the programs a user runs.
PRE="d=/dev/$TP"'
R=$(blkid -p -s UUID -o value ${d}3); S=$(blkid -p -s UUID -o value ${d}4); E=$(blkid -p -s UUID -o value ${d}2)
has() { case " $1 " in *" $2 "*) return 0 ;; esac; return 1; }
attr_sum() { a=$(getfattr -h -d -m "^user\." -e hex --absolute-names -- "$1" 2>/dev/null | grep -E "^user\." | LC_ALL=C sort)
             printf "%s %s\n" "$(grep -c . <<<"$a")" "$(sha256sum <<<"$a" | cut -c1-64)"; }
programs() { for p in $(pgrep -u "$1"); do readlink "/proc/$p/exe"; done; }
'
# vos TEXT CMD: a check of CMD, run on the installed system after PRE.
vos() { check "$1" on root "$PRE$2"; }
same_attrs() {      # same_attrs PATH: its attributes there, as bootstrap.log has the ISO's
    local want
    want=$(sed -n "s|^attributes: $1 ||p" "$W/bootstrap.log" | head -n 1)
    [[ -n $want && $want != "0 "* && $(on root "${PRE}attr_sum $1") == "$want" ]]
}
# wait_program USER NAME SECONDS: until USER runs a program of that name.
wait_program() {
    local end=$((SECONDS + $3))
    while ((SECONDS < end)); do
        on root "${PRE}programs $1 | grep -qE '/$2\$'" && return 0
        sleep 3
    done
    return 1
}
# desktop: tester logs in at the login screen (vitruvian-login: the user name,
# Enter, the password, Enter), as a person does.
desktop() {
    local n
    check "the login screen runs (vitruvian-login)" wait_program vos_login vitruvian-login 60
    sleep 5
    shot vitruvian login
    printf 'tester\n' >"$K/tester-name"
    (umask 077; on root 'cat /root/tester-password' >"$K/tester-password") || true
    type_line vitruvian "$K/tester-name" || true
    sleep 2
    type_line vitruvian "$K/tester-password" || true
    rm -f "${K:?}/tester-password"
    for n in app_server Tracker Deskbar; do
        check "after tester's login the desktop runs $n" wait_program tester "$n" 60
    done
    sleep 15
    shot vitruvian desktop
    on root "${PRE}programs tester | sort | uniq -c; findmnt -rn -o TARGET,SOURCE | grep /dev/sd; systemctl --failed --no-legend --plain; journalctl -b --no-pager -u janus.service | tail -n 60" >"$W/vitruvian-desktop.txt" 2>&1 || true
    echo "  note: drive mounts after the login (none expected): $(grep '/dev/sd' "$W/vitruvian-desktop.txt" | tr '\n' ' ' || true)"
    check "the screenshots are there: $W/screen-vitruvian-login.png and -desktop.png (look at them)" \
        test -s "$W/screen-vitruvian-login.png" -a -s "$W/screen-vitruvian-desktop.png"
}
LOADERS='cd /boot/efi/EFI && sha256sum Vitruvian/grubx64.efi BOOT/BOOTX64.EFI'

if ((${#fails[@]} == 0)); then
    if [[ -n $GUEST ]]; then
        echo "== vitruvian: the guest's disk alone, with an empty variable store"
    else
        echo "== vitruvian: the disk and $BIG, with an empty variable store"
    fi
    t0=$SECONDS
    vm vitruvian disk "$W/vars-disk.fd"
    shots vitruvian 15 30 60 120 240
    if wait_ssh root 400; then
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/vitruvian-state.txt" 2>&1 || true
        on root 'systemctl --failed --no-legend --plain' >"$W/vitruvian-failed.txt" 2>&1 || true
        # Each failed unit with its reason, for a person to judge.
        on root 'for u in $(systemctl --failed --no-legend --plain | cut -d" " -f1); do
                     echo "$u: $(systemctl show -p Description -p Result -p ExecMainStatus "$u" | paste -sd " " -)"
                     journalctl -b --no-pager -o cat -u "$u" | tail -n 8 | sed "s/^/    /"
                 done' >"$W/vitruvian-failed-why.txt" 2>&1 || true
        firmware root vitruvian
        on root "$PRE"'cat /usr/lib/os-release /proc/cmdline; hostname; uname -r; cat /etc/fstab /etc/vos/resume-cmdline /etc/initramfs-tools/conf.d/resume /sys/power/resume;
                 lsblk -o NAME,MAJ:MIN,START,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE,UUID; findmnt -R /; swapon --show; tune2fs -l ${d}3;
                 find /boot/efi -type f; ls -la / /boot /boot/grub; cat /boot/grub/grub.cfg /etc/default/grub; lsmod; ls -la /dev/nexus* /dev/dri; id tester; passwd -S root; passwd -S tester;
                 for u in janus app_server registrar deskbar tracker input_server mount_server notification_server vos-attrs-sync vos-desktop-sync seatd NetworkManager avahi-daemon ssh; do
                     systemctl show -p Id -p ActiveState -p SubState -p Result -p ConditionResult $u.service | tr "\n" " "; echo; done;
                 stat -c "%a %U:%G %n" /etc/hostname /etc/hosts /etc/default/keyboard /boot/grub /boot/grub/grub.cfg /etc/systemd/system/janus.service.d;
                 ls -l /etc/resolv.conf; cat /etc/resolv.conf; ip -br addr; dpkg-query -W "vos*" "nexus*" "grub*" "linux-image*"; journalctl -b --no-pager -p warning | tail -n 80' >"$W/vitruvian-facts.txt" 2>&1 || true
        cur=$(sed -n 's/^BootCurrent: *//p' "$W/firmware-vitruvian.txt" | head -n 1)
        if [[ -n $GUEST ]]; then
            # OVMF without Secure Boot may have no such variable at all.  Its
            # entry for a virtio disk doesn't name the serial: the disk is the
            # only one here, so any entry but the network's and the menu's.
            check "booted by UEFI, 64-bit, with no Secure Boot" \
                on root 'test "$(cat /sys/firmware/efi/fw_platform_size)" = 64 || exit 1
                         for f in /sys/firmware/efi/efivars/SecureBoot-*; do test ! -e "$f" || { v=$(od -An -tu1 -v "$f") && set -- $v && test "$5" = 0; } || exit 1; done'
            check "the firmware booted Boot$cur, its own entry for the virtio disk (so EFI/BOOT/BOOTX64.EFI)" own_disk_entry "$cur"
        else
            check "booted by UEFI, 64-bit, with Secure Boot off" \
                on root 'test "$(cat /sys/firmware/efi/fw_platform_size)" = 64 && v=$(od -An -tu1 -v /sys/firmware/efi/efivars/SecureBoot-*) && set -- $v && test "$5" = 0'
            check "the firmware booted Boot$cur, its own entry for the NVMe disk (so EFI/BOOT/BOOTX64.EFI)" \
                sh -c "test -n '$cur' && grep '^Boot$cur' '$W/firmware-vitruvian.txt' | grep -q '$SERIAL'"
        fi
        # The store was empty: an entry with a partition (HD) in its path would
        # be one that V\OS made.
        check "every boot entry is the firmware's own" sh -c "grep -qE '^Boot[0-9A-F]{4}[* ]' '$W/firmware-vitruvian.txt' && ! grep -qF 'HD(' '$W/firmware-vitruvian.txt'"
        check "none names the disk's ESP" no_disk_entry vitruvian
        check "the boot finished: $(cat "$W/vitruvian-state.txt")" grep -qxE 'running|degraded' "$W/vitruvian-state.txt"
        check "no unit failed: $(tr '\n' ' ' <"$W/vitruvian-failed.txt")" test ! -s "$W/vitruvian-failed.txt"
        sed 's/^/        /' "$W/vitruvian-failed-why.txt"
        vos "os-release says Debian 13" 'grep -qx ID=debian /usr/lib/os-release && grep -qx "VERSION_ID=\"13\"" /usr/lib/os-release'
        vos "the package vos is 0.7.0" 'case $(dpkg-query -W -f "\${db:Status-Status} \${Version}" vos) in "installed 0.7.0"*) ;; *) exit 1 ;; esac'
        vos "the running kernel is $KVER" "test \"\$(uname -r)\" = $KVER"
        vos "the host name is $HOST, also in /etc/hosts" \
            "test \"\$(cat /proc/sys/kernel/hostname)\" = $HOST && grep -qxF \"\$(printf '127.0.1.1\t$HOST')\" /etc/hosts"
        vos "a machine-id of its own" 'grep -qxE "[0-9a-f]{32}" /etc/machine-id'
        on root "sfdisk -d /dev/$TDEV" >"$W/sfdisk-vitruvian.txt" 2>&1 || true
        check "the partitions, to the sector" test "$(sfdisk_table <"$W/sfdisk-vitruvian.txt")" = "$(table "$ROOT_MIB" "$SWAP_MIB")"
        vos "/ is p3, ext4 labelled vitruvian-root, read/write; /boot is on it; /tmp is a tmpfs" \
            'test "$(findmnt -no SOURCE,FSTYPE /)" = "${d}3 ext4" && test "$(blkid -p -s LABEL -o value ${d}3)" = vitruvian-root &&
             has "$(findmnt -no OPTIONS / | tr , " ")" rw && ! mountpoint -q /boot && test "$(findmnt -no FSTYPE /tmp)" = tmpfs'
        vos "the ESP is p2, FAT32 labelled ESP, at /boot/efi; p1 is empty" \
            'test "$(findmnt -no SOURCE,FSTYPE /boot/efi)" = "${d}2 vfat" && test "$(blkid -p -s LABEL -o value ${d}2)" = ESP &&
             test "$(blkid -p -s VERSION -o value ${d}2)" = FAT32 && test -z "$(blkid -p -s TYPE -o value ${d}1)"'
        vos "ext4: 256-byte inodes; without orphan_file, metadata_csum_seed, casefold, encrypt, verity and ea_inode; with 64bit and metadata_csum" \
            't=$(tune2fs -l ${d}3) && grep -qE "^Inode size:[[:space:]]+256$" <<<"$t" && f=$(sed -n "s/^Filesystem features: *//p" <<<"$t") && test -n "$f" &&
             for x in orphan_file metadata_csum_seed casefold encrypt verity ea_inode; do ! has "$f" $x || exit 1; done && has "$f" 64bit && has "$f" metadata_csum && has "$f" has_journal'
        vos "the swap in use is p4, the only one, labelled swap" \
            'test "$(swapon --show=NAME,TYPE --noheadings --raw)" = "${d}4 partition" && test "$(blkid -p -s LABEL -o value ${d}4)" = swap'
        vos "fstab as the installer writes it, to the byte" \
            'printf "# /etc/fstab - written by vos-install-helper\nUUID=%s  /  ext4  errors=remount-ro  0  1\ntmpfs               /tmp  tmpfs  defaults,nosuid,nodev  0  0\nUUID=%s  none  swap  sw  0  0\nUUID=%s  /boot/efi  vfat  umask=0077,shortname=mixed,nofail  0  2\n" "$R" "$S" "$E" | cmp -s - /etc/fstab'
        vos "resume: the swap's UUID in both files, and on this boot's command line, with root= and rw" \
            'test "$(cat /etc/initramfs-tools/conf.d/resume)" = "RESUME=UUID=$S" && test "$(cat /etc/vos/resume-cmdline)" = "resume=UUID=$S" &&
             c=$(cat /proc/cmdline) && has "$c" "root=UUID=$R" && has "$c" rw && has "$c" "resume=UUID=$S" && has "$c" quiet && has "$c" splash'
        vos "the ESP: EFI/Vitruvian/grubx64.efi, the same file at EFI/BOOT/BOOTX64.EFI, the empty installed-by-vos; no other file" \
            'cd /boot/efi && cmp -s EFI/Vitruvian/grubx64.efi EFI/BOOT/BOOTX64.EFI && test -s EFI/BOOT/BOOTX64.EFI && test ! -s EFI/Vitruvian/installed-by-vos &&
             test "$(find . -type f | LC_ALL=C sort | tr "\n" " ")" = "./EFI/BOOT/BOOTX64.EFI ./EFI/Vitruvian/grubx64.efi ./EFI/Vitruvian/installed-by-vos "'
        vos "grub.cfg's entries: Vitruvian, Safe Mode, Recovery, SSH Debug, UEFI Firmware Settings" \
            'test "$(sed -nE "s/^[[:space:]]*menuentry \"([^\"]*)\".*/\1/p" /boot/grub/grub.cfg)" = "$(printf "Vitruvian\nVitruvian (Safe Mode)\nVitruvian (Recovery)\nVitruvian (SSH Debug)\nUEFI Firmware Settings")"'
        vos "the Nexus modules are loaded, and their three devices are there" \
            'for m in nexus area nexus_node_monitor; do test -d /sys/module/$m || exit 1; done; test -c /dev/nexus && test -c /dev/nexus_area && test -c /dev/nexus_node_monitor'
        vos "janus.service runs, for tester" \
            'systemctl is-active -q janus.service && grep -qx "Environment=VOS_DEFAULT_USER=tester" /etc/systemd/system/janus.service.d/50-install-user.conf'
        # /var/lib/vos/greeter-enabled ships in the image: these units then
        # start nothing (ConditionPathExists=!), and janus starts their
        # programs for each login.
        vos "the desktop's own units are left to janus (their condition isn't met)" \
            'test -e /var/lib/vos/greeter-enabled && for u in app_server registrar deskbar tracker input_server mount_server notification_server; do
             test "$(systemctl show -p ActiveState --value $u.service)" = inactive && test "$(systemctl show -p ConditionResult --value $u.service)" = no || exit 1; done'
        vos "NetworkManager, avahi-daemon and ssh run" 'for u in NetworkManager avahi-daemon ssh; do systemctl is-active -q $u.service || exit 1; done'
        vos "no live user, file or package" \
            '! getent passwd vos-live && test ! -e /home/vos-live && test ! -e /etc/vos/live && test ! -e /etc/sudoers.d/vos-live && test ! -e /etc/polkit-1/rules.d/49-vos-live.rules &&
             ! dpkg-query -W -f "\${db:Status-Status} \${Package}\n" "live-*" vos-live-session 2>/dev/null | grep -q "^installed "'
        vos "the initrd has nothing of live-boot's" 'l=$(lsinitramfs "/boot/initrd.img-$(uname -r)") && test -n "$l" && ! grep -qE "(^|/)(scripts/live|lib/live/)" <<<"$l"'
        vos "tester: sudo, V\\OS's own groups, a sha512 password, no automatic login; root locked; /root/tester-password 600" \
            'g=$(id -nG tester) && for x in sudo input video render scanner plugdev lpadmin nexus; do has "$g" $x || exit 1; done &&
             case $(getent shadow tester | cut -d: -f2) in "\$6\$"*) ;; *) exit 1 ;; esac && test ! -e /etc/vos/autologin &&
             test "$(passwd -S root | cut -d" " -f2)" = L && test "$(stat -c %a /root/tester-password)" = 600'
        vos "the keyboard us and the locale en_US.UTF-8" 'grep -qx "XKBLAYOUT=\"us\"" /etc/default/keyboard && grep -qxE "LANG=\"?en_US.UTF-8\"?" /etc/locale.conf'
        vos "dpkg --audit is clean" 'test -z "$(dpkg --audit)"'
        for f in /home /system /system/servers/app_server /system/preferences/Locale; do
            check "$f has the ISO's user.beos.* attributes, names and values" same_attrs "$f"
        done
        vos "tester's home has at least the attributes of /etc/skel" \
            'n() { (cd "$1" && getfattr -RP -h -d -m "^user\." -e hex . 2>/dev/null) | grep -c "^user\."; }; s=$(n /etc/skel); t=$(n /home/tester); echo "        /etc/skel $s, /home/tester $t"; test "$t" -ge "$s"'
        shots_stop
        if [[ -n $GUEST ]]; then
            echo "== $GUEST: the guest's setup (guest-setup.log)"
            if ((${#fails[@]} == 0)); then
                set +e
                ON_TIMEOUT=600 on root 'bash -s' <"$VITRUVIAN_GUEST_SETUP" >"$W/guest-setup.log" 2>&1
                rc=$?
                set -e
                check "the guest's setup ran (exit $rc)" test "$rc" = 0
            fi
        else
            echo "== vitruvian: BackShot1's bs1-adopt, twice"
            adopt
            on root "$LOADERS" >"$W/loaders-vitruvian.txt" 2>&1 || true
            on root "umount $B" || true
            echo "== vitruvian: tester's login at the screen"
            desktop
            firmware root vitruvian-end
            check "V\\OS, bs1-adopt and the login changed no boot entry" same_entries vitruvian vitruvian-end
        fi
        vm_off root 'systemctl poweroff'
        check "V\\OS powered off by itself" test "$OFF" = yes
    else
        shot vitruvian no-ssh
        echo "  FAIL  the installed disk never answered on SSH (screen-vitruvian-*.png, console-vitruvian.log)"
        fails+=(vitruvian-boot)
    fi
    vm_kill
fi
if [[ -n $GUEST ]]; then
    if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
    echo INSTALLED
    exit 0
fi

if ((${#fails[@]} == 0)); then
    echo "== rescue2: the stick again, the installed disk beside it"
    vm rescue2 rescue "$W/vars-disk.fd"
    if wait_ssh backotter 400; then
        check "the stick booted" on backotter 'test -f /cdrom/.disk/backotter.json'
        on backotter "sudo -n sfdisk -d /dev/$TDEV" >"$W/sfdisk-rescue2.txt" 2>&1 || true
        check "the disk's table is as V\\OS had it" sh -c "test -s '$W/sfdisk-rescue2.txt' && cmp -s '$W/sfdisk-vitruvian.txt' '$W/sfdisk-rescue2.txt'"
        check "e2fsck finds the root clean" on backotter "sudo -n e2fsck -fn /dev/${TP}3 >/dev/null 2>&1"
        on backotter "sudo -n sh -c 'mkdir -p /run/vosesp && mount -o ro /dev/${TP}2 /run/vosesp && cd /run/vosesp/EFI && sha256sum Vitruvian/grubx64.efi BOOT/BOOTX64.EFI; cd /; umount /run/vosesp'" >"$W/loaders-rescue2.txt" 2>&1 || true
        check "the loader files are the ones V\\OS had" sh -c "test -s '$W/loaders-vitruvian.txt' && cmp -s '$W/loaders-vitruvian.txt' '$W/loaders-rescue2.txt'"
        firmware backotter rescue2
        check "still no boot entry names the disk's ESP" no_disk_entry rescue2
        vm_off backotter 'sudo -n systemctl poweroff'
    else
        echo "  FAIL  the stick never answered on SSH with the installed disk beside it (console-rescue2.log)"
        fails+=(rescue2-boot)
    fi
    vm_kill
fi

echo "screenshots to look at: $W/screen-vitruvian-*.png"
if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
