#!/usr/bin/env bash
# Rehearse parrot-bootstrap.sh end to end in QEMU: the rescue stick installs
# Parrot OS 7.5 (KDE "home") onto a blank NVMe disk the way its Calamares
# does "Erase disk" with "Encrypt system", from the ISO on a fake mybig512;
# then that disk boots GRUB by the NVRAM entry grub-install made, the
# passphrase typed at GRUB's prompt only (the initramfs opens the root with
# /crypto_keyfile.bin); then BackShot1's bs1-adopt, which can only record
# this install as attended (family A, for GRUB opening /boot inside LUKS:
# bs1-luks's reason is grub_luks_reason's; docs/design/parrot.md).  On a
# KVM host, through QEMU's user network, which must reach the internet: the
# install fetches openssh-server from deb.parrotsec.io (echo-backports).
#
#   parrot-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO Parrot-home-7.5_amd64.iso (its sha256 is checked by
# parrot-bootstrap.sh).  Everything is written in WORK_DIR: the stick's copy
# (with a fresh key added by stick/add-ssh-key.sh), a 40 GiB NVMe disk
# (serial BKOPARTEST), a fake mybig512 (USB, GPT, one 12 GiB XFS partition
# labelled mybig512, as the Thinkpad's), OVMF's variables, keys, console
# logs.  The drive is staged over SSH as mybig512 is: the ISO and the script
# in backshot1/parrot/, the keys in backshot1/keys/ with a fresh
# disk-passphrase (24 lower-case letters and digits; no final newline, as
# BackShot1 keeps it).  The firmware is OVMF's Secure Boot build with an
# empty store, so Secure Boot is off but supported, as on the Thinkpad.  8 GiB
# of RAM, as the Thinkpad has.  Three boots:
#
#   rescue     the stick, the blank disk and the drive: parrot-bootstrap.sh;
#              then the teardown: nothing of the disk or /run/bko-parrot
#              still mounted, in any process's mount namespace, no LUKS
#              mapping left open, no loop device left on the ISO or its
#              squashfs, an NVRAM entry for \EFI\Parrot\grubx64.efi, and the
#              drive unmounts
#   parrot     the disk and the drive, from NVRAM.  GRUB's prompt is on
#              OVMF's console, which QEMU's serial carries: console-boot.py
#              types the passphrase there, and nothing is typed anywhere
#              else, so the boot reaching root's SSH (the fixed host key)
#              shows the initramfs didn't ask.  Then the boot finished with no
#              failed unit (cpupower-gui.service excused only when the guest
#              has no cpufreq: NAME-cpupower.txt), the firmware booted
#              \EFI\Parrot\grubx64.efi,
#              GRUB asked once, and the installer's layout: / btrfs subvol
#              @ and /home @home on /dev/mapper/luks-<UUID> (LUKS1, no GPT
#              name, two key slots: the passphrase and /crypto_keyfile.bin),
#              the ESP vfat at /boot/efi (GPT name EFI), /tmp a tmpfs, no
#              swap; fstab's and crypttab's lines; the initramfs with the key
#              file, mode 600; GRUB's command line with cryptdevice= and
#              root=, GRUB_ENABLE_CRYPTODISK=y, GRUB_DISTRIBUTOR 'Parrot';
#              EFI/Parrot's GRUB; the installer's settings and live-boot
#              purged, an empty sources.list; lightdm the display manager,
#              running; the user tester; ssh and avahi enabled.  Then
#              BackShot1's scripts staged on the drive as `backshot1 stage`
#              does (bs1.conf: partest, BKOPARTEST, mybig512); bs1-adopt
#              (sshd -T lets root in by key; the record family A,
#              initramfs-tools, GRUB's reason; crypttab as the installer
#              left it); bs1-adopt again (nothing changed); the passphrase in
#              neither log
#   parrot-nodrive  the disk alone, typed at GRUB as above: it answers, and
#              bs1-verify --unlock says UNLOCK=attended; the passphrase in
#              no file of /etc, /root, /var/log or /boot
#
# No drive boot: with family A the drive unlocks nothing (backshot1's cycle
# refuses an attended run; the restore is done by hand, as Manjaro's GRUB
# cryptodisk was).
#
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR instead: a
# cool disk, as cmp-run.sh's "!" does, where a small host's RAM disk can't
# hold the install.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it
# isn't ../../stick's.  PORT (default 2977, which no other bootstrap
# rehearsal takes) must be free on 127.0.0.1; vm() checks it.
#
# Run it under `cmp-run.sh --reserve 8 12` with WEAR_TAG=parrot:rehearse and
# DISK_DIR on /bkoscratch, on a host `pick-host --reserve 8 12` gives
# (estimates, as mocaccino's 8 GiB guests: QEMU's 8 GiB and its overhead; in
# WORK_DIR the stick's copy and the fake mybig512 holding a copy of the 3.3
# GiB ISO; the 40G qcow2, which a full KDE install grows to some 15 GiB, on
# DISK_DIR).  This script can't tell whether it runs under a reservation.
#
# PARROT_GUEST=NAME, for testvm/make-parrot.sh (a rehearsal never sets it),
# installs HoltTest1's test guest NAME (parrot7): the rescue boot as above,
# its checks made, with the host name NAME, a 32 GiB virtio disk (vda, the
# same serial: the farm's bus, so the fstab module's SSD test reads vda's
# rotational flag, which bootstrap.log's "fstab module:" line says) and OVMF
# without Secure Boot (vm-run --no-secure-boot's firmware, OVMF_CODE_4M.fd
# on a plain q35, on the same variable store, so grub-install's Parrot
# entry is in the store the guest boots from); then the parrot boot alone
# (the disk only, the passphrase typed at GRUB), its checks made (fstab's
# /tmp line as the module decides for vda), and, in BackShot1's adopt's
# place, the script PARROT_GUEST_SETUP=FILE run as root on it (bash -s, its
# output in WORK_DIR/guest-setup.log), which puts the kernel's console on
# the serial port too.  No parrot-nodrive boot.  Prints INSTALLED in PASS's
# place; WORK_DIR/keys (id_ed25519, disk-passphrase), WORK_DIR/vars.fd and
# DISK_DIR/internal.qcow2 are then the guest's.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: parrot-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-2977}                  # a default no other bootstrap rehearsal uses; vm() checks it is free
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOPARTEST HOST=partest
GUEST=${PARROT_GUEST:-}         # a guest's install (above)
TDEV=nvme0n1 SIZE=40G           # the target disk
if [[ -n $GUEST ]]; then
    [[ -n ${PARROT_GUEST_SETUP:-} && -s $PARROT_GUEST_SETUP ]] ||
        { echo "parrot-bootstrap-qemu: PARROT_GUEST needs PARROT_GUEST_SETUP, the guest's setup script" >&2; exit 2; }
    HOST=$GUEST TDEV=vda SIZE=32G
