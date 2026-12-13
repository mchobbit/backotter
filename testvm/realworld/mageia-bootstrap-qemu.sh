#!/usr/bin/env bash
# Rehearse mageia-bootstrap.sh end to end in QEMU, as the Thinkpad (the
# Lenovo A100) will run it: the rescue stick installs Mageia 10 onto a blank
# NVMe disk from a fake mybig512, then the disk boots alone from NVRAM and
# BackShot1's bs1-adopt runs on it; with --luks, BackShot1's family S
# (bs1-luks) makes it unlock from that drive.  On a KVM host:
#
#   mageia-bootstrap-qemu.sh [--luks] TEST_IMG INPUTS_DIR WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); INPUTS_DIR holds Mageia-10-Live-Xfce-x86_64.iso (on Chopin
# /bkoscratch/rebuild-inputs/mageia10; mageia-bootstrap.sh checks its
# pinned SHA-512).  Everything is written in WORK_DIR: the stick's copy (a
# fresh key added by stick/add-ssh-key.sh), a 40 GiB sparse NVMe disk
# (serial BKOMGATEST), a fake mybig512 (USB, GPT, one 12 GiB XFS partition
# labelled mybig512, as the Thinkpad's), OVMF's variables (no Secure Boot),
# keys, console logs, QMP screendumps (screen-*.png).  8 GiB of RAM and 4
# CPUs.  urpmi's downloads are kept between runs in URPMI_CACHE (default
# WORK_DIR/urpmi-cache): copied onto the drive before the install and back
# after it, so a rerun downloads only what changed.  With --luks the
# passphrase is a fresh one in keys/disk-passphrase (lower-case letters and
# digits, no final newline, as BackShot1 keeps it, and as QEMU's sendkey
# can type).  Then:
#
#   rescue   the stick, the blank disk and the drive.  The drive is staged
#            over SSH as mybig512 is (backshot1/mageia/: the script and the
#            ISO; backshot1/keys/), then the stick runs, as root, the
#            Thinkpad's command line with the rehearsal's serial and host
#            name:
#              mageia-bootstrap.sh [--luks] --detach BKOMGATEST INPUTS KEYS mgatest
#            (BKO_MAGEIA_KERNEL_ARGUMENTS puts the kernel's log on the
#            serial port; with --luks the prompt stays on the screen).
#            Before it, a failed earlier run's leftover: an NVRAM entry oldos
#            for a partition since wiped, its GUID only in the drive's
#            old-partuuids (the run must delete it, and drop the file).
#            Stopped by TERM while urpmi installs: it must say exit 143 with
#            nothing of it left, and keep old-partuuids for the next run.
#            Then the same once more, waited for by its exit file; a second
#            --detach while it runs must be refused.  With --luks a watcher on the stick looks for
#            the passphrase in every process's command line and
#            environment.  Then the teardown: nothing of the disk mounted
#            or open, nothing of the chroot in any process's mount
#            namespace, no loop device left on the ISO, efibootmgr's mageia
#            entry first, no oldos, the drive unmounts; with --luks the
#            volume LUKS2, crypttab "crypt_root UUID=... none luks", the
#            passphrase in neither log
#   mageia   (plain) the disk and the drive, from NVRAM: the boot's checks
#            (below); BackShot1's scripts staged on the drive; bs1-adopt
#            (shorewall's rules.backshot1 INCLUDEd, sshd_config's
#            BackShot1 line kept), bs1-adopt again (nothing changed)
#   --luks:
#   mageia-typed   the disk and the drive, from NVRAM, the passphrase typed
#                  blind on the keyboard through QEMU's monitor
#                  (omarchy/type-luks-passphrase.py, more than once): the
#                  boot's checks; BackShot1's scripts staged; bs1-adopt
#                  (family S, dracut, crypttab's key field the drive's),
#                  bs1-adopt again (nothing changed or remade)
#   mageia-drive   the disk and the drive, nothing typed: it answers, and
#                  bs1-verify --unlock says UNLOCK=drive
#   mageia-nodrive the disk alone: the passphrase typed after the 30 s wait,
#                  bs1-verify --unlock (from a copy in /run) says it was
#                  typed; the passphrase in no file of /etc, /root,
#                  /var/log or /boot
#
# Every boot of the installed disk: SSH as root with the fixed host key,
# os-release ID=mageia, the host name, the boot finished with no failed
# unit (lm_sensors and mdmonitor, which fail on every boot of DrakX's own
# install too, noted and not counted), sshd, avahi-daemon and shorewall
# running, / ext4 (on crypt_root on nvme0n1p3's LUKS2, /boot ext4 on
# nvme0n1p2, with --luks), /boot/EFI the vfat ESP, /boot/initrd-K.img
# (with systemd in it, --luks), urpmi's media online, no EFI/BOOT/BOOTX64.EFI,
# the firmware booted \EFI\mageia\grubx64.efi.
#
# DISK_DIR=DIR puts the NVMe disk's image in DIR instead of WORK_DIR (a cool
# disk, where a RAM disk can't hold the install).  BKO_MAGEIA_MIRRORLIST and
# BKO_MAGEIA_MIRROR, when set, are passed on to mageia-bootstrap.sh.
# ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it isn't ../../stick's.
#
# MAGEIA_GUEST=NAME, for testvm/make-mageia-luks.sh (with --luks; a rehearsal
# never sets it), installs the test guest NAME and stops after the rescue
# step, its checks made, printing INSTALLED in PASS's place (no boot of the
# disk, no adopt): the host name is NAME, the disk a 32 GiB virtio one (vda)
# with the same serial, the network card in PCI slot 2 (vm-run's: shorewall's
# interfaces has the name), the installed kernel's console and its passphrase
# prompt on the serial port without Plymouth, and no oldos entry seeded (its
# NVRAM is the guest's) nor a first run stopped.  WORK_DIR/keys, vars.fd and DISK_DIR/internal.qcow2
# are then the guest's.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
LUKS=no
[[ ${1:-} != --luks ]] || { LUKS=yes; shift; }
IMG=${1:?usage: mageia-bootstrap-qemu.sh [--luks] TEST_IMG INPUTS_DIR WORK_DIR [PORT]}
INPUTS=${2:?}
W=${3:?}
PORT=${4:-2993}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOMGATEST HOST=mgatest
GUEST=${MAGEIA_GUEST:-}         # a guest's install, stopped after the rescue step (above)
TDEV=nvme0n1 SIZE=40G           # the target disk
if [[ -n $GUEST ]]; then
    [[ $LUKS == yes ]] || { echo "mageia-bootstrap-qemu: MAGEIA_GUEST goes with --luks" >&2; exit 2; }
    HOST=$GUEST TDEV=vda SIZE=32G
