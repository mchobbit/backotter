#!/usr/bin/env bash
# Rehearse peppermint-bootstrap.sh end to end in QEMU: the rescue stick
# installs Peppermint OS's Devuan edition (Devuan 6, Xfce, runit as init)
# onto a blank NVMe disk the way its Calamares does "Erase disk" with
# "Encrypt system" and runit ticked, from the ISO on a fake mybig512; then
# that disk boots by the firmware's removable path (grub-install --removable
# makes no NVRAM entry), the passphrase typed at GRUB's prompt only (the
# initramfs opens the volume with /crypto_keyfile.bin); then BackShot1's
# bs1-adopt, which can only record this install as attended (family A, for
# GRUB opening /boot inside LUKS: bs1-luks's reason is grub_luks_reason's;
# docs/design/peppermint.md).  On a KVM host, through QEMU's user network
# (the install fetches cryptsetup-initramfs, runit-init and openssh-server
# from Devuan's archive, so the host must reach it):
#
#   peppermint-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO peppermint_devuan-amd64.iso (its SHA-512 is checked by
# peppermint-bootstrap.sh).  Give them as absolute paths (cmp-run.sh runs
# this from ~/backotter-work).  Everything is written in WORK_DIR: the
# stick's copy (with a fresh key added by stick/add-ssh-key.sh), a 40 GiB
# NVMe disk (serial BKOPEPTEST), a fake mybig512 (USB, GPT, one 12 GiB XFS
# partition labelled mybig512, as the Thinkpad's), OVMF's variables, keys,
# console logs.  The drive is staged over SSH as mybig512 is: the ISO and
# the script in backshot1/peppermint/, the keys in backshot1/keys/ with a
# fresh disk-passphrase (24 lower-case letters and digits; no final
# newline, as BackShot1 keeps it).  The firmware is OVMF's Secure Boot build
# with an empty store, so Secure Boot is off but supported, as on the
# Thinkpad.  8 GiB of RAM, as the Thinkpad has.  Three boots:
#
#   rescue     the stick, the blank disk and the drive: peppermint-bootstrap.sh;
#              then the teardown: nothing of the disk or /run/bko-peppermint
#              still mounted, in any process's mount namespace, no LUKS
#              mapping left open, no loop device left on the ISO or its
#              squashfs, no NVRAM entry for Peppermint (--removable), and
#              the drive unmounts
#   peppermint the disk and the drive; the firmware finds EFI/BOOT/BOOTX64.EFI
#              on the NVMe by itself.  GRUB's prompt is on OVMF's console,
#              which QEMU's serial carries: console-boot.py types the
#              passphrase there, and nothing is typed anywhere else, until
#              root's SSH answers with the fixed host key (so the initramfs
#              asked nothing).  Then PID 1 is runit (runit-init, no
#              sysvinit-core), the firmware booted the NVMe's removable
#              path, and the installer's layout: / ext4 on
#              /dev/mapper/luks-<UUID> (LUKS1, GPT name root, two key slots:
#              the passphrase and /crypto_keyfile.bin), the ESP vfat at
#              /boot/efi (GPT name EFI), /tmp a tmpfs, no swap; fstab's and
#              crypttab's lines (the key file in crypttab); the initramfs
#              with cryptroot and the key file; GRUB_ENABLE_CRYPTODISK=y,
#              GRUB_DISTRIBUTOR "Peppermint", no cryptdevice= on the command
#              line; EFI/BOOT's shim and GRUB, nothing else on the ESP's
#              EFI/; cryptsetup-initramfs 2:2.7.5-2; no installer, live-boot
#              or live user left (nor 99-pep-live); the user tester (sudo,
#              no autologin), lightdm's Xfce session and greeter; a new
#              D-Bus machine ID, both random seeds; ssh and avahi running,
#              ssh linked in /etc/runit/runsvdir/default.
#              Then BackShot1's scripts staged on the drive as `backshot1
#              stage` does (bs1.conf: peptest, BKOPEPTEST, mybig512);
#              bs1-adopt (sshd -T lets root in by key; the record family A,
#              initramfs-tools, GRUB's reason; crypttab as the installer
#              left it); bs1-adopt again (nothing changed); the passphrase
#              in neither log
#   peppermint-nodrive  the disk alone, typed at GRUB as above: it answers,
#              and bs1-verify --unlock says UNLOCK=attended; the passphrase
#              in no file of /etc, /root, /var/log or /boot
#
# No drive boot: with family A the drive unlocks nothing (backshot1's cycle
# refuses an attended run; the restore is done by hand, as Sparky's).
#
# This proves the install and bs1-adopt only, never a backup. BackShot1's
# real run waited for bko-holt's support for ID=peppermint (os/peppermint:
# holt/src/osrel.rs, load/peppermint.rs) to pass its review and HoltTest on
# the guest make-peppermint.sh builds with PEPPERMINT_GUEST (below), and
# PASSED on the A100 on 2026-12-13 (docs/design/peppermint.md, "Real run").
#
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR instead: a
# cool disk, as cmp-run.sh's "!" does, where a small host's RAM disk can't
# hold the install.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it
# isn't ../../stick's.  PORT (default 2981, which no other bootstrap
# rehearsal takes) must be free on 127.0.0.1; vm() checks it.
#
# PEPPERMINT_GUEST=NAME, for testvm/make-peppermint.sh (a rehearsal never
# sets it), installs the test guest NAME: the rescue boot as above, its
# checks made, with the host name NAME, a 32 GiB virtio disk (vda, the same
# serial: the farm's bus, so the fstab module's SSD test reads vda's
# rotational flag) and OVMF without Secure Boot (vm-run --no-secure-boot's
# firmware); then the peppermint boot alone (the disk only, on a fresh
# variable store as vm-run's every boot, the passphrase typed at GRUB), its
# checks made (the fstab and /tmp ones as the module decides for vda; the
# firmware's own entry for the virtio disk), and, in BackShot1's adopt's
# place, the script
# PEPPERMINT_GUEST_SETUP=FILE run as root on it (bash -s, its output in
# WORK_DIR/guest-setup.log).  No nodrive boot.  Prints INSTALLED in PASS's
# place; WORK_DIR/keys (id_ed25519, disk-passphrase) and
# DISK_DIR/internal.qcow2 are then the guest's.
#
# Run it under `cmp-run.sh --reserve 8 12` with WEAR_TAG=peppermint:rehearse
# and DISK_DIR on /bkoscratch, on a host `pick-host --reserve 8 12` gives
# (estimates, as Sparky's: QEMU's 8 GiB and its overhead; in WORK_DIR the
# stick's copy and the fake mybig512 holding a copy of the 2 GB ISO; the 40G
# qcow2, which an Xfce install grows to some 8 GiB, on DISK_DIR).  This
# script can't tell whether it runs under a reservation.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: peppermint-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-2981}                  # a default no other bootstrap rehearsal uses; vm() checks it is free
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOPEPTEST HOST=peptest
GUEST=${PEPPERMINT_GUEST:-}     # a guest's install (above)
TDEV=nvme0n1 SIZE=40G           # the target disk
# FW_DISK: efibootmgr -v's words for the firmware's own entry for the disk,
# the one that finds EFI/BOOT/BOOTX64.EFI (an ERE); FW_WHAT names it.
FW_DISK=nvme FW_WHAT="the NVMe's"
if [[ -n $GUEST ]]; then
    [[ -n ${PEPPERMINT_GUEST_SETUP:-} && -s $PEPPERMINT_GUEST_SETUP ]] ||
        { echo "peppermint-bootstrap-qemu: PEPPERMINT_GUEST needs PEPPERMINT_GUEST_SETUP, the guest's setup script" >&2; exit 2; }
    # OVMF's own entry for a virtio disk is "UEFI Misc Device" (make-pikaos.sh's check).
    HOST=$GUEST TDEV=vda SIZE=32G FW_DISK='UEFI Misc Device|auto_created_boot_option' FW_WHAT="the virtio disk's"