fi
# The target's partitions, as the stick and the installed system name them.
case $TDEV in *[0-9]) ESPP=/dev/${TDEV}p1 ROOTP=/dev/${TDEV}p2 ;; *) ESPP=/dev/${TDEV}1 ROOTP=/dev/${TDEV}2 ;; esac
BIG=mybig512                   # bs1.conf's BACKUP_LABEL, as the Thinkpad's (thinkpad.conf)
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/parrot
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "parrot-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi"
# The record's fields as the rehearsal prints them (REC_FIELDS, run on the
# guest after sourcing /etc/backshot1/luks-unlock), and what bs1-adopt must
# have written (want_family_a, a pattern): family A, initramfs-tools, GRUB's
# reason first (lk_grub_luks puts it first, whatever else follows it).
REC_FIELDS='echo "family=$family generator=$generator volumes=$volumes reason=$reason"'
want_family_a() { echo '^family=A generator=initramfs-tools volumes= reason=GRUB asks for the passphrase of [^ ]+ before Linux: /boot is inside LUKS'; }
# want_crypttab UUID: crypttab's line as the installer wrote it, which
# family A leaves alone.
want_crypttab() { printf 'luks-%s +UUID=%s +/crypto_keyfile.bin +luks,discard,keyscript=/bin/cat$\n' "$1" "$1"; }

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C parrot-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@parrot-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'parrot-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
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
      -o HostKeyAlias=parrot-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=parrot-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