fi
ISO=Mageia-10-Live-Xfce-x86_64.iso
BIG=mybig512                    # bs1.conf's BACKUP_LABEL, as the Thinkpad's
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
G=$B/backshot1/mageia
KD=$B/backshot1/keys
die() { echo "mageia-bootstrap-qemu: $*" >&2; exit 1; }
INSTALL_TIMEOUT=${INSTALL_TIMEOUT:-5400}
STOP_TIMEOUT=${STOP_TIMEOUT:-2400}     # for the first run to be installing packages
export PATH=$PATH:/usr/sbin:/sbin
fails=()
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }

mkdir -p "$W"
W=$(cd "$W" && pwd)
CACHE=${URPMI_CACHE:-$W/urpmi-cache}
mkdir -p "$CACHE"
CACHE=$(cd "$CACHE" && pwd)
[[ -s $IMG ]] || die "no $IMG"
[[ -s $INPUTS/$ISO ]] || die "no $INPUTS/$ISO"
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C mageia-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@mageia-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'mageia-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
PASS=$K/disk-passphrase
KEYFILES="authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub"
if [[ $LUKS == yes ]]; then
    # Lower-case letters and digits, which QEMU's sendkey names as
    # themselves; no final newline, as BackShot1 keeps it.
    (umask 077; openssl rand -base64 64 | tr -dc 'a-z0-9' | head -c 24 >"$PASS")
    [[ $(wc -c <"$PASS") -eq 24 ]] || die "a short passphrase came out of openssl; run again"
    KEYFILES+=" disk-passphrase"
