#!/usr/bin/env bash
# Rehearse sparky-bootstrap.sh end to end in QEMU: the rescue stick
# installs SparkyLinux 8.4 (Xfce) onto a blank NVMe disk the way its
# Calamares does "Erase disk" with "Encrypt system", from the ISO on a fake
# mybig512; then that disk boots by the NVRAM entry grub-install made, the
# passphrase typed at GRUB's prompt only (the initramfs opens the volume
# with /crypto_keyfile.bin); then BackShot1's bs1-adopt, which can only
# record this install as attended (family A, for GRUB opening /boot inside
# LUKS: bs1-luks's reason is grub_luks_reason's; docs/design/sparky.md).
# On a KVM host, through QEMU's user network (the install fetches
# openssh-server from Debian's archive, so the host must reach it):
#
#   sparky-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO sparkylinux-8.4-x86_64-xfce.iso (its sha256 is checked by
# sparky-bootstrap.sh).  Everything is written in WORK_DIR: the stick's copy
# (with a fresh key added by stick/add-ssh-key.sh), a 40 GiB NVMe disk
# (serial BKOSPKTEST), a fake mybig512 (USB, GPT, one 12 GiB XFS partition
# labelled mybig512, as the A100's), OVMF's variables, keys, console
# logs.  The drive is staged over SSH as mybig512 is: the ISO and the script
# in backshot1/sparky/, the keys in backshot1/keys/ with a fresh
# disk-passphrase (24 lower-case letters and digits; no final newline, as
# BackShot1 keeps it).  The firmware is OVMF's Secure Boot build with an
# empty store, so Secure Boot is off but supported (a SecureBoot variable
# there: securebootinstall runs), as on the A100.  8 GiB of RAM, as the
# A100 has.  Three boots:
#
#   rescue     the stick, the blank disk and the drive: sparky-bootstrap.sh;
#              then the teardown: nothing of the disk or /run/bko-sparky
#              still mounted, in any process's mount namespace, no LUKS
#              mapping left open, no loop device left on the ISO or its
#              squashfs, an NVRAM entry for \EFI\Sparky\shimx64.efi or
#              grubx64.efi, and the drive unmounts
#   sparky     the disk and the drive, from NVRAM.  GRUB's prompt is on
#              OVMF's console, which QEMU's serial carries: console-boot.py
#              types the passphrase there, and nothing is typed anywhere
#              else, until root's SSH answers with the fixed host key (so
#              the initramfs asked nothing).  Then the boot finished with no
#              failed unit, the firmware booted \EFI\Sparky\, and the
#              installer's layout: / ext4 on /dev/mapper/luks-<UUID> (LUKS1,
#              GPT name root, two key slots: the passphrase and
#              /crypto_keyfile.bin), the ESP vfat at /boot/efi (GPT name
#              EFI), /tmp a tmpfs, no swap; fstab's and crypttab's lines
#              (sparkyhooks' key field, crypttab.bak with none); the
#              initramfs with the key file; GRUB's command line with
#              cryptdevice= and root=, GRUB_ENABLE_CRYPTODISK=y,
#              GRUB_DISTRIBUTOR 'Sparky'; EFI/Sparky's GRUB and
#              EFI/boot/bootx64.efi the same, EFI/debian's copy; no
#              installer or live-boot left; the user tester (wheel,
#              autologin), lightdm's autologin; a new machine ID with D-Bus's
#              linked to it, both random seeds; ssh and avahi enabled.  Then
#              BackShot1's scripts staged on the drive as `backshot1 stage`
#              does (bs1.conf: spktest, BKOSPKTEST, mybig512); bs1-adopt
#              (sshd -T lets root in by key; the record family A,
#              initramfs-tools, GRUB's reason; crypttab as the installer
#              left it); bs1-adopt again (nothing changed); the passphrase
#              in neither log
#   sparky-nodrive  the disk alone, typed at GRUB as above: it answers, and
#              bs1-verify --unlock says UNLOCK=attended; the passphrase in
#              no file of /etc, /root, /var/log or /boot
#
# No drive boot: with family A the drive unlocks nothing (backshot1's cycle
# refuses an attended run; the restore is done by hand, as Manjaro's GRUB
# cryptodisk was).
#
# This proves the install and bs1-adopt only, never a backup.  BackShot1's
# real run waited for bko-holt's support for ID=sparky (os/sparky:
# holt/src/osrel.rs) and PASSED on the A100 on 2026-12-14
# (docs/design/sparky.md, "Real run").
#
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR instead: a
# cool disk, as cmp-run.sh's "!" does, where a small host's RAM disk can't
# hold the install.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it
# isn't ../../stick's.  PORT (default 2992, which no other bootstrap
# rehearsal takes) must be free on 127.0.0.1; vm() checks it.
#
# SPARKY_GUEST=NAME, for testvm/make-sparky.sh (a rehearsal never sets it),
# installs the test guest NAME: the rescue boot as above, its checks made,
# with the host name NAME and a 32 GiB virtio disk (vda, the same serial: the
# farm's bus, so the fstab module's SSD test reads vda's rotational flag).
# The rescue boot keeps the Secure Boot build above: OVMF_CODE_4M.fd has no
# SecureBoot variable, so on it securebootinstall would do nothing and the
# guest would have no shim or signed GRUB, as the A100's install has.  One
# more check of the variable store: BootOrder starts with grub-install's
# \EFI\Sparky\shimx64.efi entry (the guest's firmware has an EFI shell, and
# every boot of the guest is on this store, with no bootindex).  Then the
# sparky boot alone, on OVMF_CODE_4M.fd (vm-run --no-secure-boot's firmware)
# and that same store: the disk only, the passphrase typed at GRUB; its
# checks made (the fstab and /tmp ones as the module decides for vda), and,
# in BackShot1's adopt's place, the script SPARKY_GUEST_SETUP=FILE run as
# root on it (bash -s, its output in WORK_DIR/guest-setup.log).  No nodrive
# boot.  Prints INSTALLED in PASS's place; WORK_DIR/keys (id_ed25519,
# disk-passphrase), WORK_DIR/vars.fd and DISK_DIR/internal.qcow2 are then
# the guest's.
#
# Run it under `cmp-run.sh --reserve 8 12` with WEAR_TAG=sparky:rehearse
# and DISK_DIR on /bkoscratch, on a host `pick-host --reserve 8 12` gives
# (estimates, as mocaccino's: QEMU's 8 GiB and its overhead; in WORK_DIR the
# stick's copy and the fake mybig512 holding a copy of the 2 GB ISO; the 40G
# qcow2, which an Xfce install grows to some 8 GiB, on DISK_DIR).  This
# script can't tell whether it runs under a reservation.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: sparky-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-2992}                  # a default no other bootstrap rehearsal uses; vm() checks it is free
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOSPKTEST HOST=spktest
GUEST=${SPARKY_GUEST:-}         # a guest's install (above)
TDEV=nvme0n1 SIZE=40G           # the target disk
if [[ -n $GUEST ]]; then
    [[ -n ${SPARKY_GUEST_SETUP:-} && -s $SPARKY_GUEST_SETUP ]] ||
        { echo "sparky-bootstrap-qemu: SPARKY_GUEST needs SPARKY_GUEST_SETUP, the guest's setup script" >&2; exit 2; }
    HOST=$GUEST TDEV=vda SIZE=32G