fi
# The ESP and the LUKS partition, as the bootstrap's part() names them.
case $TDEV in *[0-9]) ESPP=${TDEV}p1 ROOTP=${TDEV}p2 ;; *) ESPP=${TDEV}1 ROOTP=${TDEV}2 ;; esac
BIG=mybig512                   # bs1.conf's BACKUP_LABEL, as the Thinkpad's (thinkpad.conf)
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/peppermint
KD=$B/backshot1/keys
KVER=6.12.86+deb13-amd64
IMAGE_MACHINE_ID=db459b69dd0d7f987d87281e6a4f4ed7
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "peppermint-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi hold xcheck zimaos"
# The record's fields as the rehearsal prints them (REC_FIELDS, run on the
# guest after sourcing /etc/backshot1/luks-unlock), and what bs1-adopt must
# have written (want_family_a, a pattern): family A, initramfs-tools, GRUB's
# reason first (lk_grub_luks puts it first, whatever else follows it).
REC_FIELDS='echo "family=$family generator=$generator volumes=$volumes reason=$reason"'
want_family_a() { echo '^family=A generator=initramfs-tools volumes= reason=GRUB asks for the passphrase of [^ ]+ before Linux: /boot is inside LUKS'; }
# want_crypttab UUID: crypttab's line as the installer left it (the fstab
# module's, the key file in it), which family A leaves alone.
want_crypttab() { printf '^luks-%s +UUID=%s +/crypto_keyfile.bin luks,keyscript=/bin/cat$\n' "$1" "$1"; }