fi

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
# (the ISO is 4.3 GiB, urpmi's cache about 1.5).
rm -f "$W/$BIG.raw" "$W/$BIG.part"
truncate -s 12G "$W/$BIG.part"
mkfs.xfs -q -L "$BIG" "$W/$BIG.part"
truncate -s 12290M "$W/$BIG.raw"
sfdisk -q --label gpt "$W/$BIG.raw" <<<"start=2048,size=25165824,type=L"
dd if="$W/$BIG.part" of="$W/$BIG.raw" bs=1M seek=1 conv=notrunc,sparse status=none
rm -f "$W/$BIG.part"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=mageia-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=mageia-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
on() { local who=$1; shift; ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
vm() {      # vm NAME [rescue|drive]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL,discard=unmap" -device "nvme,drive=internal,serial=$SERIAL")
    local nic=(-netdev "user,id=n,hostfwd=tcp:127.0.0.1:$PORT-:22" -device virtio-net-pci,netdev=n) first=()
    if [[ -n $GUEST ]]; then
        # The card first, in vm-run's slot: enp0s2.
        d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL,discard=unmap" -device "virtio-blk-pci,drive=internal,serial=$SERIAL")
        nic[3]+=,addr=0x2; first=("${nic[@]}"); nic=()
    fi
    case ${2:-} in
    rescue) d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1"
                -drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512") ;;
    drive) d+=(-drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512") ;;
    esac
    # The monitor, for the keyboard (type-luks-passphrase.py), and QMP, for
    # screendumps.
    rm -f "$W/monitor-$1.sock" "$W/qmp-$1.sock"
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none -machine q35 \
        -monitor "unix:$W/monitor-$1.sock,server,nowait" -qmp "unix:$W/qmp-$1.sock,server,nowait" \
        -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd" \
        -drive "if=pflash,format=raw,unit=1,file=$W/vars.fd" \
        ${first[@]+"${first[@]}"} -device qemu-xhci,id=usb -device virtio-rng-pci "${d[@]}" \
        ${nic[@]+"${nic[@]}"} \
        -serial "file:$W/console-$1.log" </dev/null >"$W/qemu-$1.log" 2>&1 &
    qemu_pid=$!
}
wait_ssh() {     # wait_ssh USER SECONDS
    local end=$((SECONDS + $2))
    while ((SECONDS < end)); do
        kill -0 "$qemu_pid" 2>/dev/null || return 1
        timeout 30 ssh "${OPTS[@]}" "$1@127.0.0.1" true 2>/dev/null && return 0
        sleep 5
    done
    return 1
}
vm_off() {      # vm_off USER CMD: CMD powers it off; then waits, and kills only this QEMU
    on "$1" "$2" >/dev/null 2>&1 || true
    for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || return 0; sleep 1; done
    kill "$qemu_pid" 2>/dev/null; sleep 3; kill -9 "$qemu_pid" 2>/dev/null || true
}
# typer NAME DELAY...: the passphrase typed on the keyboard after each DELAY
# s (blind: systemd asks on the screen), until the serial console shows
# crypt_root opened; typer_stop ends it.  Not a round after that: the keys
# would land in lightdm's greeter, which logs what it is given as a user
# name, the passphrase in /var/log/lightdm/lightdm.log (rehearsed
# 2026-12-01; a person types it once, at the prompt).
typer_pid=
typer() {
    local py
    python3 "$HERE/../omarchy/type-luks-passphrase.py" "$W/monitor-$1.sock" "$PASS" "${@:2}" >"$W/typer-$1.log" 2>&1 &
    py=$!
    ( while kill -0 "$py" 2>/dev/null; do
          if grep -aqE 'Finished .*Cryptography Setup for .*crypt_root' "$W/console-$1.log" 2>/dev/null; then
              kill "$py" 2>/dev/null; echo "typer: stopped, crypt_root is open" >>"$W/typer-$1.log"; break
          fi
          sleep 0.5
      done ) &
    typer_pid=$py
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
shots() { local n=$1 t0=$SECONDS t; shift; ( for t in "$@"; do sleep $((t0 + t - SECONDS > 0 ? t0 + t - SECONDS : 0)); shot "$n" "${t}s"; done ) & }
trap 'typer_stop; [[ -z $qemu_pid ]] || kill "$qemu_pid" 2>/dev/null || true' EXIT

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $G && install -d -m 700 $KD'"
# The drive staged as mybig512 is (backshot1/README.md, "Mageia: DrakX,
# msec and shorewall"), and urpmi's cache from the last run.
t0=$SECONDS
put "$HERE/mageia-bootstrap.sh" "$G/mageia-bootstrap.sh" 755
put "$INPUTS/$ISO" "$G/$ISO" 644
for f in $KEYFILES; do put "$K/$f" "$KD/$f" 600; done
tar -C "$CACHE" -cf - . | on backotter "sudo -n sh -c 'mkdir -p $G/urpmi-cache && tar --no-same-owner -C $G/urpmi-cache -xf - && sync'"
echo "  staged in $((SECONDS - t0)) s ($(find "$CACHE" -name '*.rpm' | wc -l) cached packages)"
put /dev/stdin /run/bko-pw-watch.sh 755 <<'SH'
#!/bin/sh
# pw-watch.sh KEY_FILE HITS STOP: until STOP exists.
while [ ! -e "$3" ]; do
    grep -laF -f "$1" /proc/[0-9]*/cmdline /proc/[0-9]*/environ 2>/dev/null |
        while read -r f; do p=${f%/*}; echo "${p#/proc/} $(cat "$p/comm" 2>/dev/null) ${f##*/}"; done >>"$2"
    sleep 0.2
done
SH
if [[ -z $GUEST ]]; then
# A failed earlier run's leftover, as on the Thinkpad after one: an NVRAM
# entry (oldos) for a partition that run's wipe took away, whose GUID only
# the drive's old-partuuids still has.
put /dev/stdin /run/bko-seed-oldos.sh 755 <<'SH'
#!/bin/bash
# seed-oldos.sh LEDGER: a partition, its NVRAM entry, the disk wiped, the GUID in LEDGER.
set -euo pipefail
d=/dev/nvme0n1
sfdisk -q "$d" <<<'label: gpt
size=64MiB, type=uefi'
udevadm settle
for _ in $(seq 10); do [ -b "${d}p1" ] && break; sleep 1; done
u=$(lsblk -no PARTUUID "${d}p1" | tr A-F a-f)
[ -n "$u" ]
efibootmgr -q -c -d "$d" -p 1 -L oldos -l '\EFI\old\x.efi'
wipefs -aq "$d"
blockdev --rereadpt "$d" || true
udevadm settle
echo "$u" >>"$1"
SH
on backotter "sudo -n bash /run/bko-seed-oldos.sh $G/old-partuuids && sudo -n efibootmgr | grep -q oldos && sudo -n cat $G/old-partuuids" >"$W/seed-oldos.txt" 2>&1 ||
    die "couldn't seed the oldos NVRAM entry: $(cat "$W/seed-oldos.txt")"
fi
lflag="" kargs="console=ttyS0,115200n8"
[[ $LUKS == no ]] || { lflag=--luks; kargs="console=ttyS0,115200n8 console=tty0"; }
[[ -z $GUEST ]] || kargs="console=tty0 console=ttyS0,115200n8 plymouth.enable=0 rd.plymouth=0"
menv="BKO_MAGEIA_KERNEL_ARGUMENTS=\"$kargs\""
[[ -z ${BKO_MAGEIA_MIRRORLIST:-} ]] || menv+=" BKO_MAGEIA_MIRRORLIST=$BKO_MAGEIA_MIRRORLIST"
[[ -z ${BKO_MAGEIA_MIRROR:-} ]] || menv+=" BKO_MAGEIA_MIRROR=$BKO_MAGEIA_MIRROR"
# Nothing left of a run whose exit file is there: its mounts, its processes'
# mount namespaces, its loop devices, the disk's mapping and swap.
gone() {
    check "$1: nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|crypt_root'"
    check "$1: nothing of the chroot is left" on backotter "! findmnt -rn /run/bko-mageia/mnt >/dev/null && test ! -e /run/bko-mageia/mnt"
    check "$1: no process's mount namespace still holds the chroot" on backotter "sudo -n sh -c '! grep -qs /run/bko-mageia/mnt /proc/[0-9]*/mountinfo'"
    check "$1: no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -iE \"mageia|distrib\")\"'"
    check "$1: nothing of the disk is left open (crypt_root, swap)" on backotter "! ls /dev/mapper | grep -qx crypt_root && ! grep -q $TDEV /proc/swaps"
}
if [[ -z $GUEST ]]; then
# A first run, stopped while urpmi installs (on the guest, so that it is
# looked at as soon as the exit file is there): some packages are on the disk.
put /dev/stdin /run/bko-stopped.sh 755 <<SH
#!/bin/bash
cd / && $menv bash $G/mageia-bootstrap.sh $lflag --detach $SERIAL $G $KD $HOST || exit 1
t=/run/bko-mageia/mnt/root/target
for i in \$(seq $STOP_TIMEOUT); do [ -e \$t/usr/bin/bash ] || [ -e /run/bko-mageia/exit ] && break; sleep 1; done
sleep 5
pgrep -f '[u]rpmi --urpmi-root /target --auto' >/dev/null && [ -e \$t/usr/bin/bash ] && echo installing
ls /dev/mapper | grep -x crypt_root
t=\$SECONDS
kill "\$(cat /run/bko-mageia/pid)"
for i in \$(seq 900); do [ -e /run/bko-mageia/exit ] && break; sleep 0.2; done
echo "exit \$(cat /run/bko-mageia/exit) after \$((SECONDS - t)) s"
echo "left: \$(pgrep -af '[u]rpmi|[m]ageia-bootstrap.sh --luks|[m]ageia-bootstrap.sh $SERIAL' | paste -sd ';' -)"
echo "loops: \$(losetup -nO BACK-FILE | grep -iE 'mageia|distrib' | paste -sd ';' -)"
echo "lock \$(flock -n /run/bko-mageia/lock echo free)"
echo "ledger \$(wc -l <$G/old-partuuids)"
cat /run/bko-mageia/install.log
SH
on backotter "sudo -n bash /run/bko-stopped.sh" >"$W/stopped.txt" 2>&1 || true
sed '/^== /,$d; s/^/  stopped: /' "$W/stopped.txt"
check "a run stopped by TERM while urpmi installs says exit 143" sh -c "grep -qx installing '$W/stopped.txt' && grep -qE '^exit 143 after ' '$W/stopped.txt'"
check "by then urpmi and the script are gone, with the ISO's loop device, and the lock is free" \
    sh -c "grep -qx 'left: ' '$W/stopped.txt' && grep -qx 'loops: ' '$W/stopped.txt' && grep -qx 'lock free' '$W/stopped.txt'"
check "its log says so, and isn't a success's" \
    sh -c "grep -q 'FAILED (exit 143)' '$W/stopped.txt' && ! grep -q BKO-MAGEIA-INSTALL-OK '$W/stopped.txt'"
[[ $LUKS == no ]] || check "crypt_root was open when it was stopped" grep -qx crypt_root "$W/stopped.txt"
check "it kept the old partitions' GUIDs for the next run" grep -qx 'ledger 1' "$W/stopped.txt"
check "its log is kept on the drive" on backotter "sudo -n sh -c 'ls $G/install-*-exit143.log >/dev/null'"
gone stopped
fi
watch=":"
[[ $LUKS == no ]] || watch="rm -f /run/bko-pw-hits /run/bko-pw-stop && setsid -f sh /run/bko-pw-watch.sh $KD/disk-passphrase /run/bko-pw-hits /run/bko-pw-stop </dev/null >/dev/null 2>&1"
t0=$SECONDS
on backotter "sudo -n bash -c '$watch && cd / && $menv bash $G/mageia-bootstrap.sh $lflag --detach $SERIAL $G $KD $HOST'" >"$W/detach.txt" 2>&1 || true
cat "$W/detach.txt"
check "--detach returns at once, naming the run's pid" grep -qE '^detached: pid [0-9]+,' "$W/detach.txt"
on backotter "sudo -n bash $G/mageia-bootstrap.sh $lflag --detach $SERIAL $G $KD $HOST" >"$W/detach-2.txt" 2>&1 || true
check "a second --detach is refused while the first runs: $(tr '\n' ' ' <"$W/detach-2.txt")" grep -q 'already running as pid' "$W/detach-2.txt"
rc=
while ((SECONDS - t0 < INSTALL_TIMEOUT)); do
    sleep 30
    kill -0 "$qemu_pid" 2>/dev/null || break
    rc=$(timeout 60 ssh "${OPTS[@]}" backotter@127.0.0.1 'cat /run/bko-mageia/exit 2>/dev/null' 2>/dev/null || true)
    [[ -z $rc ]] || break
    # The log so far, for whoever watches WORK_DIR.
    timeout 60 ssh "${OPTS[@]}" backotter@127.0.0.1 'sudo -n cat /run/bko-mageia/install.log' >"$W/bootstrap.log" 2>/dev/null || true
done
[[ $LUKS == no ]] || on backotter 'sudo -n touch /run/bko-pw-stop; sleep 2' || true
on backotter 'sudo -n cat /run/bko-mageia/install.log' >"$W/bootstrap.log" 2>&1 || true
echo "  mageia-bootstrap.sh: exit ${rc:-none} after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^== .* urpmi took' "$W/bootstrap.log" || true
tail -n 4 "$W/bootstrap.log"
# urpmi's downloads back, for the next run.
on backotter "sudo -n tar -C $G/urpmi-cache -cf - ." | tar -C "$CACHE" -xf - || echo "  note  urpmi's cache didn't come back"
check "mageia-bootstrap.sh exited 0" test "${rc:-x}" = 0
check "mageia-bootstrap.sh ran to the end" grep -qx BKO-MAGEIA-INSTALL-OK "$W/bootstrap.log"
gone finished
check "the log is whole (the refused second run truncated nothing)" sh -c "head -n 1 '$W/bootstrap.log' | grep -qE '^== [0-9:]+ stick: kernel '"
[[ -n $GUEST ]] || check "the earlier run's leftover entry, oldos, was deleted (by its GUID in old-partuuids)" \
    grep -qE '^deleting Boot[0-9A-F]{4} \(oldos\)$' "$W/bootstrap.log"
check "old-partuuids is gone from the drive" on backotter "test ! -e $G/old-partuuids"
check "GRUB's prefix is by partition number, (,gpt2)" grep -qE '^GRUB.s prefix: \(,gpt2\)/' "$W/bootstrap.log"
check "the ESP has EFI/mageia/grubx64.efi and no EFI/BOOT/BOOTX64.EFI" \
    sh -c "grep -qx 'ESP: EFI/mageia/grubx64.efi' '$W/bootstrap.log' && ! grep -qi '^ESP: EFI/BOOT/BOOTX64.EFI' '$W/bootstrap.log'"
if [[ $LUKS == yes ]]; then
    check "the root volume is LUKS2" grep -qE '^Version:[[:space:]]+2$' "$W/bootstrap.log"
    check "crypttab is crypt_root UUID=... none luks" grep -qE '^crypttab: crypt_root[[:space:]]+UUID=[0-9a-f-]+[[:space:]]+none[[:space:]]+luks$' "$W/bootstrap.log"
    check "GRUB's command line has rd.luks.uuid" grep -qE '^grub\.cfg: linux[[:space:]].* rd\.luks\.uuid=[0-9a-f-]+' "$W/bootstrap.log"
    on backotter 'cat /run/bko-pw-hits 2>/dev/null' >"$W/pw-hits.txt" || true
    check "no process had the passphrase in its command line or environment: $(tr '\n' ' ' <"$W/pw-hits.txt")" test ! -s "$W/pw-hits.txt"
    check "the watcher ran, and stopped" on backotter 'test -e /run/bko-pw-stop && ! pgrep -f "[p]w-watch.sh" >/dev/null'
    unlogged() { ! grep -qaF -f "$PASS" "$W/bootstrap.log" &&
                 on backotter "sudo -n sh -c 'ls $G/install-*-exit0.log >/dev/null && ! grep -qaF -f $KD/disk-passphrase $G/install-*.log'"; }
    check "the passphrase is in neither log (the stick's, the drive's copy)" unlogged
fi
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "an NVRAM entry mageia for \\EFI\\mageia\\grubx64.efi, first in BootOrder" sh -c "
    n=\$(sed -n 's/^Boot\\([0-9A-F]\\{4\\}\\)\\* mageia\\b.*/\\1/p' '$W/efibootmgr-rescue.txt' | head -n 1)
    test -n \"\$n\" && grep -E \"^Boot\$n\" '$W/efibootmgr-rescue.txt' | grep -qi 'EFI.mageia.grubx64.efi' &&
    grep -qE \"^BootOrder: \$n\" '$W/efibootmgr-rescue.txt'"
check "no oldos entry in NVRAM" sh -c "! grep -q oldos '$W/efibootmgr-rescue.txt'"
check "the drive unmounts" on backotter "sudo -n umount $B"
on backotter "sudo -n systemctl poweroff" >/dev/null 2>&1 || true
for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
kill "$qemu_pid" 2>/dev/null || true
qemu_pid=
if [[ -n $GUEST ]]; then
    wait        # QEMU, gone from the disk and the variable store
    if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
    echo INSTALLED
    exit 0
fi

# booted NAME: the checks of every boot of the installed disk (facts in
# WORK_DIR/NAME-facts.txt).
booted() {
    local n=$1 cur u
    on root 'systemctl is-system-running --wait' >"$W/$n-state.txt" 2>&1 || true
    on root 'systemctl --failed --no-legend --plain' >"$W/$n-failed.txt" 2>&1 || true
    # DrakX's own install fails these on every boot (docs/design/mageia.md,
    # What M2 found): noted, not counted.
    for u in lm_sensors.service mdmonitor.service; do
        if grep -q "^$u " "$W/$n-failed.txt"; then
            echo "  note  $u failed (as on DrakX's install; not counted)"
            sed -i "/^${u//./\\.} /d" "$W/$n-failed.txt"
        fi
    done
    on root 'cat /etc/os-release; hostname; efibootmgr -v | grep -Ev "^ +(dp|data):"; systemctl is-enabled sshd.service avahi-daemon.service shorewall.service;
             findmnt -R /; lsblk -o NAME,TYPE,SIZE,FSTYPE,LABEL,PARTTYPE; ls -la /boot /boot/EFI/EFI; cat /etc/crypttab 2>/dev/null;
             cat /proc/cmdline; uname -r; urpmq --list-media active; head -n 3 /etc/ssh/sshd_config' >"$W/$n-facts.txt" 2>&1 || true
    check "the boot finished: $(cat "$W/$n-state.txt")" grep -qxE 'running|degraded' "$W/$n-state.txt"
    check "no unit failed: $(tr '\n' ' ' <"$W/$n-failed.txt")" test ! -s "$W/$n-failed.txt"
    check "os-release says ID=mageia" grep -qx 'ID=mageia' "$W/$n-facts.txt"
    check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
    check "sshd, avahi-daemon and shorewall are running" on root 'systemctl is-active -q sshd.service avahi-daemon.service shorewall.service'
    check "/boot/EFI is the vfat ESP" on root 'test "$(findmnt -no FSTYPE /boot/EFI)" = vfat &&
        test "$(lsblk -no PARTTYPE "$(findmnt -nvo SOURCE /boot/EFI)")" = c12a7328-f81f-11d2-ba4b-00a0c93ec93b'
    if [[ $LUKS == yes ]]; then
        check "/ is ext4 on crypt_root, nvme0n1p3's LUKS2; /boot ext4 on nvme0n1p2" \
            on root 'test "$(findmnt -no FSTYPE /)" = ext4 && test "$(findmnt -nvo SOURCE /)" = /dev/mapper/crypt_root &&
                     cryptsetup status crypt_root | grep -qE "^ *device: +/dev/nvme0n1p3$" &&
                     cryptsetup luksDump /dev/nvme0n1p3 | grep -qE "^Version:[[:space:]]+2$" &&
                     test "$(findmnt -no FSTYPE /boot)" = ext4 && test "$(findmnt -nvo SOURCE /boot)" = /dev/nvme0n1p2'
        check "the initrd /boot/initrd-K.img has systemd in it" on root 'lsinitrd -m /boot/initrd-$(uname -r).img | grep -qx systemd'
    else
        check "/ is ext4 on nvme0n1p2" on root 'test "$(findmnt -no FSTYPE /)" = ext4 && test "$(findmnt -nvo SOURCE /)" = /dev/nvme0n1p2'
        check "the initrd is /boot/initrd-K.img" on root 'test -s /boot/initrd-$(uname -r).img'
    fi
    check "urpmi has online media (Core Release, Core Updates)" sh -c "grep -qx 'Core Release' '$W/$n-facts.txt' && grep -qx 'Core Updates' '$W/$n-facts.txt'"
    check "sshd_config starts with BackShot1's PermitRootLogin without-password" \
        sh -c "grep -A1 -x '# BackShot1' '$W/$n-facts.txt' | grep -qx 'PermitRootLogin without-password'"
    check "no EFI/BOOT/BOOTX64.EFI on the ESP" on root '! ls /boot/EFI/EFI/BOOT/ 2>/dev/null | grep -qix bootx64.efi'
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'")
    check "the firmware booted Boot$cur, \\EFI\\mageia\\grubx64.efi" sh -c "grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qi 'EFI.mageia.grubx64.efi'"
}

BS1=/mnt/bs1-backup/backshot1
MOUNT_BIG="mkdir -p /mnt/bs1-backup; for i in \$(seq 15); do mount LABEL=$BIG /mnt/bs1-backup 2>/dev/null && break; sleep 2; done; mountpoint -q /mnt/bs1-backup"
LUKS_FILES='sha256sum /etc/crypttab /etc/dracut.conf.d/* /boot/initrd-*.img /etc/backshot1/luks-unlock /usr/local/lib/backshot1/* 2>&1'
ADOPT_FILES='sha256sum /etc/ssh/sshd_config /etc/shorewall/rules /etc/shorewall/rules.backshot1 /etc/shorewall/rules.drakx /etc/hostname 2>&1'
# adopt NAME: BackShot1 staged on the drive, as `backshot1 stage` does on
# mybig512 (the keys are there already), then bs1-adopt twice.
adopt() {
    local n=$1 names=() rc
    on root "$MOUNT_BIG && mkdir -p $BS1/bin $BS1/runs" >/dev/null
    printf 'SOURCE_HOST=%s\nINTERNAL_SERIAL=%s\nBACKUP_LABEL=%s\n' "$HOST" "$SERIAL" "$BIG" >"$W/bs1.conf"
    for x in common backup restore verify manifest ostree abroot adopt luks unlock-key list efi; do names+=("$HERE/backshot1/bs1-$x"); done
    scp "${SCP_OPTS[@]}" "${names[@]}" "$HERE/../ostree_paths.py" "$W/bs1.conf" root@127.0.0.1:$BS1/
    on root "chmod 755 $BS1/bs1-*; chmod 600 $BS1/keys/*"
    set +e
    on root "sh $BS1/bs1-adopt" >"$W/adopt.log" 2>&1
    rc=$?
    set -e
    echo "  bs1-adopt: exit $rc (adopt.log)"
    grep -E 'family|dracut|shorewall|urpmi' "$W/adopt.log" | tail -n 8 || true
    check "bs1-adopt passes" test "$rc" = 0
    on root 'cat /etc/shorewall/rules.backshot1; grep -n "^INCLUDE" /etc/shorewall/rules; head -n 3 /etc/ssh/sshd_config' >"$W/$n-adopted.txt" 2>&1 || true
    # sshd -T apart from sshd_config's lines, so the case-blind match (a newer
    # OpenSSH prints "PermitRootLogin") can't take sshd_config's own line.
    on root 'sshd -T | grep -i "^permitrootlogin"' >"$W/$n-sshd.txt" 2>&1 || true
    check "shorewall: rules.backshot1 has 22/tcp and 5353/udp from net, and rules INCLUDEs it" \
        sh -c "grep -qx 'ACCEPT net fw tcp 22' '$W/$n-adopted.txt' && grep -qx 'ACCEPT net fw udp 5353' '$W/$n-adopted.txt' && grep -qE '^[0-9]+:INCLUDE rules\\.backshot1$' '$W/$n-adopted.txt'"
    check "sshd -T: permitrootlogin without-password, sshd_config's first lines adopt's" \
        sh -c "grep -qix 'permitrootlogin without-password' '$W/$n-sshd.txt' && test \$(grep -c '^# BackShot1$' '$W/$n-adopted.txt') = 1"
    check "shorewall is still running" on root 'systemctl is-active -q shorewall.service'
    on root "$ADOPT_FILES; $LUKS_FILES" >"$W/adopt-files.txt" || true
    set +e
    on root "sh $BS1/bs1-adopt" >"$W/adopt-2.log" 2>&1
    rc=$?
    set -e
    on root "$ADOPT_FILES; $LUKS_FILES" >"$W/adopt-files-2.txt" || true
    if [[ $LUKS == yes ]]; then
        check "a second bs1-adopt changes nothing and remakes nothing" sh -c "test $rc = 0 && grep -q \"unchanged; the initramfs isn't remade\" '$W/adopt-2.log' && cmp -s '$W/adopt-files.txt' '$W/adopt-files-2.txt'"
    else
        check "a second bs1-adopt changes nothing" sh -c "test $rc = 0 && grep -q 'allowed already' '$W/adopt-2.log' && cmp -s '$W/adopt-files.txt' '$W/adopt-files-2.txt'"
    fi
}

if ((${#fails[@]} == 0)) && [[ $LUKS == no ]]; then
    echo "== mageia: the disk and $BIG, from NVRAM"
    t0=$SECONDS
    vm mageia drive
    shots mageia 20 40 70
    if wait_ssh root 400; then
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        booted mageia
        adopt mageia
        on root 'umount /mnt/bs1-backup' || true
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the installed disk never answered on SSH (console-mageia.log, screen-mageia-*.png)"
        fails+=(mageia-boot)
    fi
    qemu_pid=
fi

if ((${#fails[@]} == 0)) && [[ $LUKS == yes ]]; then
    echo "== mageia-typed: the disk and $BIG from NVRAM, the passphrase typed"
    t0=$SECONDS
    vm mageia-typed drive
    typer mageia-typed 30 45 60 80 100 130 160 200 240
    shots mageia-typed 20 35 60 90
    if wait_ssh root 420; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        booted mageia-typed
        adopt mageia-typed
        on root '. /etc/backshot1/luks-unlock && echo "family=$family generator=$generator volumes=$volumes label=$label path=$path fstype=$fstype"' >"$W/luks-record.txt" 2>&1 || true
        cat "$W/luks-record.txt"
        uuid=$(on root 'cryptsetup luksUUID /dev/nvme0n1p3' || true)
        check "the record: family S, dracut, crypt_root:$uuid:S, the key on $BIG's XFS" \
            grep -qx "family=S generator=dracut volumes=crypt_root:$uuid:S label=$BIG path=/backshot1/keys/disk-passphrase fstype=xfs" "$W/luks-record.txt"
        on root 'cat /etc/crypttab' >"$W/crypttab.adopted" 2>&1 || true
        check "crypttab: crypt_root's key the drive's, keyfile-timeout=30s" \
            grep -qE "^crypt_root[[:space:]]+UUID=${uuid}[[:space:]]+/backshot1/keys/disk-passphrase:LABEL=${BIG}[[:space:]]+(.*,)?keyfile-timeout=30s(,|$)" "$W/crypttab.adopted"
        on root 'lsinitrd -f etc/crypttab /boot/initrd-$(uname -r).img' >"$W/initramfs-crypttab.txt" 2>&1 || true
        check "the remade initrd has that crypttab" grep -qE "^crypt_root[[:space:]]+(UUID=|/dev/disk/by-uuid/)${uuid}[[:space:]]+/backshot1/keys/disk-passphrase:LABEL=$BIG" "$W/initramfs-crypttab.txt"
        on root 'umount /mnt/bs1-backup' || true
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        echo "  FAIL  the installed disk never answered on SSH with the passphrase typed (screen-mageia-typed-*.png, console-mageia-typed.log)"
        fails+=(mageia-typed-boot)
    fi
    qemu_pid=
fi

if ((${#fails[@]} == 0)) && [[ $LUKS == yes ]]; then
    echo "== mageia-drive: the disk and $BIG, nothing typed"
    t0=$SECONDS
    vm mageia-drive drive
    shots mageia-drive 20 35 50 80 120
    if wait_ssh root 300; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, nothing typed"
        booted mageia-drive
        on root "$MOUNT_BIG && bash $BS1/bs1-verify --unlock" >"$W/unlock-drive.txt" 2>&1 || true
        cat "$W/unlock-drive.txt"
        check "bs1-verify --unlock: UNLOCK=drive, crypt_root drive" sh -c "grep -qx UNLOCK=drive '$W/unlock-drive.txt' && grep -qx '  crypt_root drive' '$W/unlock-drive.txt'"
        on root 'umount /mnt/bs1-backup' || true
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the disk never answered on SSH with the drive and nothing typed (screen-mageia-drive-*.png)"
        fails+=(mageia-drive-boot)
    fi
    qemu_pid=
fi

if ((${#fails[@]} == 0)) && [[ $LUKS == yes ]]; then
    echo "== mageia-nodrive: the disk alone, the passphrase typed after the 30 s wait"
    t0=$SECONDS
    vm mageia-nodrive
    typer mageia-nodrive 60 75 90 110 140 170 210 250
    shots mageia-nodrive 20 45 70 100
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed"
        booted mageia-nodrive
        on root 'mkdir -p -m 700 /run/bs1-check'
        scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/
        on root 'bash /run/bs1-check/bs1-verify --unlock' >"$W/unlock-nodrive.txt" 2>&1 || true
        cat "$W/unlock-nodrive.txt"
        check "bs1-verify --unlock: typed, not the drive (UNLOCK=attended, crypt_root typed)" sh -c "grep -qx UNLOCK=attended '$W/unlock-nodrive.txt' && grep -qx '  crypt_root typed' '$W/unlock-nodrive.txt'"
        # The passphrase in no file of the installed system's.
        scp "${SCP_OPTS[@]}" "$PASS" root@127.0.0.1:/run/bs1-check/pw
        on root 'grep -rlaF -f /run/bs1-check/pw /etc /root /var/log /boot 2>/dev/null; rm -f /run/bs1-check/pw' >"$W/pw-files.txt" 2>&1 || true
        check "the passphrase is in no file of /etc, /root, /var/log or /boot: $(tr '\n' ' ' <"$W/pw-files.txt")" test ! -s "$W/pw-files.txt"
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        echo "  FAIL  the disk alone never answered on SSH with the passphrase typed (screen-mageia-nodrive-*.png)"
        fails+=(mageia-nodrive-boot)
    fi
    qemu_pid=
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
