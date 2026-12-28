#!/usr/bin/env bash
# Rehearse minios-bootstrap.sh end to end in QEMU under OVMF: the rescue stick
# installs MiniOS 6.0.5 in native mode onto a blank NVMe disk, from the ISO on
# a fake mybig512; that disk then starts by itself with Secure Boot on; then
# BackShot1's bs1-adopt, twice; then the stick again.  On a KVM host, through
# QEMU's user network (the installer downloads about 10 MB of packages):
#
#   minios-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO is minios-trixie-xfce-standard-amd64-6.0.5.iso (its sha256 is
# checked by minios-bootstrap.sh).  Everything is written in WORK_DIR: the
# stick's copy (with a fresh key added by stick/add-ssh-key.sh), a 40 GiB NVMe
# disk (serial BKOMINIOSTEST), a fake mybig512 (USB, GPT, one 12 GiB XFS
# partition labelled mybig512), keys, logs and screenshots.  The guest has 8
# GiB of RAM.  The firmware is OVMF's Secure Boot build, with one variable
# store for the stick and one for the installed disk.  Three boots:
#
#   rescue     the stick, the blank disk and the drive, with an empty store:
#              Secure Boot is supported but off, as in the other rehearsals.
#              First three runs of minios-bootstrap.sh that
#              must refuse and change nothing: the USB drive's serial, a serial
#              that no disk has, and the disk with a partition of it mounted.
#              Then the install; then nothing of it is left mounted, none of
#              its devices is left, and the firmware's boot entries are as
#              before
#   minios     the disk and the drive, with Microsoft's keys in the store:
#              Secure Boot is on.  No entry names MiniOS, so the firmware must
#              start EFI/BOOT/BOOTX64.EFI, MiniOS's signed shim.  Root's SSH
#              answers with the fixed host key; the system is checked; then
#              bs1-adopt twice, and the second run must change nothing
#   rescue2    the stick with the installed disk, Secure Boot off again: it
#              starts, the disk's table and loader files are unchanged, and
#              e2fsck finds the root clean
#
# Look at the screenshot: WORK_DIR/screen-minios-login.png, the login screen.
# MiniOS says nothing on the serial port.
#
# Not rehearsed: the backup, the restore and its comparison (bs1-qemu.py).
#
# The caller runs it under a reservation: it cannot tell.  DISK_DIR=DIR (the
# run's own) puts the NVMe disk's image in DIR instead: a cool disk, where a
# small host's RAM disk can't hold the install.  ADD_SSH_KEY=FILE is
# stick/add-ssh-key.sh, where it isn't ../../stick's.  PORT defaults to 3067,
# which no other bootstrap rehearsal uses; vm() stops if it is taken.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: minios-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-3067}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOMINIOSTEST HOST=miniostest
TDEV=nvme0n1 TP=nvme0n1p        # the target disk, and its partitions' names without the number
SIZE=40G SIZE_MIB=40960
KVER=6.12.121+deb13-amd64
BIG=mybig512                    # bs1.conf's BACKUP_LABEL
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/minios
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "minios-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt needs none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi hold xcheck zimaos"

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "${W:?}/keys"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C minios-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@minios-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'minios-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"