[[ $IMG == /* && $ISO == /* ]] || die "TEST_IMG and ISO take absolute paths (cmp-run.sh runs this from ~/backotter-work)"
mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C peppermint-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@peppermint-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'peppermint-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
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
      -o HostKeyAlias=peppermint-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=peppermint-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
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
    # the Thinkpad); a guest's: vm-run --no-secure-boot's, on a virtio disk.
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
vm_off() {      # vm_off USER CMD: CMD powers it off; then waits, and kills only this QEMU
    ON_TIMEOUT=60 on "$1" "$2" >/dev/null 2>&1 || true
    for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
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
# EFIVARS: efivarfs mounted, for efibootmgr (runit's boot may not mount it).
EFIVARS='mountpoint -q /sys/firmware/efi/efivars || mount -t efivarfs efivarfs /sys/firmware/efi/efivars'

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
# The drive staged as mybig512 is (backshot1/README.md; docs/design/peppermint.md,
# "Real run"): the script and the ISO in backshot1/peppermint/, the keys in
# backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/peppermint-bootstrap.sh" "$P/peppermint-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
on backotter 'sudo -n efibootmgr' >"$W/efibootmgr-before.txt" 2>&1 || true
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/peppermint-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  peppermint-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^copy took|^GRUB: |^ +packages (in|out): |^ +/boot/initrd|^ +from http|^ +left out|apt-get install .* failed' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "peppermint-bootstrap.sh ran to the end" grep -qx BKO-PEPPERMINT-INSTALL-OK "$W/bootstrap.log"
check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|/dev/mapper/luks-'"
check "no LUKS mapping is left open" on backotter "! ls /dev/mapper | grep -q '^luks-'"
check "nothing of the bootstrap's /run/bko-peppermint is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-peppermint' && ! test -e /run/bko-peppermint"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-peppermint /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-peppermint|live.squashfs\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "grub-install --removable made no NVRAM entry (nothing for Peppermint, no new Boot entry)" \
    sh -c "! grep -qiE 'peppermint|EFI.(debian|peppermint)' '$W/efibootmgr-rescue.txt' &&
           test \"\$(grep -cE '^Boot[0-9A-F]{4}' '$W/efibootmgr-before.txt')\" = \"\$(grep -cE '^Boot[0-9A-F]{4}' '$W/efibootmgr-rescue.txt')\""
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/crypttab /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /root/.ssh/authorized_keys /etc/backshot1/luks-unlock /boot/initrd.img-* 2>&1; ls -l /etc/service/ /var/service/ 2>&1'
uuid=
# adopt NAME: BackShot1 staged on the drive, as `backshot1 stage` does on
# mybig512 (the keys are there already, from the rescue boot), then
# bs1-adopt twice.  Sets uuid, the root volume's LUKS UUID.
adopt() {
    local n=$1 names=() rc x f0=${#fails[@]}
    uuid=$(on root "cryptsetup luksUUID /dev/$ROOTP" || true)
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
    check "bs1-adopt passes (under runit)" test "$rc" = 0
    on root 'sshd -T | grep -i "^permitrootlogin"' >"$W/$n-sshd.txt" 2>&1 || true
    check "sshd -T: permitrootlogin prohibit-password/without-password (root by key only)" grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/$n-sshd.txt"
    on root ". /etc/backshot1/luks-unlock && $REC_FIELDS" >"$W/luks-record.txt" 2>&1 || true
    cat "$W/luks-record.txt"
    check "the record: family A (attended), initramfs-tools, GRUB's reason first" grep -qE "$(want_family_a)" "$W/luks-record.txt"
    on root 'cat /etc/crypttab' >"$W/crypttab.adopted" 2>&1 || true
    check "crypttab as the installer left it: luks-<UUID> UUID=<UUID> /crypto_keyfile.bin luks,keyscript=/bin/cat, its only line" \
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
    check "ssh still answers after bs1-adopt (its restart under runit)" on root true
}

# booted NAME: a boot's checks (facts in WORK_DIR/NAME-facts.txt).
booted() {
    local n=$1 cur
    on root "$EFIVARS; efibootmgr -v | grep -Ev '^ +(dp|data):'; findmnt -R /; cat /etc/crypttab /proc/cmdline; cat /proc/1/comm;
             sv status /etc/service/* 2>&1; ls -l /etc/service/ 2>&1" >"$W/$n-facts.txt" 2>&1 || true
    check "PID 1 is runit" test "$(on root 'cat /proc/1/comm' || true)" = runit
    check "/ is on /dev/mapper/luks-$uuid" on root "findmnt -no SOURCE / | grep -qx '/dev/mapper/luks-$uuid'"
    check "GRUB asked for the passphrase on the console" grep -qaiE 'enter passphrase for' "$W/console-$n.log"
    cur=$(on root "$EFIVARS; efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, $FW_WHAT removable path (no Peppermint entry)" \
        sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qiE '$FW_DISK' && ! grep -E '^Boot[0-9A-F]{4}' '$W/$n-facts.txt' | grep -qi peppermint"
    check "ssh and avahi-daemon run" \
        on root 'for s in ssh avahi-daemon; do sv status $s 2>/dev/null | grep -q "^run:" || service $s status >/dev/null 2>&1 || exit 1; done'
    check "runit starts ssh at every boot: /etc/runit/runsvdir/default/ssh -> /etc/sv/ssh (runit-helper's link, which a policy-rc.d denies)" \
        on root 'test "$(readlink /etc/runit/runsvdir/default/ssh)" = /etc/sv/ssh'
}
# no_ssh NAME: why a boot's SSH never answered, as far as the serial console
# tells: GRUB's prompt (then gfxterm alone: the menu and Linux say nothing
# there, with quiet splash), and getty-run's getty on ttyS0, which runit's
# stage 2 starts beside sshd.
no_ssh() {
    if grep -qaE '[[:alnum:].-]+ login:' "$W/console-$1.log"; then
        echo "runit's stage 2 ran (ttyS0's login prompt on the console): is ssh linked in /etc/runit/runsvdir/default?"
    elif grep -qai 'slot [0-9]* opened' "$W/console-$1.log"; then
        echo "GRUB opened the volume, then no login prompt on ttyS0: did the initramfs ask too, or Linux stop before runit's stage 2?"
    else
        echo "GRUB never opened the volume (did it ask, and was the passphrase typed?)"
    fi
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    if [[ -n $GUEST ]]; then
        echo "== peppermint: the guest's disk alone, the removable path, the passphrase typed at GRUB only"
        # A fresh variable store, as vm-run gives the guest's every boot.  The
        # rescue boot's store (the stick at bootindex 1) has a BootOrder that
        # QEMU's boot order pruned of the disk, so the disk's new entry came
        # after the EFI shell, which this firmware has (the Secure Boot build
        # the rehearsal boots has none), and OVMF started the shell.
        cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"
        vm peppermint - typed
    else
        echo "== peppermint: the disk and $BIG, the removable path, the passphrase typed at GRUB only"
        vm peppermint drive typed
    fi
    shots peppermint 30 60 90 150
    if wait_ssh root 900; then
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        uuid=$(on root "cryptsetup luksUUID /dev/$ROOTP" || true)
        booted peppermint
        on root 'cat /etc/os-release; hostname; findmnt -R /; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE; swapon --show;
                 cat /etc/fstab /etc/crypttab; cryptsetup luksDump /dev/'"$ROOTP"' | grep -E "^(Version|Cipher|Hash|MK bits)|^Key Slot";
                 ls -la /boot /crypto_keyfile.bin; find /boot/efi -type f | sort; grep -E "^GRUB_" /etc/default/grub;
                 grep -E "^\s*(menuentry|submenu|cryptomount) " /boot/grub/grub.cfg; cat /proc/cmdline;
                 lsinitramfs /boot/initrd.img-* | grep -E "crypt|keyfile" | head -n 20; id tester;
                 grep -E "^#?(\[Seat|autologin-user|user-session|greeter-session)" /etc/lightdm/lightdm.conf;
                 dpkg-query -W -f "\${db:Status-Status} \${Package} \${Version}\n" runit-init runit sysvinit-core cryptsetup-initramfs grub-efi-amd64 grub-efi-amd64-signed shim-signed calamares live-boot openssh-server 2>&1' \
            >"$W/peppermint-facts-2.txt" 2>&1 || true
        cat "$W/peppermint-facts-2.txt" >>"$W/peppermint-facts.txt"
        check "os-release says Peppermint (excalibur)" sh -c "grep -qx 'ID=\"peppermint\"' '$W/peppermint-facts.txt' && grep -qx 'VERSION_CODENAME=\"excalibur\"' '$W/peppermint-facts.txt'"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "runit-init in, sysvinit-core out; cryptsetup-initramfs 2:2.7.5-2" \
            on root 's() { dpkg-query -W -f "\${db:Status-Status} \${Version}" "$1" 2>/dev/null; };
                     case $(s runit-init) in installed\ *) ;; *) exit 1 ;; esac; case $(s sysvinit-core) in installed\ *) exit 1 ;; esac;
                     test "$(s cryptsetup-initramfs)" = "installed 2:2.7.5-2"'
        check "/ is ext4 on luks-<UUID>: LUKS1, GPT name root, no file system label, two key slots" \
            on root 'test "$(findmnt -no FSTYPE /)" = ext4 && d=/dev/'"$ROOTP"' && test "$(lsblk -dno PARTLABEL $d)" = root &&
                     test "$(cryptsetup luksDump $d | sed -n "s/^Version:\s*//p")" = 1 && test -z "$(blkid -s LABEL -o value "$(findmnt -no SOURCE /)")" &&
                     test "$(cryptsetup luksDump $d | grep -c "^Key Slot [0-7]: ENABLED")" = 2 &&
                     cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin $d'
        # The fstab module's SSD test reads the root's disk's rotational
        # flag: an NVMe's is 0; a guest's vda may say either (1 on the farm),
        # and with 1 fstab has no /tmp line and /tmp stays on /.
        rot=0
        [[ -z $GUEST ]] || rot=$(on root "cat /sys/block/$TDEV/queue/rotational" || true)
        ESP_OK='test "$(findmnt -no FSTYPE /boot/efi)" = vfat && test "$(findmnt -no SOURCE /boot/efi)" = /dev/'"$ESPP"' &&
                     test "$(lsblk -dno PARTLABEL /dev/'"$ESPP"')" = EFI &&
                     test "$(cat /sys/class/block/'"$ESPP"'/start)" = 4096 && test "$(cat /sys/class/block/'"$ESPP"'/size)" = 614400 &&
                     test -z "$(swapon --show --noheadings)"'
        FSTAB_OK='grep -qE "^UUID=\S+ +/boot/efi +vfat +defaults +0 2$" /etc/fstab &&
                     grep -qE "^/dev/mapper/luks-\S+ +/ +ext4 +defaults +0 1$" /etc/fstab'
        if [[ $rot == 0 ]]; then
        check "the ESP is vfat at /boot/efi (GPT p1 named EFI, 300 MiB at 2 MiB), /tmp a tmpfs, no swap" \
            on root "$ESP_OK"' && test "$(findmnt -no FSTYPE /tmp)" = tmpfs'
        check "fstab: defaults everywhere, the ESP check 2, / 1, /tmp tmpfs (NVMe: an SSD), its only lines" \
            on root "$FSTAB_OK"' &&
                     grep -qE "^tmpfs +/tmp +tmpfs +defaults,noatime,mode=1777 +0 0$" /etc/fstab &&
                     test "$(grep -cv "^#" /etc/fstab)" = 3'
        else
        check "the ESP is vfat at /boot/efi (GPT p1 named EFI, 300 MiB at 2 MiB), no swap ($TDEV rotational $rot: /tmp not a tmpfs line's)" \
            on root "$ESP_OK"
        check "fstab: defaults everywhere, the ESP check 2, / 1, no /tmp line ($TDEV rotational $rot: a hard disk), its only lines" \
            on root "$FSTAB_OK"' && ! grep -q "^tmpfs " /etc/fstab && test "$(grep -cv "^#" /etc/fstab)" = 2'
        fi
        check "crypttab: the key file in it, its only line; /crypto_keyfile.bin 600, 2048 bytes" \
            on root "test \"\$(grep -cv '^#' /etc/crypttab)\" = 1 && grep -v '^#' /etc/crypttab | grep -qE '$(want_crypttab "$uuid")' &&
                     test \"\$(stat -c %a.%s /crypto_keyfile.bin)\" = 600.2048"
        check "the initramfs: cryptroot's crypttab and the key file (encrypt_hook), mode 600" \
            on root "f=/boot/initrd.img-$KVER && test \"\$(stat -c %a \$f)\" = 600 && l=\$(lsinitramfs \$f) &&
                     grep -qE '^(\./)?cryptroot/crypttab\$' <<<\"\$l\" && grep -qE '^(\./)?crypto_keyfile\.bin\$' <<<\"\$l\""
        check "GRUB: GRUB_ENABLE_CRYPTODISK=y, GRUB_DISTRIBUTOR \"Peppermint\", no cryptdevice= on the command line, cryptomount, no os-prober entry" \
            on root "grep -qx GRUB_ENABLE_CRYPTODISK=y /etc/default/grub && grep -qE '^GRUB_DISTRIBUTOR=\"Peppermint\" *\$' /etc/default/grub &&
                     ! grep -q cryptdevice= /proc/cmdline && grep -qE '^\s*cryptomount -u ' /boot/grub/grub.cfg && ! grep -q '(on /dev/' /boot/grub/grub.cfg"
        check "the ESP: EFI/BOOT/BOOTX64.EFI (shim) and grubx64.efi, no other directory in EFI/ (--removable)" \
            on root 'e=$(find /boot/efi -mindepth 1 -maxdepth 1 -iname efi | head -n 1) && test -n "$e" &&
                     b=$(find "$e" -maxdepth 1 -mindepth 1 -type d) && test "$(printf "%s\n" "$b" | wc -l)" -eq 1 &&
                     test "$(basename "$b" | tr A-Z a-z)" = boot &&
                     test -s "$(find "$b" -maxdepth 1 -iname bootx64.efi | head -n 1)" && test -s "$(find "$b" -maxdepth 1 -iname grubx64.efi | head -n 1)"'
        check "no installer left: no calamares, no live-boot, no pep-live (nor its sudoers file), no install icon" \
            on root '! command -v calamares >/dev/null && ! getent passwd pep-live >/dev/null && test ! -e /etc/sudoers.d/99-pep-live &&
                     test ! -e /usr/share/applications/install-peppermint.desktop &&
                     ! dpkg-query -W -f "\${db:Status-Status} \${Package}\n" calamares live-boot live-config live-tools 2>/dev/null | grep -q "^installed "'
        check "the user tester (sudo, no autologin), lightdm's Xfce and greeter; its password in /root/tester-password (600), yescrypt; root locked" \
            on root 'id -nG tester | tr " " "\n" | grep -qx sudo && test "$(id -u tester)" = 1001 &&
                     ! grep -qE "^autologin-user=" /etc/lightdm/lightdm.conf && grep -qx user-session=xfce /etc/lightdm/lightdm.conf &&
                     grep -qx greeter-session=lightdm-greeter /etc/lightdm/lightdm.conf &&
                     test "$(stat -c %a /root/tester-password)" = 600 &&
                     case $(getent shadow tester | cut -d: -f2) in "\$y\$"*) ;; *) exit 1 ;; esac &&
                     case $(getent shadow root | cut -d: -f2) in "*"|"!"*) ;; *) exit 1 ;; esac'
        check "machineid: a new D-Bus machine ID (not the image's), both seeds (600)" \
            on root "grep -qxE '[0-9a-f]{32}' /var/lib/dbus/machine-id && test \"\$(cat /var/lib/dbus/machine-id)\" != $IMAGE_MACHINE_ID &&
                     for s in /var/lib/urandom/random-seed /var/lib/systemd/random-seed; do test -s \$s && test \"\$(stat -c %a \$s)\" = 600 || exit 1; done"
        check "the passphrase is in no file of /etc, /root or /boot" no_leak /etc /root /boot
        if [[ -n $GUEST ]]; then
            echo "== $GUEST: the guest's setup (guest-setup.log)"
            if ((${#fails[@]} == 0)); then
                set +e
                ON_TIMEOUT=1800 on root 'bash -s' <"$PEPPERMINT_GUEST_SETUP" >"$W/guest-setup.log" 2>&1
                rc=$?
                set -e
                check "the guest's setup ran (exit $rc)" test "$rc" = 0
                check "the passphrase is not in guest-setup.log" sh -c "! grep -qaF -f '$PASS' '$W/guest-setup.log'"
            fi
        else
            echo "== peppermint: BackShot1's bs1-adopt, twice"
            adopt peppermint
            on root "umount $B" || true
        fi
        vm_off root 'poweroff'
    else
        echo "  FAIL  the installed disk never answered on SSH (console-peppermint.log, screen-peppermint-*.png): $(no_ssh peppermint)"
        fails+=(peppermint-boot)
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
    echo "== peppermint-nodrive: the disk alone, the passphrase typed at GRUB only"
    t0=$SECONDS
    vm peppermint-nodrive - typed
    shots peppermint-nodrive 30 60 90 150
    if wait_ssh root 900; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed at GRUB"
        booted peppermint-nodrive
        on root 'mkdir -p -m 700 /run/bs1-check' || true
        timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/ || true
        on root 'bash /run/bs1-check/bs1-verify --unlock' >"$W/unlock-nodrive.txt" 2>&1 || true
        cat "$W/unlock-nodrive.txt"
        check "bs1-verify --unlock: UNLOCK=attended" grep -qx UNLOCK=attended "$W/unlock-nodrive.txt"
        check "the passphrase is in no file of /etc, /root, /var/log or /boot" no_leak /etc /root /var/log /boot
        vm_off root 'poweroff'
    else
        echo "  FAIL  the disk alone never answered on SSH with the passphrase typed (console-peppermint-nodrive.log, screen-peppermint-nodrive-*.png): $(no_ssh peppermint-nodrive)"
        fails+=(peppermint-nodrive-boot)
    fi
    vm_kill
    unpass
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
