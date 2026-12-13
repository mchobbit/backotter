#!/usr/bin/env bash
# Rehearse kaos-bootstrap.sh end to end in QEMU (docs/design/kaos.md): the
# rescue stick installs KaOS 2026.11 onto a blank NVMe disk the way KaOS's
# Calamares does "Erase disk" with "Encrypt system" (LUKS1, XFS, the ESP at
# /boot, Limine), from the ISO on a fake mybig512; then that disk boots
# Limine by the NVRAM entry the limine module made, its passphrase typed at
# dracut's prompt; then BackShot1's bs1-adopt.  Everything is in the ISO, so
# the guests need no network but QEMU's user one for SSH.  On a KVM host:
#
#   kaos-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO KaOS-2026.11-x86_64.iso, its signature checked (its sha256
# is checked by kaos-bootstrap.sh).  Everything is written in WORK_DIR: the
# stick's copy (with a fresh key added by stick/add-ssh-key.sh), a 40 GiB
# NVMe disk (serial BKOKAOSTEST), a fake mybig512 (USB, GPT, one 12 GiB XFS
# partition labelled mybig512, as the Thinkpad's), OVMF's variables, keys,
# console logs.  The drive is staged over SSH as mybig512 is: the ISO and the
# script in backshot1/kaos/, the keys in backshot1/keys/ with a fresh
# disk-passphrase (24 lower-case letters and digits; no final newline).
# OVMF's Secure Boot build with an empty store: Secure Boot off but
# supported, as on the Thinkpad.  8 GiB of RAM.  The boots:
#
#   rescue   the stick, the blank disk and the drive: kaos-bootstrap.sh;
#            then the teardown: nothing of the disk or /run/bko-kaos still
#            mounted, in any process's mount namespace, no LUKS mapping
#            left open, no loop device left on the ISO or its layers; an
#            NVRAM entry "KaOS with Limine Bootloader" for \limine\BOOTX64.EFI;
#            the drive unmounts
#   kaos     the disk and the drive, from NVRAM, the passphrase typed blind
#            (omarchy/type-luks-passphrase.py) until root's SSH answers with
#            the fixed host key; then dinit's boot service started and none
#            failed, the firmware booted \limine\BOOTX64.EFI, and the
#            installer's layout: / XFS on /dev/mapper/luks-<UUID> (LUKS1),
#            the ESP vfat (GPT name KaOS, umask=0077) at /boot with the
#            kernel, both initramfs images and limine/limine.conf (the
#            installer's cryptdevice= line plus rd.luks.uuid=luks-<UUID> in
#            both entries, the one deviation: docs/design/kaos.md; the
#            booted command line has it too), /tmp a tmpfs; crypttab's
#            line with none and no options, no /crypto_keyfile.bin; no
#            installer package; the user tester (wheel); sshd and
#            avahi-daemon in dinit's boot.d.  Then
#            BackShot1's scripts staged on the drive as `backshot1 stage`
#            does (bs1.conf: kaostest, BKOKAOSTEST, mybig512); bs1-adopt
#            (sshd -T lets root in by key; the record's family, which is A
#            today: bs1-luks has no family for dracut without systemd,
#            docs/design/kaos.md "BackShot1"); bs1-adopt again (nothing
#            changed or remade); the passphrase in neither log
#   kaos-drive    only if the family isn't A: the disk and the drive,
#                 nothing typed: it answers, bs1-verify --unlock says
#                 UNLOCK=drive
#   kaos-nodrive  the disk alone, the passphrase typed: bs1-verify --unlock
#                 (from a copy in /run) says UNLOCK=attended, luks-<UUID>
#                 typed; the passphrase in no file of /etc, /root, /var/log
#                 or /boot
#
# DISK_DIR=DIR puts the NVMe disk's image in DIR (a cool disk, as cmp-run.sh's
# "!" does).  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it isn't
# ../../stick's.
# The NVMe disk sits behind a PCIe root port, as in a real machine (x13,
# 2026-12-13): its driver's module, pcieportdrv, is one KaOS's kernel has
# under no name, and bootstrap.log must say that it was dropped.
#
# TARGET_BUS=virtio puts the internal disk on virtio-blk (serial BKOKAOSTEST
# still, /dev/vda) instead of NVMe; the install is the same.
#
# GUEST_OUT=DIR (TARGET_BUS virtio, its default then) builds HoltTest1's
# guest instead: DIR is ~/backotter-work/vms/kaos on the one host that has
# it (the user's OS-branch exception, 2026-12-12: not in the vm-store,
# docs/design/kaos.md "HoltTest guest").  On virtio because dracut is
# host-only: an NVMe install's images have no virtio_blk, and ht1.sh's
# boots are virtio.  The firmware is vm-run --uefi --no-secure-boot's
# (OVMF_CODE_4M.fd on a plain q35, no SMM), so the NVRAM entry is made in
# the variable store that ht1.sh boots the guest on.  The boots: rescue as
# above; kaos without the drive, the passphrase typed, with the same checks
# (/tmp on a tmpfs only if the stick saw the disk as an SSD: the installer's
# rule); no BackShot1 (bs1-adopt changes the system, and HoltTest restores
# the installer's), no kaos-drive or kaos-nodrive.  On a PASS DIR gets, as
# ht1.sh reads a guest's folder (DIR's name is the guest's):
#   NAME.qcow2       the installed disk, after one clean power-off
#   uefi-vars.fd     OVMF's variables, with "KaOS with Limine Bootloader"
#                    (there is no EFI/BOOT fallback)
#   vm-run-options   --uefi --no-secure-boot
#   id_ed25519{,.pub}  root's login key
#   luks-passphrase  the volume's passphrase, as typed (no final newline)
# DIR must not exist; it is made as DIR.part and renamed at the end.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: kaos-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-2997}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOKAOSTEST HOST=kaostest
SIZE=40G
GUEST_OUT=${GUEST_OUT:-}
TARGET_BUS=${TARGET_BUS:-$([[ -n $GUEST_OUT ]] && echo virtio || echo nvme)}
LOADER='limine.BOOTX64.EFI'     # \limine\BOOTX64.EFI, as efibootmgr -v prints it (grep -i)
BIG=mybig512                    # bs1.conf's BACKUP_LABEL, as the Thinkpad's (thinkpad.conf)
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/kaos
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "kaos-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# target_dev BUS: "TDEV ROOTP" for the internal disk on BUS (as the stick
# and the installed system both name it: the stick's own disks are USB).
target_dev() {
    case $1 in
    nvme) echo "nvme0n1 /dev/nvme0n1p2" ;;
    virtio) echo "vda /dev/vda2" ;;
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
read -r TDEV ROOTP <<<"$tdev"
if [[ -n $GUEST_OUT ]]; then
    [[ $TARGET_BUS == virtio ]] || die "GUEST_OUT needs TARGET_BUS=virtio: dracut is host-only, so an NVMe install boots on NVMe only"
    [[ $GUEST_OUT == /* ]] || GUEST_OUT=$PWD/$GUEST_OUT
    guest_out_ok "$GUEST_OUT" || exit 1
fi
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi"
# The record's fields as the rehearsal prints them (run on the guest after
# sourcing /etc/backshot1/luks-unlock).
REC_FIELDS='echo "family=${family:-} generator=${generator:-} reason=${reason:-}"'
# The installed system's power-off: dinit's poweroff, or dinitctl's.
OFF='poweroff || dinitctl shutdown'

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -p -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C kaos-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@kaos-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'kaos-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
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
# MiB (made apart and copied in: mkfs.xfs has no offset), empty until staged.
rm -f "$W/$BIG.raw" "$W/$BIG.part"
truncate -s 12G "$W/$BIG.part"
mkfs.xfs -q -L "$BIG" "$W/$BIG.part"
truncate -s 12290M "$W/$BIG.raw"
sfdisk -q --label gpt "$W/$BIG.raw" <<<"start=2048,size=25165824,type=L"
dd if="$W/$BIG.part" of="$W/$BIG.raw" bs=1M seek=1 conv=notrunc,sparse status=none
rm -f "$W/$BIG.part"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=kaos-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=kaos-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900).
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
vm() {      # vm NAME [rescue|drive]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL")
    case $TARGET_BUS in
    # A fixed slot for the port, so the disk's PCI path (the NVRAM entry's
    # may name it) is the same in every boot, whatever else is plugged in.
    nvme) d+=(-device "pcie-root-port,id=diskport,bus=pcie.0,addr=0x10,chassis=1,slot=1"
              -device "nvme,drive=internal,serial=$SERIAL,bus=diskport,addr=0x0") ;;
    virtio) d+=(-device "virtio-blk-pci,drive=internal,serial=$SERIAL") ;;
    esac
    local big=(-drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512")
    # hpet=off: with QEMU's HPET, Linux routes the CMOS RTC's interrupt
    # through its HPET RTC emulation and no update interrupt ever arrives
    # (RTC_UIE_ON, then select() on /dev/rtc0 times out after 10 s; with
    # hpet=off it fires in 0.1 s: copland, QEMU q35+OVMF, 2026-12-12).
    # util-linux's hwclock --hctosys waits for that tick and fails, so
    # KaOS's dinit hwclock service failed in rehearsal 6.  A real RTC ticks.
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on,hpet=off -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    # The guest's: vm-run --uefi --no-secure-boot's firmware, whose store
    # uefi-vars.fd is (OVMF_CODE_4M.fd: no SMM, so no secure flash).
    # shellcheck disable=SC2054
    [[ -z $GUEST_OUT ]] || fw=(-machine q35,hpet=off -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd")
    case ${2:-} in
    rescue) d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1" "${big[@]}") ;;
    drive) d+=("${big[@]}") ;;
    esac
    rm -f "$W/monitor-$1.sock" "$W/qmp-$1.sock"
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none \
        -monitor "unix:$W/monitor-$1.sock,server,nowait" -qmp "unix:$W/qmp-$1.sock,server,nowait" \
        "${fw[@]}" -drive "if=pflash,format=raw,unit=1,file=$W/vars.fd" \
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
off_clean=0
vm_off() {      # vm_off USER CMD: CMD powers it off; then waits, and kills only this QEMU (off_clean=1: it went by itself)
    ON_TIMEOUT=60 on "$1" "$2" >/dev/null 2>&1 || true
    off_clean=0
    for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || { off_clean=1; break; }; sleep 1; done
    vm_kill
}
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
# typer NAME DELAY...: the passphrase and Enter typed after each DELAY s.
typer_pid=
typer() {
    python3 "$HERE/../omarchy/type-luks-passphrase.py" "$W/monitor-$1.sock" "$PASS" "${@:2}" >"$W/typer-$1.log" 2>&1 &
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
trap 'typer_stop; vm_kill' EXIT

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/kaos-bootstrap.sh" "$P/kaos-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/kaos-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  kaos-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^(copy took|live layers:|kpmcore|dracut.s hostonly)' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "kaos-bootstrap.sh ran to the end" grep -qx BKO-KAOS-INSTALL-OK "$W/bootstrap.log"
[[ $TARGET_BUS != nvme ]] ||
    check "the root port's pcieportdrv was met, and dropped from the disk's drivers" \
        grep -q '^disk driver pcieportdrv: its kernel has no module of that name' "$W/bootstrap.log"
check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|/dev/mapper/luks-'"
check "no LUKS mapping is left open" on backotter "! ls /dev/mapper | grep -q '^luks-'"
check "nothing of the bootstrap's /run/bko-kaos is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-kaos' && ! test -e /run/bko-kaos"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-kaos /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its layers" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-kaos|\\.sqfs\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "the limine module made the NVRAM entry \"KaOS with Limine Bootloader\" for \\limine\\BOOTX64.EFI" \
    sh -c "grep -F 'KaOS with Limine Bootloader' '$W/efibootmgr-rescue.txt' | grep -qi '$LOADER'"
# The installer's /tmp rule (fstab.conf's tmpOptions.ssd): an SSD's root
# gets /tmp on a tmpfs.  NVMe always is; a virtio disk may not be.
ssd=yes
[[ $(on backotter "cat /sys/block/$TDEV/queue/rotational" 2>/dev/null) == 0 ]] || ssd=no
[[ $ssd == yes ]] || echo "  note  the stick sees $TDEV as rotational: no /tmp line in fstab, as the installer does"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /root/.ssh/authorized_keys /etc/dinit.d/boot.d/* 2>&1'
LUKS_FILES='sha256sum /etc/crypttab /boot/initramfs-linux*.img /boot/limine/limine.conf /etc/backshot1/luks-unlock /etc/backshot1/orig/* /usr/local/lib/backshot1/* 2>&1'
uuid= family=
# adopt: BackShot1 staged on the drive, as `backshot1 stage` does on mybig512
# (the keys are there already), then bs1-adopt twice.  Sets uuid and family.
adopt() {
    local names=() rc x f0=${#fails[@]}
    uuid=$(on root "cryptsetup luksUUID $ROOTP" || true)
    check "the drive mounts on the installed system" on root "$MOUNT_BIG && mkdir -p $BS1/bin $BS1/runs"
    printf 'SOURCE_HOST=%s\nINTERNAL_SERIAL=%s\nBACKUP_LABEL=%s\n' "$HOST" "$SERIAL" "$BIG" >"$W/bs1.conf"
    for x in $BS1_SCRIPTS; do names+=("$HERE/backshot1/bs1-$x"); done
    check "BackShot1's scripts staged on the drive" timeout --foreground 600 scp "${SCP_OPTS[@]}" "${names[@]}" "$HERE/../ostree_paths.py" "$W/bs1.conf" "root@127.0.0.1:$BS1/"
    ((${#fails[@]} == f0)) || return 0
    on root "chmod 755 $BS1/bs1-*; chmod 700 $BS1/keys; chmod 600 $BS1/keys/*"
    set +e
    on root "bash $BS1/bs1-adopt" >"$W/adopt.log" 2>&1
    rc=$?
    set -e
    echo "  bs1-adopt: exit $rc (adopt.log)"
    grep -E '^luks: |^bs1-adopt: ' "$W/adopt.log" | tail -n 12 || true
    check "bs1-adopt passes" test "$rc" = 0
    # OpenSSH 10.6p2 (KaOS 2026.11) prints sshd -T's keywords as sshd_config
    # spells them (PermitRootLogin), older ones lower-cased: any case.
    on root 'sshd -T | grep -iE "^(permitrootlogin|pubkeyauthentication) "' >"$W/kaos-sshd.txt" 2>&1 || true
    check "sshd -T: PermitRootLogin prohibit-password/without-password (root by key only)" grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/kaos-sshd.txt"
    check "sshd -T: PubkeyAuthentication yes" grep -qixE 'pubkeyauthentication yes' "$W/kaos-sshd.txt"
    on root ". /etc/backshot1/luks-unlock && $REC_FIELDS" >"$W/luks-record.txt" 2>&1 || true
    cat "$W/luks-record.txt"
    family=$(sed -n 's/^family=\([A-Z]*\) .*/\1/p' "$W/luks-record.txt")
    check "bs1-adopt wrote a LUKS record with a family ($family)" test -n "$family"
    if [[ $family == A ]]; then
        echo "  note  family A: every boot types the passphrase (docs/design/kaos.md, \"BackShot1\")"
        check "family A changed nothing of the unlock: crypttab and limine.conf as the installer left them" \
            on root "grep -v '^#' /etc/crypttab | grep -qxE 'luks-$uuid +UUID=$uuid +none ' && ! grep -q BackShot1 /boot/limine/limine.conf"
    fi
    on root "$ADOPT_FILES; $LUKS_FILES" >"$W/adopt-files.txt" || true
    set +e
    on root "bash $BS1/bs1-adopt" >"$W/adopt-2.log" 2>&1
    rc=$?
    set -e
    on root "$ADOPT_FILES; $LUKS_FILES" >"$W/adopt-files-2.txt" || true
    check "a second bs1-adopt passes and changes nothing" sh -c "test $rc = 0 && cmp -s '$W/adopt-files.txt' '$W/adopt-files-2.txt'"
    check "the passphrase is in neither adopt log" sh -c "! grep -qaF -f '$PASS' '$W/adopt.log' '$W/adopt-2.log'"
}

# booted NAME: a later boot's checks (facts in WORK_DIR/NAME-facts.txt):
# dinit's boot service started, none failed, / on the volume, Limine booted
# with limine.conf's rd.luks.uuid= (kaos-bootstrap.sh's one deviation).
booted() {
    local n=$1 cur bad
    on root 'dinitctl status boot; echo; dinitctl list' >"$W/$n-dinit.txt" 2>&1 || true
    # A failed service's own words: its status and its log buffer (KaOS's
    # scripted services, hwclock's among them, log to dinit's buffer).
    on root 'for s in $(dinitctl list | sed -n "s/^\[[^]]*X[^]]*\] \([^ ]*\).*/\1/p"); do
                 echo "== $s"; dinitctl status "$s"; dinitctl catlog "$s"; done' >"$W/$n-dinit-failed.txt" 2>&1 || true
    on root 'efibootmgr -v | grep -Ev "^ +(dp|data):"; findmnt -R /; cat /etc/crypttab /proc/cmdline' >"$W/$n-facts.txt" 2>&1 || true
    check "dinit's boot service started" grep -qE 'State: *STARTED' "$W/$n-dinit.txt"
    # dinitctl list marks a failed service X in its state field ("[     {X}]")
    # and adds "(exit status: N)", "(signal: ...)" or "(could not be
    # launched)"; "fail" is for anything else that says so.
    bad=$(grep -E '^\[[^]]*X[^]]*\]|exit status: *[1-9]|\(signal|could not be launched' "$W/$n-dinit.txt"; grep -iE 'fail' "$W/$n-dinit.txt") || true
    check "no dinit service failed: $(tr -s ' \n' ' ' <<<"$bad")" test -z "$bad"
    check "/ is on /dev/mapper/luks-$uuid" on root "test \"\$(findmnt -no SOURCE /)\" = /dev/mapper/luks-$uuid"
    check "the kernel's command line has rd.luks.uuid=luks-$uuid" on root "tr ' ' '\\n' </proc/cmdline | grep -qxF rd.luks.uuid=luks-$uuid"
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, \\limine\\BOOTX64.EFI" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qi '$LOADER'"
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    if [[ -n $GUEST_OUT ]]; then
        echo "== kaos: the disk alone (HoltTest's guest), from NVRAM, the passphrase typed at dracut's prompt"
        vm kaos
    else
        echo "== kaos: the disk and $BIG, from NVRAM, the passphrase typed at dracut's prompt"
        vm kaos drive
    fi
    typer kaos 20 30 45 60 80 100 130 160 200 240
    shots kaos 15 25 40 70
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        uuid=$(on root "cryptsetup luksUUID $ROOTP" || true)
        booted kaos
        on root 'cat /etc/os-release; hostname; readlink -f /sbin/init; ls -l /etc/dinit.d/boot.d; findmnt -R /; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE;
                 cat /etc/fstab /etc/crypttab; ls -la /boot /boot/limine; cat /boot/limine/limine.conf /proc/cmdline; id tester;
                 pacman -Q calamares welcome hardware-detection init-live dracut-live grub refind-efi 2>&1' >"$W/kaos-facts.txt" 2>&1 || true
        check "os-release says KaOS; /sbin/init is dinit" sh -c "grep -qx 'ID=kaos' '$W/kaos-facts.txt' && grep -qE '/dinit$' '$W/kaos-facts.txt'"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "sshd and avahi-daemon are in dinit's boot.d, and started" \
            on root 'test -L /etc/dinit.d/boot.d/sshd && ls /etc/dinit.d/boot.d | grep -qE "^avahi" && dinitctl status sshd | grep -qE "State: *STARTED"'
        check "/ is XFS on /dev/mapper/luks-<UUID>, LUKS1 on ${ROOTP##*/} (no GPT name)" \
            on root "test \"\$(findmnt -no FSTYPE /)\" = xfs && test \"\$(cryptsetup luksDump $ROOTP | sed -n 's/^Version:\s*//p')\" = 1 &&
                     test -z \"\$(lsblk -dno PARTLABEL $ROOTP)\" && test \"\$(findmnt -no SOURCE /)\" = /dev/mapper/luks-\$(cryptsetup luksUUID $ROOTP)"
        # The kernel shows vfat's umask=0077 as fmask=0077,dmask=0077, and
        # hides tmpfs's mode=1777 (its default): /tmp's mode is stat's.
        # start and size are in 512-byte sectors: 2 MiB and 512 MiB.
        check "the ESP is vfat at /boot, GPT name KaOS, 512 MiB at 2 MiB, fmask=0077,dmask=0077 (umask=0077)" \
            on root "e=\$(findmnt -no SOURCE /boot); test \"\$(findmnt -no FSTYPE /boot)\" = vfat && test \"\$(lsblk -dno PARTLABEL \$e)\" = KaOS &&
                     test \"\$(cat /sys/class/block/\${e##*/}/start)\" = 4096 && test \"\$(cat /sys/class/block/\${e##*/}/size)\" = 1048576 &&
                     findmnt -no OPTIONS /boot | tr , '\\n' | grep -qx fmask=0077 && findmnt -no OPTIONS /boot | tr , '\\n' | grep -qx dmask=0077"
        if [[ $ssd == yes ]]; then
            check "/tmp a tmpfs, 1777" on root "test \"\$(findmnt -no FSTYPE /tmp)\" = tmpfs && test \"\$(stat -c %a /tmp)\" = 1777"
            check "fstab: the ESP at /boot defaults,umask=0077, / xfs defaults, /tmp tmpfs" \
                on root 'grep -qE "^UUID=\S+ +/boot +vfat +defaults,umask=0077 +0 2$" /etc/fstab &&
                         grep -qE "^/dev/mapper/luks-\S+ +/ +xfs +defaults +0 1$" /etc/fstab &&
                         grep -qE "^tmpfs +/tmp +tmpfs +defaults,noatime,mode=1777 +0 0$" /etc/fstab'
        else
            check "fstab: the ESP at /boot defaults,umask=0077, / xfs defaults, no /tmp (not an SSD)" \
                on root 'grep -qE "^UUID=\S+ +/boot +vfat +defaults,umask=0077 +0 2$" /etc/fstab &&
                         grep -qE "^/dev/mapper/luks-\S+ +/ +xfs +defaults +0 1$" /etc/fstab &&
                         ! grep -qE "^\S+ +/tmp " /etc/fstab'
        fi
        check "crypttab: luks-<UUID> UUID=<UUID> none, no options; no /crypto_keyfile.bin" \
            on root 'test "$(grep -cv "^#" /etc/crypttab)" = 1 && grep -v "^#" /etc/crypttab | grep -qE "^luks-([0-9a-f-]{36}) +UUID=\1 +none $" &&
                     test ! -e /crypto_keyfile.bin'
        check "the ESP: vmlinuz-linux, both initramfs images, limine/BOOTX64.EFI, limine.conf's two entries with cryptdevice= and rd.luks.uuid= for luks-<UUID>" \
            on root 'for f in vmlinuz-linux initramfs-linux.img initramfs-linux-fallback.img limine/BOOTX64.EFI limine/limine.conf; do test -s /boot/$f || exit 1; done;
                     u=$(findmnt -no SOURCE / | sed "s|^/dev/mapper/luks-||");
                     test "$(grep -c "^    kernel_cmdline: " /boot/limine/limine.conf)" = 2 &&
                     test "$(grep -cxF "    kernel_cmdline: quiet cryptdevice=UUID=$u:luks-$u root=/dev/mapper/luks-$u resume=/dev/mapper/luks-$u rw rd.luks.uuid=luks-$u" /boot/limine/limine.conf)" = 2'
        check "no installer or live package is left" \
            on root 'for p in calamares welcome hardware-detection init-live dracut-live grub refind-efi; do pacman -Q $p >/dev/null 2>&1 && exit 1; done; true'
        check "the user tester (wheel), its password in /root/tester-password (600)" \
            on root 'id -nG tester | tr " " "\n" | grep -qx wheel && test "$(stat -c %a /root/tester-password)" = 600'
        check "the passphrase is in no file of /etc, /root or /boot" no_leak /etc /root /boot
        if [[ -z $GUEST_OUT ]]; then
            echo "== kaos: BackShot1's bs1-adopt, twice"
            adopt
            on root "umount $B" || true
        fi
        vm_off root "$OFF"
    else
        typer_stop
        echo "  FAIL  the installed disk never answered on SSH (console-kaos.log, typer-kaos.log, screen-kaos-*.png)"
        fails+=(kaos-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)) && [[ -n $GUEST_OUT ]]; then
    # HoltTest's guest: the disk as that boot left it (powered off by dinit),
    # and the store it booted from.
    echo "== guest: $GUEST_OUT"
    check "the installed system powered itself off (a clean disk to copy)" test "$off_clean" = 1
    if command -v virt-fw-vars >/dev/null; then
        check "the store has \"KaOS with Limine Bootloader\" for \\limine\\BOOTX64.EFI on a partition (ht1.sh's GV_ENTRY)" \
            sh -c "virt-fw-vars -i '$W/vars.fd' --print 2>/dev/null | grep -E '^Boot[0-9A-F]{4} ' | grep -F 'title=\"KaOS with Limine Bootloader\"' | grep -qi 'devpath=Partition(.*limine.BOOTX64.EFI'"
    else
        echo "  note  no virt-fw-vars here: the store's entry not read back (the boot above came through it)"
    fi
    ((${#fails[@]})) ||
        check "the guest's folder is made (NAME.qcow2, uefi-vars.fd, vm-run-options, id_ed25519, luks-passphrase)" \
            guest_dir "$INTERNAL" "$W/vars.fd" "$K" "$PASS" "$GUEST_OUT"
fi

if ((${#fails[@]} == 0)) && [[ -z $GUEST_OUT && $family != A ]]; then
    echo "== kaos-drive: the disk and $BIG, nothing typed (family $family)"
    t0=$SECONDS
    vm kaos-drive drive
    shots kaos-drive 20 35 50 80 120
    if wait_ssh root 300; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, nothing typed"
        booted kaos-drive
        on root "$MOUNT_BIG && bash $BS1/bs1-verify --unlock" >"$W/unlock-drive.txt" 2>&1 || true
        cat "$W/unlock-drive.txt"
        check "bs1-verify --unlock: UNLOCK=drive, luks-<UUID> drive" sh -c "grep -qx UNLOCK=drive '$W/unlock-drive.txt' && grep -qx '  luks-$uuid drive' '$W/unlock-drive.txt'"
        on root "umount $B" || true
        vm_off root "$OFF"
    else
        echo "  FAIL  the disk never answered on SSH with $BIG and nothing typed (screen-kaos-drive-*.png)"
        fails+=(kaos-drive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)) && [[ -z $GUEST_OUT ]]; then
    echo "== kaos-nodrive: the disk alone, the passphrase typed"
    t0=$SECONDS
    vm kaos-nodrive
    if [[ $family == A ]]; then typer kaos-nodrive 20 30 45 60 80 100 130 160 200 240
    else typer kaos-nodrive 60 75 90 110 140 170 210 250; fi
    shots kaos-nodrive 15 40 70 100
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed"
        booted kaos-nodrive
        on root 'mkdir -p -m 700 /run/bs1-check' || true
        timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/ || true
        on root 'bash /run/bs1-check/bs1-verify --unlock' >"$W/unlock-nodrive.txt" 2>&1 || true
        cat "$W/unlock-nodrive.txt"
        check "bs1-verify --unlock: typed (UNLOCK=attended, luks-<UUID> typed)" \
            sh -c "grep -qx UNLOCK=attended '$W/unlock-nodrive.txt' && grep -qx '  luks-$uuid typed' '$W/unlock-nodrive.txt'"
        check "the passphrase is in no file of /etc, /root, /var/log or /boot" no_leak /etc /root /var/log /boot
        vm_off root "$OFF"
    else
        typer_stop
        echo "  FAIL  the disk alone never answered on SSH with the passphrase typed (screen-kaos-nodrive-*.png, typer-kaos-nodrive.log)"
        fails+=(kaos-nodrive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