vm() {      # vm NAME [rescue|drive|-] [typed]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "nvme,drive=internal,serial=$SERIAL")
    local big=(-drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512")
    # Secure Boot's firmware with an empty store (off, but supported, as on
    # the Thinkpad); a guest's: vm-run --no-secure-boot's.
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    if [[ -n $GUEST ]]; then
        d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "virtio-blk-pci,drive=internal,serial=$SERIAL")
        fw=(-machine q35 -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd")
    fi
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
    # QMP, for screendumps.
    rm -f "$W/qmp-$1.sock"
    # The port free, so another session's VM on this host is never reached.
    # SO_REUSEADDR: the last boot's TIME_WAIT sockets on the port (its ssh
    # sessions through the forward) are no conflict, as they are none to
    # QEMU's forward; a listening socket (another VM's forward) still is.
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$PORT" 2>/dev/null ||
        die "127.0.0.1:$PORT is taken (another session's VM?): give another PORT"
    ${wrap[@]+"${wrap[@]}"} qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none \
        -qmp "unix:$W/qmp-$1.sock,server,nowait" \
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
    ON_TIMEOUT=60 on "$1" "$2" >/dev/null 2>&1 || true
    off_clean=0
    for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || { off_clean=1; break; }; sleep 1; done
    vm_kill
}
# vm_kill: this QEMU (or console-boot.py, which passes TERM on to it) surely
# gone and reaped, the screendumps stopped.
vm_kill() {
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
        open(f, "wb").write(b.replace(p, b"<disk-passphrase>"))' "$PASS" "$W"/console-*.log 2>/dev/null || true
}
trap 'vm_kill' EXIT

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
# The drive staged as mybig512 is (backshot1/README.md; docs/design/parrot.md,
# "Real run"): the script and the ISO in backshot1/parrot/, the keys in
# backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/parrot-bootstrap.sh" "$P/parrot-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
check "the stick resolves deb.parrotsec.io (openssh-server comes from it)" on backotter 'getent hosts deb.parrotsec.io >/dev/null'
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/parrot-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  parrot-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^copy took|^GRUB.s image|^installed after|^/boot.s attributes' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "parrot-bootstrap.sh ran to the end" grep -qx BKO-PARROT-INSTALL-OK "$W/bootstrap.log"
check "GRUB's image opens the volume itself (cryptomount -u in grubx64.efi)" grep -qE "^GRUB's image: cryptomount -u [0-9a-f-]+$" "$W/bootstrap.log"
check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|/dev/mapper/luks-'"
check "no LUKS mapping is left open" on backotter "! ls /dev/mapper | grep -q '^luks-'"
check "nothing of the bootstrap's /run/bko-parrot is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-parrot' && ! test -e /run/bko-parrot"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-parrot /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-parrot|filesystem.squashfs\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "grub-install made an NVRAM entry for \\EFI\\Parrot\\grubx64.efi" grep -qi 'EFI.Parrot.grubx64.efi' "$W/efibootmgr-rescue.txt"
# A guest's /tmp line: the fstab module's SSD test, on vda's rotational flag
# as the stick read it (bootstrap.log's "fstab module:" line).  NVMe always
# is one; a virtio disk may not be.
ssd=yes
if [[ -n $GUEST ]]; then
    ssd=$(sed -nE 's/^fstab module: [^ ]+ ssd=(yes|no)$/\1/p' "$W/bootstrap.log" | tail -n 1)
    check "bootstrap.log says whether $TDEV is an SSD (the fstab module's /tmp rule): ${ssd:-nothing}" test -n "$ssd"
fi
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/crypttab /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/systemd/sleep.conf.d/* /root/.ssh/authorized_keys /etc/backshot1/luks-unlock /boot/initrd.img-* 2>&1'
uuid=
# adopt NAME: BackShot1 staged on the drive, as `backshot1 stage` does on
# mybig512 (the keys are there already, from the rescue boot), then
# bs1-adopt twice.  Sets uuid, the root volume's LUKS UUID.
adopt() {
    local n=$1 names=() rc x f0=${#fails[@]}
    uuid=$(on root "cryptsetup luksUUID $ROOTP" || true)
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
    grep -E '^luks: |^bs1-adopt: ' "$W/adopt.log" | tail -n 12 || true
    check "bs1-adopt passes" test "$rc" = 0
    on root 'sshd -T | grep -i "^permitrootlogin"' >"$W/$n-sshd.txt" 2>&1 || true
    check "sshd -T: permitrootlogin prohibit-password/without-password (root by key only)" grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/$n-sshd.txt"
    on root ". /etc/backshot1/luks-unlock && $REC_FIELDS" >"$W/luks-record.txt" 2>&1 || true
    cat "$W/luks-record.txt"
    check "the record: family A (attended), initramfs-tools, GRUB's reason first" grep -qE "$(want_family_a)" "$W/luks-record.txt"
    on root 'cat /etc/crypttab' >"$W/crypttab.adopted" 2>&1 || true
    check "crypttab as the installer wrote it: luks-<UUID> UUID=<UUID> /crypto_keyfile.bin luks,discard,keyscript=/bin/cat, its only line" \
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

# unexcused FAILED CPUPOWER: FAILED's lines (systemctl --failed --no-legend
# --plain) less the one failure the rehearsal excuses.  Parrot's stock
# cpupower-gui.service ("Apply cpupower-gui config at boot") fails when the CPU
# has no cpufreq driver, as QEMU's hasn't: its line goes only when CPUPOWER's
# first line, written in the guest, is "cpufreq: none" (no
# /sys/devices/system/cpu/cpu0/cpufreq).  Any other unit, or cpupower-gui
# failing with cpufreq there (or CPUPOWER unreadable), stays (docs/design/
# parrot.md, "Stock oddities kept as they are").
unexcused() {
    if head -n 1 "$2" 2>/dev/null | grep -qx 'cpufreq: none'; then
        grep -v '^cpupower-gui\.service ' "$1" || true
    else
        cat "$1"
    fi
}

# booted NAME: a boot's checks (facts in WORK_DIR/NAME-facts.txt).
booted() {
    local n=$1 cur left
    ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/$n-state.txt" 2>&1 || true
    on root 'if test -d /sys/devices/system/cpu/cpu0/cpufreq; then echo "cpufreq: present"; else echo "cpufreq: none"; fi
             journalctl -b -u cpupower-gui.service --no-pager | tail -n 30' >"$W/$n-cpupower.txt" 2>&1 || true
    on root 'systemctl --failed --no-legend --plain' >"$W/$n-failed.txt" 2>&1 || true
    on root 'efibootmgr -v | grep -Ev "^ +(dp|data):"; findmnt -R /; cat /etc/crypttab /proc/cmdline;
             journalctl -b -o cat | grep -iE "passphrase|cryptsetup|crypto_keyfile" | head -n 20' >"$W/$n-facts.txt" 2>&1 || true
    # degraded means a unit failed: the next check says whether it is excused.
    check "the boot finished: $(cat "$W/$n-state.txt")" grep -qxE 'running|degraded' "$W/$n-state.txt"
    left=$(unexcused "$W/$n-failed.txt" "$W/$n-cpupower.txt")
    if grep -q '^cpupower-gui\.service ' "$W/$n-failed.txt" && ! grep -q '^cpupower-gui\.service ' <<<"$left"; then
        echo "  note  cpupower-gui.service failed: no cpufreq in QEMU (stock unit, excused; $n-cpupower.txt)"
    fi
    check "no unit failed: $(tr '\n' ' ' <<<"$left")" test -z "$left"
    check "/ is on /dev/mapper/luks-$uuid" on root "findmnt -no SOURCE / | grep -qx '/dev/mapper/luks-$uuid\[/@\]'"
    check "GRUB asked for the passphrase on the console, once" test "$(grep -aciE 'enter passphrase for' "$W/console-$n.log")" = 1
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, \\EFI\\Parrot\\grubx64.efi" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qi 'EFI.Parrot.grubx64.efi'"
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    if [[ -n $GUEST ]]; then
        echo "== parrot: the guest's disk alone, from NVRAM, the passphrase typed at GRUB only"
        vm parrot - typed
    else
        echo "== parrot: the disk and $BIG, from NVRAM, the passphrase typed at GRUB only"
        vm parrot drive typed
    fi
    shots parrot 30 60 90 150 240
    if wait_ssh root 900; then
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on (nothing typed after GRUB)"
        uuid=$(on root "cryptsetup luksUUID $ROOTP" || true)
        booted parrot
        on root 'cat /etc/os-release; hostname; systemctl is-enabled ssh.service avahi-daemon.service; systemctl is-active display-manager.service;
                 readlink /etc/systemd/system/display-manager.service; findmnt -R /; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE;
                 swapon --show; cat /etc/fstab /etc/crypttab; cryptsetup luksDump '"$ROOTP"' | grep -E "^(Version|Cipher|Hash|MK bits)|^Key Slot";
                 ls -la /boot /crypto_keyfile.bin; lsattr -d /boot; find /boot/efi -type f | sort; grep -E "^GRUB_" /etc/default/grub /etc/default/grub.d/*.cfg;
                 grep -E "^\s*(menuentry|submenu|cryptomount|linux) " /boot/grub/grub.cfg; cat /proc/cmdline; lsinitramfs /boot/initrd.img-* | grep -E "crypt|keyfile|bin/cat";
                 cat /etc/apt/sources.list; ls /etc/apt/sources.list.d; cat /etc/lightdm/lightdm.conf /etc/sddm.conf; command -v efibootmgr;
                 dpkg-query -W -f "\${db:Status-Status} \${Package}\n" live-boot live-config calamares calamares-settings-parrot openssh-server; id tester' \
            >"$W/parrot-facts-2.txt" 2>&1 || true
        cat "$W/parrot-facts-2.txt" >>"$W/parrot-facts.txt"
        check "os-release says Parrot" grep -qx 'ID=parrot' "$W/parrot-facts.txt"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "ssh and avahi are enabled" on root 'systemctl is-enabled -q ssh.service && systemctl is-enabled -q avahi-daemon.service'
        check "lightdm is the display manager, and running" on root 'test "$(readlink -f /etc/systemd/system/display-manager.service)" = "$(readlink -f /lib/systemd/system/lightdm.service)" && systemctl is-active -q lightdm.service'
        check "/ is btrfs @ and /home @home on luks-<UUID>: LUKS1, no GPT name, no file system label, two key slots" \
            on root 'test "$(findmnt -no FSTYPE /)" = btrfs && test "$(findmnt -no FSTYPE /home)" = btrfs &&
                     findmnt -no OPTIONS / | grep -q "subvol=/@\(,\|$\)" && findmnt -no OPTIONS /home | grep -q "subvol=/@home\(,\|$\)" &&
                     d='"$ROOTP"' && test -z "$(lsblk -dno PARTLABEL $d)" &&
                     test "$(cryptsetup luksDump $d | sed -n "s/^Version:\s*//p")" = 1 && test -z "$(blkid -s LABEL -o value "$(findmnt -no SOURCE / | sed "s/\[.*//")")" &&
                     test "$(cryptsetup luksDump $d | grep -c "^Key Slot [0-7]: ENABLED")" = 2 &&
                     cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin $d'
        # /tmp: fstab's tmpfs line when the stick saw an SSD (NVMe always);
        # a guest's rotational vda gets no line (what systemd mounts on /tmp
        # then is Parrot's own: not checked).
        tmp_is='test "$(findmnt -no FSTYPE /tmp)" = tmpfs' tmp_name="/tmp a tmpfs"
        tmp_line='grep -qE "^tmpfs +/tmp +tmpfs +defaults,noatime,mode=1777 +0 0$" /etc/fstab' tmp_why="/tmp tmpfs (NVMe: an SSD)"
        if [[ $ssd != yes ]]; then
            tmp_is=true tmp_name="no /tmp check"
            tmp_line='! grep -qE "^\S+ +/tmp " /etc/fstab' tmp_why="no /tmp line ($TDEV not an SSD)"
        fi
        check "the ESP is vfat at /boot/efi (GPT p1 named EFI, 300 MiB at 2 MiB), $tmp_name, no swap" \
            on root 'test "$(findmnt -no FSTYPE /boot/efi)" = vfat && test "$(findmnt -no SOURCE /boot/efi)" = '"$ESPP"' &&
                     test "$(lsblk -dno PARTLABEL '"$ESPP"')" = EFI &&
                     test "$(cat /sys/class/block/'"${ESPP##*/}"'/start)" = 4096 && test "$(cat /sys/class/block/'"${ESPP##*/}"'/size)" = 614400 &&
                     '"$tmp_is"' && test -z "$(swapon --show --noheadings)"'
        check "fstab: subvol=/@,defaults and subvol=/@home,defaults (check 0), the ESP defaults 2, $tmp_why" \
            on root 'grep -qE "^UUID=\S+ +/boot/efi +vfat +defaults +0 2$" /etc/fstab &&
                     grep -qE "^/dev/mapper/luks-\S+ +/ +btrfs +subvol=/@,defaults +0 0$" /etc/fstab &&
                     grep -qE "^/dev/mapper/luks-\S+ +/home +btrfs +subvol=/@home,defaults +0 0$" /etc/fstab &&
                     '"$tmp_line"' && ! grep -q swap /etc/fstab'
        check "crypttab: luks-<UUID> UUID=<UUID> /crypto_keyfile.bin luks,discard,keyscript=/bin/cat; the key file 600; the initramfs holds it, mode 600" \
            on root "test \"\$(grep -cv '^#' /etc/crypttab)\" = 1 && grep -v '^#' /etc/crypttab | grep -qE '$(want_crypttab "$uuid")' &&
                     test \"\$(stat -c %a.%s /crypto_keyfile.bin)\" = 600.2048 &&
                     for i in /boot/initrd.img-*; do test \"\$(stat -c %a \$i)\" = 600 && lsinitramfs \$i | grep -qx crypto_keyfile.bin || exit 1; done"
        check "GRUB: cryptdevice= and root= on the command line, GRUB_ENABLE_CRYPTODISK=y, GRUB_DISTRIBUTOR 'Parrot'" \
            on root "grep -qE \"^GRUB_CMDLINE_LINUX_DEFAULT='quiet cryptdevice=UUID=$uuid:luks-$uuid root=/dev/mapper/luks-$uuid splash( |')\" /etc/default/grub &&
                     grep -qx GRUB_ENABLE_CRYPTODISK=y /etc/default/grub && grep -qx \"GRUB_DISTRIBUTOR='Parrot'\" /etc/default/grub &&
                     grep -qE '^\s*cryptomount -u ' /boot/grub/grub.cfg && ! grep -q '(on /dev/' /boot/grub/grub.cfg &&
                     test ! -e /etc/default/grub.d/zz-bko-build-no-os-prober.cfg && test ! -e /usr/sbin/policy-rc.d"
        check "the ESP: EFI/Parrot/grubx64.efi" on root 'test -s /boot/efi/EFI/Parrot/grubx64.efi'
        check "efibootmgr is installed (grub-efi-amd64-bin's Recommends; bs1-to-stick needs it)" on root 'command -v efibootmgr >/dev/null'
        check "sources-final: live-boot and calamares-settings-parrot purged, sources.list without a repository, parrot.sources back" \
            on root '! dpkg-query -W -f "\${db:Status-Status}\n" live-boot calamares-settings-parrot 2>/dev/null | grep -qx installed &&
                     ! grep -qE "^[[:space:]]*deb" /etc/apt/sources.list && test ! -e /etc/apt/sources.list.d/parrot-live-media.list &&
                     test -s /etc/apt/sources.list.d/parrot.sources && test ! -e /etc/apt/parrot.sources.disabled &&
                     test ! -e /etc/dpkg/dpkg.cfg.d/calamares-force-unsafe-io'
        check "openssh-server, openssh-sftp-server and openssh-client: installed, one version (echo-backports')" \
            on root 'test "$(dpkg-query -W -f "\${db:Status-Status} \${Version}\n" openssh-server openssh-sftp-server openssh-client | sort -u | wc -l)" = 1 &&
                     dpkg-query -W -f "\${db:Status-Status}\n" openssh-server | grep -qx installed'
        check "the user tester (sudo), its password in /root/tester-password (600) a SHA-512 hash; root has none" \
            on root 'id -nG tester | tr " " "\n" | grep -qx sudo && test "$(stat -c %a /root/tester-password)" = 600 &&
                     case $(getent shadow tester | cut -d: -f2) in "\$6\$"*) ;; *) exit 1 ;; esac &&
                     case $(getent shadow root | cut -d: -f2) in "*"|"!"*) ;; *) exit 1 ;; esac'
        check "the passphrase is in no file of /etc, /root or /boot" no_leak /etc /root /boot
        if [[ -n $GUEST ]]; then
            echo "== $GUEST: the guest's setup (guest-setup.log)"
            if ((${#fails[@]} == 0)); then
                set +e
                ON_TIMEOUT=1800 on root 'bash -s' <"$PARROT_GUEST_SETUP" >"$W/guest-setup.log" 2>&1
                rc=$?
                set -e
                check "the guest's setup ran (exit $rc)" test "$rc" = 0
                check "the passphrase is not in guest-setup.log" sh -c "! grep -qaF -f '$PASS' '$W/guest-setup.log'"
            fi
        else
            echo "== parrot: BackShot1's bs1-adopt, twice"
            adopt parrot
            on root "umount $B" || true
        fi
        vm_off root 'systemctl poweroff'
        [[ -z $GUEST ]] || check "the guest powered itself off (a clean disk to keep)" test "$off_clean" = 1
    else
        echo "  FAIL  the installed disk never answered on SSH (console-parrot.log, screen-parrot-*.png: did the initramfs ask too?)"
        fails+=(parrot-boot)
    fi
    vm_kill
    unpass
fi
if [[ -n $GUEST ]]; then
    if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
    echo INSTALLED
    exit 0
fi

if ((${#fails[@]} == 0)); then
    echo "== parrot-nodrive: the disk alone, the passphrase typed at GRUB"
    t0=$SECONDS
    vm parrot-nodrive - typed
    shots parrot-nodrive 30 60 90 150
    if wait_ssh root 900; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed at GRUB"
        booted parrot-nodrive
        on root 'mkdir -p -m 700 /run/bs1-check' || true
        timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/ || true
        on root 'bash /run/bs1-check/bs1-verify --unlock' >"$W/unlock-nodrive.txt" 2>&1 || true
        cat "$W/unlock-nodrive.txt"
        check "bs1-verify --unlock: UNLOCK=attended" grep -qx UNLOCK=attended "$W/unlock-nodrive.txt"
        check "the passphrase is in no file of /etc, /root, /var/log or /boot" no_leak /etc /root /var/log /boot
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the disk alone never answered on SSH with the passphrase typed (console-parrot-nodrive.log, screen-parrot-nodrive-*.png)"
        fails+=(parrot-nodrive-boot)
    fi
    vm_kill
    unpass
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