cp "$IMG" "$W/stick.img"
"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}" --host-key "$K/ssh_host_ed25519_key" "$W/stick.img" "$K/id_ed25519.pub" >/dev/null
qemu-img create -q -f qcow2 -F raw -b "$W/stick.img" "$W/stick.qcow2" 16G
D=${DISK_DIR:-$W}
mkdir -p "$D"
INTERNAL=$(cd "$D" && pwd)/internal.qcow2
rm -f "${INTERNAL:?}"
qemu-img create -q -f qcow2 "$INTERNAL" "$SIZE"
cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars-rescue.fd"
# The installed disk's own store, never seen by the install: Microsoft's keys,
# so Secure Boot is on.
cp "$OVMF/OVMF_VARS_4M.ms.fd" "$W/vars-disk.fd"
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
rm -f "${W:?}"/screen-minios-*.png "${W:?}"/firmware-*.txt "${W:?}"/refusal-*    # an earlier run's

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=minios-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=minios-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }
qemu_pid=
OFF=
vm() {      # vm NAME rescue|disk VARS: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "nvme,drive=internal,serial=$SERIAL"
             -drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512")
    [[ $2 != rescue ]] || d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1")
    rm -f "${W:?}/qmp-$1.sock"
    # The port free, so another session's VM on this host is never reached
    # (SO_REUSEADDR: the last boot's TIME_WAIT sockets are no conflict).
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$PORT" 2>/dev/null ||
        die "127.0.0.1:$PORT is taken (another session's VM?): give another PORT"
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none \
        -vga none -device virtio-vga -qmp "unix:$W/qmp-$1.sock,server,nowait" \
        -machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on \
        -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd" \
        -drive "if=pflash,format=raw,unit=1,file=$3" \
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
# vm_kill: this QEMU surely gone (TERM, then KILL) and reaped; only then is
# qemu_pid cleared (a boot that never answers must not leave QEMU holding the
# port and the disks' locks).
vm_kill() {
    [[ -n $qemu_pid ]] || return 0
    if kill -0 "$qemu_pid" 2>/dev/null; then
        kill "$qemu_pid" 2>/dev/null || true
        for _ in $(seq 10); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
        kill -9 "$qemu_pid" 2>/dev/null || true
    fi
    wait "$qemu_pid" 2>/dev/null || true
    qemu_pid=
}
# shot NAME TAG: the screen as WORK_DIR/screen-NAME-TAG.png, through QMP.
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
trap vm_kill EXIT
# table: the partitions as the installer makes them, "NUMBER START SIZE TYPE"
# in sectors; sfdisk_table: "sfdisk -d" so.
table() {
    printf '1 2048 204800 c12a7328-f81f-11d2-ba4b-00a0c93ec93b\n'
    printf '2 206848 %s 0fc63daf-8483-4772-8e79-3d69d8477de4\n' $(((SIZE_MIB - 102) * 2048))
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
# esp_partuuid: p1's, from "sfdisk -d" on stdin.
esp_partuuid() { tr 'A-F' 'a-f' | sed -nE 's/^\/dev\/[^ ]*[^0-9]1 : .* uuid=([0-9a-f-]{36}).*/\1/p'; }
# secure_boot USER 0|1: the firmware's SecureBoot variable says so (its fifth
# byte; read whole, as uutils' od must).
secure_boot() { on "$1" "v=\$(od -An -tu1 -v /sys/firmware/efi/efivars/SecureBoot-*) && set -- \$v && test \"\$5\" = $2"; }

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue rescue "$W/vars-rescue.fd"
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
check "Secure Boot is off, with firmware that has it" secure_boot backotter 0
# The drive staged as mybig512 is (backshot1/README.md): the script and the
# ISO in backshot1/minios/, the keys in backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/minios-bootstrap.sh" "$P/minios-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"

BOOTSTRAP="cd / && bash $P/minios-bootstrap.sh"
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
    why=$(sed -n 's/^minios-bootstrap: //p' "$f.log" | head -n 1)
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
echo "  minios-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^(udevadm settle |downloaded: |note: |the installer took |  FAIL )' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "minios-bootstrap.sh ran to the end" grep -qx BKO-MINIOS-INSTALL-OK "$W/bootstrap.log"
check "udevadm settle worked in the live root" grep -qE '^udevadm settle in the live root: exit 0 ' "$W/bootstrap.log"
check "the installer's dry run passed before the erase" grep -qF 'dry run: P: 100% Dry run complete.' "$W/bootstrap.log"
check "the installer used the packages downloaded before the erase" grep -qF 'installer: bko: the packages downloaded' "$W/bootstrap.log"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -q '$TDEV'"
check "nothing of the bootstrap's /run/bko-minios is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-minios' && ! test -e /run/bko-minios"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-minios /proc/[0-9]*/mountinfo'"
check "no device is left on the ISO or its modules" on backotter "sudo -n sh -c 'test ! -e /dev/mapper/bko-minios-iso && test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-minios\")\"'"
on backotter "sudo -n sfdisk -d /dev/$TDEV" >"$W/sfdisk-rescue.txt" 2>&1 || true
ESP_PARTUUID=$(esp_partuuid <"$W/sfdisk-rescue.txt")
firmware backotter after
check "the firmware's boot entries are as before the install" same_entries before after
check "none names the new ESP (${ESP_PARTUUID:-no UUID})" no_disk_entry after
check "the disk's table is the installer's, to the sector" test "$(sfdisk_table <"$W/sfdisk-rescue.txt")" = "$(table)"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
# What bs1-adopt may touch, and the packages: it must install none here (the
# comparison of a later restore starts from the installed system).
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
    on root 'sshd -T -C user=root,host=localhost,addr=127.0.0.1 | grep -i "^permitrootlogin"' >"$W/minios-sshd.txt" 2>&1 || true
    check "sshd for root: by key only" \
        sh -c "grep -qixE 'permitrootlogin (prohibit-password|without-password)' '$W/minios-sshd.txt'"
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
        sh -c "grep -q '^ii  minios-tools ' '$W/packages-before.txt' && cmp -s '$W/packages-before.txt' '$W/packages-after.txt'"
}

# What the checks on the installed system share, run before each: the
# partitions' names without the number (d), and their UUIDs.
PRE="d=/dev/$TP"'
R=$(blkid -p -s UUID -o value ${d}2); E=$(blkid -p -s UUID -o value ${d}1)
has() { case " $1 " in *" $2 "*) return 0 ;; esac; return 1; }
'
# mos TEXT CMD: a check of CMD, run on the installed system after PRE.
mos() { check "$1" on root "$PRE$2"; }
LOADERS='cd /boot/efi && find . -type f -exec sha256sum {} + | LC_ALL=C sort -k 2'