fi
# The ESP and the LUKS partition, as the bootstrap's part() names them.
case $TDEV in *[0-9]) ESPP=${TDEV}p1 ROOTP=${TDEV}p2 ;; *) ESPP=${TDEV}1 ROOTP=${TDEV}2 ;; esac
BIG=mybig512                   # bs1.conf's BACKUP_LABEL, as the A100's was
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/sparky
KD=$B/backshot1/keys
KVER=6.12.101+deb13-amd64
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "sparky-bootstrap-qemu: $*" >&2; exit 1; }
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
# module's, sparkyhooks' key file in it), which family A leaves alone.
want_crypttab() { printf '^luks-%s +UUID=%s +/crypto_keyfile.bin luks,discard,keyscript=/bin/cat$\n' "$1" "$1"; }
# nvram_first FILE: in efibootmgr -v's FILE, BootOrder starts with the entry
# for \EFI\Sparky\shimx64.efi (a guest's store: before OVMF's shell).
nvram_first() {
    local first
    first=$(sed -n 's/^BootOrder: *\([0-9A-Fa-f]\{4\}\).*/\1/p' "$1")
    [[ -n $first ]] && grep -E "^Boot$first\*? " "$1" | grep -qiF '\EFI\Sparky\shimx64.efi'
}

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C sparky-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@sparky-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'sparky-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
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
      -o HostKeyAlias=sparky-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=sparky-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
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
    # the A100).
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    # A guest's: a virtio disk, and, but for the rescue's boot (the installer
    # looks for the SecureBoot variable), vm-run --no-secure-boot's firmware.
    if [[ -n $GUEST ]]; then
        d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "virtio-blk-pci,drive=internal,serial=$SERIAL")
        [[ ${2:-} == rescue ]] ||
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

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
# The drive staged as mybig512 is (backshot1/README.md; docs/design/sparky.md,
# "Real run"): the script and the ISO in backshot1/sparky/, the keys in
# backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/sparky-bootstrap.sh" "$P/sparky-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/sparky-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  sparky-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^copy took|^GRUB: |^ +packages (in|out): |^ +/boot/initrd' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "sparky-bootstrap.sh ran to the end" grep -qx BKO-SPARKY-INSTALL-OK "$W/bootstrap.log"
check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|/dev/mapper/luks-'"
check "no LUKS mapping is left open" on backotter "! ls /dev/mapper | grep -q '^luks-'"
check "nothing of the bootstrap's /run/bko-sparky is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-sparky' && ! test -e /run/bko-sparky"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-sparky /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-sparky|filesystem.squashfs\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "grub-install made an NVRAM entry for \\EFI\\Sparky\\shimx64.efi or grubx64.efi" grep -qiE 'EFI.Sparky.(shim|grub)x64.efi' "$W/efibootmgr-rescue.txt"
if [[ -n $GUEST ]]; then
    # The guest boots on this store from now on (vars.fd, then its
    # uefi-vars.fd), on a firmware with an EFI shell and with no bootindex,
    # as vm-run boots it: grub-install's entry must come first.
    check "BootOrder starts with \\EFI\\Sparky\\shimx64.efi's entry (shim: securebootinstall ran)" nvram_first "$W/efibootmgr-rescue.txt"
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
    check "bs1-adopt passes" test "$rc" = 0
    on root 'sshd -T | grep -i "^permitrootlogin"' >"$W/$n-sshd.txt" 2>&1 || true
    check "sshd -T: permitrootlogin prohibit-password/without-password (root by key only)" grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/$n-sshd.txt"
    on root ". /etc/backshot1/luks-unlock && $REC_FIELDS" >"$W/luks-record.txt" 2>&1 || true
    cat "$W/luks-record.txt"
    check "the record: family A (attended), initramfs-tools, GRUB's reason first" grep -qE "$(want_family_a)" "$W/luks-record.txt"
    on root 'cat /etc/crypttab' >"$W/crypttab.adopted" 2>&1 || true
    check "crypttab as the installer left it: luks-<UUID> UUID=<UUID> /crypto_keyfile.bin luks,discard,keyscript=/bin/cat, its only line" \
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
    on root 'efibootmgr -v | grep -Ev "^ +(dp|data):"; findmnt -R /; cat /etc/crypttab /proc/cmdline;
             journalctl -b -o cat | grep -iE "passphrase|cryptsetup|crypto_keyfile|unlock" | head -n 20' >"$W/$n-facts.txt" 2>&1 || true
    check "the boot finished: $(cat "$W/$n-state.txt")" grep -qxE 'running|degraded' "$W/$n-state.txt"
    check "no unit failed: $(tr '\n' ' ' <"$W/$n-failed.txt")" test ! -s "$W/$n-failed.txt"
    check "/ is on /dev/mapper/luks-$uuid" on root "findmnt -no SOURCE / | grep -qx '/dev/mapper/luks-$uuid'"
    check "GRUB asked for the passphrase on the console" grep -qaiE 'enter passphrase for' "$W/console-$n.log"
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, \\EFI\\Sparky\\" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qiE 'EFI.Sparky.(shim|grub)x64.efi'"
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    if [[ -n $GUEST ]]; then
        echo "== sparky: the guest's disk alone, from NVRAM, the passphrase typed at GRUB only"
        vm sparky - typed
    else
        echo "== sparky: the disk and $BIG, from NVRAM, the passphrase typed at GRUB only"
        vm sparky drive typed
    fi
    shots sparky 30 60 90 150
    if wait_ssh root 900; then
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        uuid=$(on root "cryptsetup luksUUID /dev/$ROOTP" || true)
        booted sparky
        on root 'cat /etc/os-release; hostname; systemctl is-enabled ssh.service avahi-daemon.service lightdm.service;
                 findmnt -R /; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE; swapon --show; cat /etc/fstab /etc/crypttab /etc/crypttab.bak;
                 cryptsetup luksDump /dev/'"$ROOTP"' | grep -E "^(Version|Cipher|Hash|MK bits)|^Key Slot"; ls -la /boot /crypto_keyfile.bin;
                 find /boot/efi -type f | sort; grep -E "^GRUB_" /etc/default/grub; grep -E "^\s*(menuentry|submenu|cryptomount) " /boot/grub/grub.cfg;
                 cat /proc/cmdline; lsinitramfs /boot/initrd.img-* | grep -E "crypt|keyfile" | head -n 20; id tester;
                 grep -E "^(\[Seat|autologin-user|user-session|greeter-session)" /etc/lightdm/lightdm.conf;
                 dpkg-query -W -f "\${db:Status-Status} \${Package} \${Version}\n" grub-pc grub-efi-amd64 grub-efi-amd64-signed shim-signed calamares live-boot 2>&1' >"$W/sparky-facts-2.txt" 2>&1 || true
        cat "$W/sparky-facts-2.txt" >>"$W/sparky-facts.txt"
        check "os-release says SparkyLinux" grep -qx 'ID=sparky' "$W/sparky-facts.txt"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "ssh and avahi are enabled" on root 'systemctl is-enabled -q ssh.service && systemctl is-enabled -q avahi-daemon.service'
        check "/ is ext4 on luks-<UUID>: LUKS1, GPT name root, no file system label, two key slots" \
            on root 'test "$(findmnt -no FSTYPE /)" = ext4 && d=/dev/'"$ROOTP"' && test "$(lsblk -dno PARTLABEL $d)" = root &&
                     test "$(cryptsetup luksDump $d | sed -n "s/^Version:\s*//p")" = 1 && test -z "$(blkid -s LABEL -o value "$(findmnt -no SOURCE /)")" &&
                     test "$(cryptsetup luksDump $d | grep -c "^Key Slot [0-7]: ENABLED")" = 2 &&
                     cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin $d'
        # The fstab module's SSD test reads the root's disk's rotational
        # flag: an NVMe's is 0; a guest's vda may say either (1 on the farm),
        # and with 1 fstab has no /tmp line.
        rot=0
        [[ -z $GUEST ]] || rot=$(on root "cat /sys/block/$TDEV/queue/rotational" || true)
        ESP_OK='test "$(findmnt -no FSTYPE /boot/efi)" = vfat && test "$(findmnt -no SOURCE /boot/efi)" = /dev/'"$ESPP"' &&
                     test "$(lsblk -dno PARTLABEL /dev/'"$ESPP"')" = EFI &&
                     test "$(cat /sys/class/block/'"$ESPP"'/start)" = 4096 && test "$(cat /sys/class/block/'"$ESPP"'/size)" = 614400'
        NO_SWAP='test -z "$(swapon --show --noheadings)"'
        FSTAB_OK='grep -qE "^UUID=\S+ +/boot/efi +vfat +defaults +0 2$" /etc/fstab &&
                     grep -qE "^/dev/mapper/luks-\S+ +/ +ext4 +defaults +0 1$" /etc/fstab'
        if [[ $rot == 0 ]]; then
            check "the ESP is vfat at /boot/efi (GPT p1 named EFI, 300 MiB at 2 MiB), /tmp a tmpfs, no swap" \
                on root "$ESP_OK"' &&
                     test "$(findmnt -no FSTYPE /tmp)" = tmpfs && '"$NO_SWAP"
            check "fstab: defaults everywhere, the ESP check 2, / 1, /tmp tmpfs (NVMe: an SSD), its only lines" \
                on root "$FSTAB_OK"' &&
                     grep -qE "^tmpfs +/tmp +tmpfs +defaults,noatime,mode=1777 +0 0$" /etc/fstab &&
                     test "$(grep -cv "^#" /etc/fstab)" = 3'
        else
            check "the ESP is vfat at /boot/efi (GPT p1 named EFI, 300 MiB at 2 MiB), no swap" on root "$ESP_OK && $NO_SWAP"
            check "fstab: defaults everywhere, the ESP check 2, / 1, no /tmp line ($TDEV rotational $rot: a hard disk), its only lines" \
                on root "$FSTAB_OK"' && ! grep -q "^tmpfs " /etc/fstab && test "$(grep -cv "^#" /etc/fstab)" = 2'
        fi
        check "crypttab: sparkyhooks' key file in it, crypttab.bak with none; /crypto_keyfile.bin 600" \
            on root "test \"\$(grep -cv '^#' /etc/crypttab)\" = 1 && grep -v '^#' /etc/crypttab | grep -qE '$(want_crypttab "$uuid")' &&
                     grep -v '^#' /etc/crypttab.bak | grep -qE '^luks-$uuid +UUID=$uuid +none luks,discard,keyscript=/bin/cat\$' &&
                     test \"\$(stat -c %a.%s /crypto_keyfile.bin)\" = 600.2048"
        check "the initramfs: cryptroot's crypttab and the key file (encrypt_hook), mode 600" \
            on root "f=/boot/initrd.img-$KVER && test \"\$(stat -c %a \$f)\" = 600 && l=\$(lsinitramfs \$f) &&
                     grep -qE '^(\./)?cryptroot/crypttab\$' <<<\"\$l\" && grep -qE '^(\./)?crypto_keyfile\.bin\$' <<<\"\$l\""
        check "GRUB: cryptdevice= and root= on the command line, GRUB_ENABLE_CRYPTODISK=y, GRUB_DISTRIBUTOR 'Sparky', no os-prober entry" \
            on root "grep -qx \"GRUB_CMDLINE_LINUX_DEFAULT='quiet cryptdevice=UUID=$uuid:luks-$uuid root=/dev/mapper/luks-$uuid splash'\" /etc/default/grub &&
                     grep -qx GRUB_ENABLE_CRYPTODISK=y /etc/default/grub && grep -qx \"GRUB_DISTRIBUTOR='Sparky'\" /etc/default/grub &&
                     grep -qE '^\s*cryptomount -u ' /boot/grub/grub.cfg && ! grep -q '(on /dev/' /boot/grub/grub.cfg"
        check "the ESP: EFI/Sparky/grubx64.efi, EFI/boot/bootx64.efi the same (installEFIFallback), EFI/debian's copy (securebootfix)" \
            on root 'e=/boot/efi/EFI; g=$(find $e -maxdepth 2 -ipath "*/sparky/grubx64.efi" | head -n 1) && test -s "$g" &&
                     f=$(find $e -maxdepth 2 -iname bootx64.efi | head -n 1) && test -n "$f" && cmp -s "$g" "$f" &&
                     test -s $e/debian/grubx64.efi'
        check "no installer left: no calamares, no live-boot, no sparky-backup" \
            on root '! command -v calamares >/dev/null && test ! -e /usr/share/calamares &&
                     ! dpkg-query -W -f "\${db:Status-Status} \${Package}\n" calamares live-boot live-config live-tools sparky-backup-core 2>/dev/null | grep -q "^installed "'
        check "the user tester (wheel, autologin), lightdm logs it in; its password in /root/tester-password (600); root's and its hashes yescrypt" \
            on root 'id -nG tester | tr " " "\n" | grep -qx wheel && id -nG tester | tr " " "\n" | grep -qx autologin &&
                     grep -qx autologin-user=tester /etc/lightdm/lightdm.conf && test "$(stat -c %a /root/tester-password)" = 600 &&
                     for u in tester root; do case $(getent shadow $u | cut -d: -f2) in "\$y\$"*) ;; *) exit 1 ;; esac; done'
        check "machineid: a new machine ID (not the image's ff80...), D-Bus's linked to it, both seeds (600)" \
            on root 'test -s /etc/machine-id && test "$(cat /etc/machine-id)" != ff8057572243789f9012bd8251a353af &&
                     test "$(readlink /var/lib/dbus/machine-id)" = /etc/machine-id &&
                     for s in /var/lib/urandom/random-seed /var/lib/systemd/random-seed; do test -s $s && test "$(stat -c %a $s)" = 600 || exit 1; done'
        check "the passphrase is in no file of /etc, /root or /boot" no_leak /etc /root /boot
        if [[ -n $GUEST ]]; then
            echo "== $GUEST: the guest's setup (guest-setup.log)"
            if ((${#fails[@]} == 0)); then
                set +e
                ON_TIMEOUT=1800 on root 'bash -s' <"$SPARKY_GUEST_SETUP" >"$W/guest-setup.log" 2>&1
                rc=$?
                set -e
                check "the guest's setup ran (exit $rc)" test "$rc" = 0
                check "the passphrase is not in guest-setup.log" sh -c "! grep -qaF -f '$PASS' '$W/guest-setup.log'"
            fi
        else
            echo "== sparky: BackShot1's bs1-adopt, twice"
            adopt sparky
            on root "umount $B" || true
        fi
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the installed disk never answered on SSH (console-sparky.log, screen-sparky-*.png): did the initramfs ask too?"
        fails+=(sparky-boot)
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
    echo "== sparky-nodrive: the disk alone, the passphrase typed at GRUB only"
    t0=$SECONDS
    vm sparky-nodrive - typed
    shots sparky-nodrive 30 60 90 150
    if wait_ssh root 900; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed at GRUB"
        booted sparky-nodrive
        on root 'mkdir -p -m 700 /run/bs1-check' || true
        timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/ || true
        on root 'bash /run/bs1-check/bs1-verify --unlock' >"$W/unlock-nodrive.txt" 2>&1 || true
        cat "$W/unlock-nodrive.txt"
        check "bs1-verify --unlock: UNLOCK=attended" grep -qx UNLOCK=attended "$W/unlock-nodrive.txt"
        check "the passphrase is in no file of /etc, /root, /var/log or /boot" no_leak /etc /root /var/log /boot
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the disk alone never answered on SSH with the passphrase typed (console-sparky-nodrive.log, screen-sparky-nodrive-*.png)"
        fails+=(sparky-nodrive-boot)
    fi
    vm_kill
    unpass
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