if ((${#fails[@]} == 0)); then
    echo "== minios: the disk and $BIG, with Secure Boot on"
    t0=$SECONDS
    vm minios disk "$W/vars-disk.fd"
    if wait_ssh root 400; then
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/minios-state.txt" 2>&1 || true
        # Each failed unit with its reason, for a person to judge.
        on root 'systemctl --failed --no-legend --plain' >"$W/minios-failed.txt" 2>&1 || true
        on root 'for u in $(systemctl --failed --no-legend --plain | cut -d" " -f1); do
                     echo "$u: $(systemctl show -p Description -p Result -p ExecMainStatus "$u" | paste -sd " " -)"
                     journalctl -b --no-pager -o cat -u "$u" | tail -n 8 | sed "s/^/    /"
                 done' >"$W/minios-failed-why.txt" 2>&1 || true
        firmware root minios
        on root "$PRE"'cat /etc/minios-release /proc/cmdline /etc/fstab; hostname; uname -r; lsblk -o NAME,START,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE,UUID; findmnt -R /; swapon --show; tune2fs -l ${d}2;
                 find /boot/efi -type f; ls -la / /boot; cat /boot/grub/grub.cfg; ls -lR /var/lib/dracut; id tester; passwd -S root; passwd -S tester; ip -br addr; cat /etc/resolv.conf;
                 dpkg-query -W "grub*" "dracut*" "minios*" "firmware*" "linux-image*"; journalctl -b --no-pager -p warning | tail -n 80' >"$W/minios-facts.txt" 2>&1 || true
        cur=$(sed -n 's/^BootCurrent: *//p' "$W/firmware-minios.txt" | head -n 1)
        check "booted by UEFI, with Secure Boot on" secure_boot root 1
        check "the firmware booted Boot$cur, its own entry for the NVMe disk (so EFI/BOOT/BOOTX64.EFI)" \
            sh -c "test -n '$cur' && grep '^Boot$cur' '$W/firmware-minios.txt' | grep -q '$SERIAL'"
        # An entry with a partition (HD) in its path would be one that MiniOS made.
        check "every boot entry is the firmware's own" sh -c "grep -qE '^Boot[0-9A-F]{4}[* ]' '$W/firmware-minios.txt' && ! grep -qF 'HD(' '$W/firmware-minios.txt'"
        check "the boot finished: $(cat "$W/minios-state.txt")" grep -qxE 'running|degraded' "$W/minios-state.txt"
        check "no unit failed: $(tr '\n' ' ' <"$W/minios-failed.txt")" test ! -s "$W/minios-failed.txt"
        sed 's/^/        /' "$W/minios-failed-why.txt"
        mos "MiniOS 6.0.5, with native mode's mark" 'grep -qx "VERSION=\"6.0.5\"" /etc/minios-release && test -e /var/lib/minios-native-dracut/enabled'
        mos "the running kernel is $KVER, started from this root" "test \"\$(uname -r)\" = $KVER && has \"\$(cat /proc/cmdline)\" \"root=UUID=\$R\""
        mos "the host name is $HOST, also in /etc/hosts" "test \"\$(cat /proc/sys/kernel/hostname)\" = $HOST && grep -qw $HOST /etc/hosts"
        mos "a machine-id of its own" 'grep -qxE "[0-9a-f]{32}" /etc/machine-id'
        on root "sfdisk -d /dev/$TDEV" >"$W/sfdisk-minios.txt" 2>&1 || true
        check "the partitions, to the sector" test "$(sfdisk_table <"$W/sfdisk-minios.txt")" = "$(table)"
        mos "/ is p2, ext4, read/write, and holds /boot" \
            'test "$(findmnt -no SOURCE,FSTYPE /)" = "${d}2 ext4" && has "$(findmnt -no OPTIONS / | tr , " ")" rw && ! mountpoint -q /boot'
        mos "the ESP is p1, FAT32, at /boot/efi" \
            'test "$(findmnt -no SOURCE,FSTYPE /boot/efi)" = "${d}1 vfat" && test "$(blkid -p -s VERSION -o value ${d}1)" = FAT32'
        mos "fstab as the installer writes it, to the byte" \
            'printf "UUID=%s / ext4 defaults,noatime 0 1\nUUID=%s /boot/efi vfat umask=0077 0 2\ntmpfs /tmp tmpfs defaults,nosuid,nodev 0 0\n" "$R" "$E" | cmp -s - /etc/fstab'
        mos "the ESP's files: the loader at EFI/boot, and three more grub.cfg; no other" \
            'cd /boot/efi && test "$(find . -type f | LC_ALL=C sort | tr "\n" " ")" = "./EFI/boot/bootia32.efi ./EFI/boot/bootx64.efi ./EFI/boot/grub.cfg ./EFI/boot/grubia32.efi ./EFI/boot/grubx64.efi ./EFI/debian/grub.cfg ./EFI/minios/grub.cfg ./EFI/ubuntu/grub.cfg "'
        mos "GRUB's tools are there (V1), and grub-pc isn't" \
            'command -v grub-mkconfig && dpkg-query -W -f "\${db:Status-Status}\n" grub-common efibootmgr | grep -c "^installed$" | grep -qx 2 && ! dpkg-query -W -f "\${db:Status-Status}\n" grub-pc 2>/dev/null | grep -qx installed'
        mos "NetworkManager, avahi-daemon and ssh run" 'for u in NetworkManager avahi-daemon ssh; do systemctl is-active -q $u.service || exit 1; done'
        mos "no live package" '! dpkg-query -W -f "\${db:Status-Status} \${Package}\n" "live-*" minios-installer 2>/dev/null | grep -q "^installed "'
        mos "tester: in sudo, with a password; root locked; /root/tester-password 600" \
            'has "$(id -nG tester)" sudo && test "$(passwd -S tester | cut -d" " -f2)" = P && test "$(passwd -S root | cut -d" " -f2)" = L && test "$(stat -c %a /root/tester-password)" = 600'
        mos "dpkg --audit is clean" 'test -z "$(dpkg --audit)"'
        echo "  note: dracut's empty file for bs1-manifest's MiniOS rule: $(on root 'stat -c "%s bytes" /var/lib/dracut/console-setup-dir/etc/console-setup/null 2>/dev/null || echo "not there"')"
        shot minios login
        check "the screenshot is there: $W/screen-minios-login.png (look at it)" test -s "$W/screen-minios-login.png"
        echo "== minios: BackShot1's bs1-adopt, twice"
        adopt
        on root "$LOADERS" >"$W/loaders-minios.txt" 2>&1 || true
        on root "umount $B" || true
        firmware root minios-end
        check "MiniOS and bs1-adopt changed no boot entry" same_entries minios minios-end
        vm_off root 'systemctl poweroff'
        check "MiniOS powered off by itself" test "$OFF" = yes
    else
        shot minios no-ssh
        echo "  FAIL  the installed disk never answered on SSH (screen-minios-no-ssh.png, console-minios.log)"
        fails+=(minios-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)); then
    echo "== rescue2: the stick again, the installed disk beside it"
    vm rescue2 rescue "$W/vars-rescue.fd"
    if wait_ssh backotter 400; then
        check "the stick booted" on backotter 'test -f /cdrom/.disk/backotter.json'
        on backotter "sudo -n sfdisk -d /dev/$TDEV" >"$W/sfdisk-rescue2.txt" 2>&1 || true
        check "the disk's table is as MiniOS had it" sh -c "test -s '$W/sfdisk-rescue2.txt' && cmp -s '$W/sfdisk-minios.txt' '$W/sfdisk-rescue2.txt'"
        check "e2fsck finds the root clean" on backotter "sudo -n e2fsck -fn /dev/${TP}2 >/dev/null 2>&1"
        on backotter "sudo -n sh -c 'mkdir -p /run/mosesp && mount -o ro /dev/${TP}1 /run/mosesp && cd /run/mosesp && find . -type f -exec sha256sum {} + | LC_ALL=C sort -k 2; cd /; umount /run/mosesp'" >"$W/loaders-rescue2.txt" 2>&1 || true
        check "the ESP's files are the ones MiniOS had" sh -c "test -s '$W/loaders-minios.txt' && cmp -s '$W/loaders-minios.txt' '$W/loaders-rescue2.txt'"
        firmware backotter rescue2
        check "still no boot entry names the disk's ESP" no_disk_entry rescue2
        vm_off backotter 'sudo -n systemctl poweroff'
    else
        echo "  FAIL  the stick never answered on SSH with the installed disk beside it (console-rescue2.log)"
        fails+=(rescue2-boot)
    fi
    vm_kill
fi

echo "screenshot to look at: $W/screen-minios-login.png"
if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
