#!/usr/bin/env bash
# Rehearse q4os-bootstrap.sh end to end in QEMU: the rescue stick installs
# Q4OS 6.11 "Andromeda" (Plasma, Debian trixie) onto a blank NVMe disk the
# way its Calamares does "Erase disk" with "Encrypt system", from the ISO on
# a fake mybig512; then that disk boots shim and GRUB by the NVRAM entry
# grub-install made, the passphrase typed at GRUB's prompt only (the
# initramfs opens root and swap from /crypto_keyfile.bin); then BackShot1's
# bs1-adopt, which can only record this install as attended (family A, for
# GRUB opening /boot inside LUKS: bs1-luks's reason is grub_luks_reason's;
# docs/design/q4os.md).  On a KVM host, through QEMU's user network (the
# install's last apt-get update and openssh-server need it):
#
#   q4os-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO q4os-6.11-x64.r1.iso (its sha256 is checked by
# q4os-bootstrap.sh).  Everything is written in WORK_DIR: the stick's copy
# (with a fresh key added by stick/add-ssh-key.sh), a 40 GiB NVMe disk
# (serial BKOQ4OTEST), a fake mybig512 (USB, GPT, one 12 GiB XFS partition
# labelled mybig512, as the A100's), OVMF's variables, keys, console
# logs.  The drive is staged over SSH as mybig512 is: the ISO and the script
# in backshot1/q4os/, the keys in backshot1/keys/ with a fresh
# disk-passphrase (24 lower-case letters and digits; no final newline, as
# BackShot1 keeps it).  The firmware is OVMF's Secure Boot build with an
# empty store, so Secure Boot is off but supported, as on the A100.
# 8 GiB of RAM, as the A100 has (the installer's swap is sized from it:
# about 8.8 GiB here).  Three boots:
#
#   rescue     the stick, the blank disk and the drive: q4os-bootstrap.sh;
#              then the teardown: nothing of the disk or /run/bko-q4os still
#              mounted, in any process's mount namespace, no LUKS mapping
#              left open, no swap of the disk on, the stick's own swaps
#              (its zram) on again, no loop device left on the
#              ISO or its squashfs, an NVRAM entry for
#              \EFI\Q4OS_Andromeda\shimx64.efi, and the drive unmounts
#   q4os       the disk and the drive, from NVRAM.  GRUB's prompt is on
#              OVMF's console, which QEMU's serial carries: console-boot.py
#              types the passphrase there, and nothing else is typed: root's
#              SSH answering with the fixed host key shows the initramfs
#              asked nothing.  Then the boot finished with no failed unit,
#              the firmware booted \EFI\Q4OS_Andromeda\shimx64.efi, and the
#              installer's layout: the ESP (GPT name EFI, 300 MiB at 2 MiB)
#              vfat at /boot/efi, / ext4 on /dev/mapper/luks-<R> (LUKS1, two
#              key slots: the passphrase and /crypto_keyfile.bin), the swap
#              on /dev/mapper/luks-<S> (LUKS1, label swap, on, the
#              command line's resume=), the last partition ending 67 sectors
#              before the disk's end, /tmp a tmpfs; fstab's and crypttab's
#              lines; GRUB's command line, GRUB_ENABLE_CRYPTODISK=y,
#              GRUB_DISTRIBUTOR 'Q4OS_Andromeda'; EFI/Q4OS_Andromeda's shim,
#              GRUB, mm and stub, BOOTX64.EFI shim (efi_fallback_boot.sh);
#              the initramfs with the key file; no installer or live-boot
#              left; the user tester (sudo); ssh and avahi enabled.  Then
#              BackShot1's scripts staged on the drive as `backshot1 stage`
#              does (bs1.conf: q4otest, BKOQ4OTEST, mybig512); bs1-adopt
#              (sshd -T lets root in by key; the record family A,
#              initramfs-tools, both volumes own, GRUB's reason; crypttab as
#              the installer left it); bs1-adopt again (nothing changed);
#              the passphrase in neither log
#   q4os-nodrive  the disk alone, typed as above: it answers, and
#              bs1-verify --unlock says UNLOCK=attended; the passphrase in
#              no file of /etc, /root, /var/log or /boot
#
# No drive boot: with family A the drive unlocks nothing (backshot1's cycle
# refuses an attended run; the restore is done by hand, as Manjaro's and
# Mocaccino's GRUB cryptodisk were).
#
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR instead: a
# cool disk, as cmp-run.sh's "!" does, where a small host's RAM disk can't
# hold the install.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it
# isn't ../../stick's.  PORT (default 2984, which no other bootstrap
# rehearsal takes) must be free on 127.0.0.1; vm() checks it.
#
# Run it under `cmp-run.sh --reserve 8 12` with WEAR_TAG=q4os:rehearse and
# DISK_DIR on /bkoscratch, on a host `pick-host --reserve 8 12` gives
# (estimates, as Mocaccino's: QEMU's 8 GiB and its overhead; in WORK_DIR the
# stick's copy and the fake mybig512 holding a copy of the ISO; the 40G
# qcow2 on DISK_DIR).  This script can't tell whether it runs under a
# reservation.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: q4os-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-2984}                  # a default no other bootstrap rehearsal uses; vm() checks it is free
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOQ4OTEST HOST=q4otest
TDEV=nvme0n1 SIZE=40G           # the target disk
BIG=mybig512                   # bs1.conf's BACKUP_LABEL, as the A100's was
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/q4os
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "q4os-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi hold xcheck zimaos"
# The record's fields as the rehearsal prints them (REC_FIELDS, run on the
# guest after sourcing /etc/backshot1/luks-unlock), and what bs1-adopt must
# have written (want_family_a ROOT_UUID SWAP_UUID, a pattern): family A,
# initramfs-tools, both volumes own (crypttab's /crypto_keyfile.bin), GRUB's
# reason alone.
REC_FIELDS='echo "family=$family generator=$generator volumes=$volumes own=$own reason=$reason"'
want_family_a() {
    printf '^family=A generator=initramfs-tools volumes= own=luks-%s:%s luks-%s:%s reason=GRUB asks for the passphrase of luks-%s before Linux: /boot is inside LUKS \\(GRUB_ENABLE_CRYPTODISK=y in /etc/default/grub\\)$\n' \
        "$1" "$1" "$2" "$2" "$1"
}
# want_crypttab UUID: a crypttab line as the installer wrote it, which
# family A leaves alone.
want_crypttab() { printf '^luks-%s +UUID=%s +/crypto_keyfile.bin +luks,discard,keyscript=/bin/cat$\n' "$1" "$1"; }

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -p -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C q4os-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@q4os-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'q4os-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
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
      -o HostKeyAlias=q4os-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=q4os-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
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
# The drive staged as mybig512 is (backshot1/README.md; docs/design/q4os.md,
# "Real run"): the script and the ISO in backshot1/q4os/, the keys in
# backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/q4os-bootstrap.sh" "$P/q4os-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
# The stick's own swaps (its zram): the bootstrap turns them off and back on.
stick_swaps=$(on backotter 'swapon --show=NAME --noheadings --raw | sort' | paste -sd ' ' -)
echo "  the stick's swaps: ${stick_swaps:-none}"
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/q4os-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  q4os-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^copy took|^swap: |^initramfs: |^hook 2: ' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "q4os-bootstrap.sh ran to the end" grep -qx BKO-Q4OS-INSTALL-OK "$W/bootstrap.log"
check "the initramfs opens both volumes with the key file (cryptroot's crypttab)" grep -qE '^initramfs: cryptroot opens luks-[0-9a-f-]+ and luks-[0-9a-f-]+ with /crypto_keyfile.bin$' "$W/bootstrap.log"
check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|/dev/mapper/luks-'"
check "no swap of the target is on" on backotter "! grep -qE '^/dev/(dm-|mapper/luks-|$TDEV)' /proc/swaps"
check "the stick's own swaps are on again (${stick_swaps:-none})" \
    test "$(on backotter 'swapon --show=NAME --noheadings --raw | sort' | paste -sd ' ' -)" = "$stick_swaps"
check "no LUKS mapping is left open" on backotter "! ls /dev/mapper | grep -q '^luks-'"
check "nothing of the bootstrap's /run/bko-q4os is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-q4os' && ! test -e /run/bko-q4os"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-q4os /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-q4os|filesystem.squashfs\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "grub-install made an NVRAM entry for \\EFI\\Q4OS_Andromeda\\shimx64.efi" grep -qi 'EFI.Q4OS_Andromeda.shimx64.efi' "$W/efibootmgr-rescue.txt"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/crypttab /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/systemd/sleep.conf.d/* /root/.ssh/authorized_keys /etc/backshot1/luks-unlock /boot/initrd.img-* 2>&1'
uuid='' suuid=''
# volumes: uuid and suuid, the root's and the swap's LUKS UUIDs.
volumes() {
    uuid=$(on root 'cryptsetup luksUUID /dev/nvme0n1p2' || true)
    suuid=$(on root 'cryptsetup luksUUID /dev/nvme0n1p3' || true)
}
# adopt NAME: BackShot1 staged on the drive, as `backshot1 stage` does on
# mybig512 (the keys are there already, from the rescue boot), then
# bs1-adopt twice.
adopt() {
    local n=$1 names=() rc x f0=${#fails[@]}
    volumes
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
    check "the record: family A (attended), initramfs-tools, both volumes own, GRUB's reason" grep -qE "$(want_family_a "$uuid" "$suuid")" "$W/luks-record.txt"
    on root 'cat /etc/crypttab' >"$W/crypttab.adopted" 2>&1 || true
    check "crypttab as the installer wrote it: luks-<R> and luks-<S>, /crypto_keyfile.bin, keyscript=/bin/cat" \
        sh -c 'cmp -s "$1" "$2" && test "$(grep -cv "^#" "$2")" = 2 && grep -v "^#" "$2" | sed -n 1p | grep -qE "$3" &&
               grep -v "^#" "$2" | sed -n 2p | grep -qE "$4"' sh \
            "$W/crypttab.installed" "$W/crypttab.adopted" "$(want_crypttab "$uuid")" "$(want_crypttab "$suuid")"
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
    on root 'efibootmgr -v | grep -Ev "^ +(dp|data):"; findmnt -R /; cat /etc/crypttab /proc/cmdline /proc/swaps;
             journalctl -b -o cat | grep -iE "passphrase|cryptsetup|crypto_keyfile|resume" | head -n 20' >"$W/$n-facts.txt" 2>&1 || true
    check "the boot finished: $(cat "$W/$n-state.txt")" grep -qxE 'running|degraded' "$W/$n-state.txt"
    check "no unit failed: $(tr '\n' ' ' <"$W/$n-failed.txt")" test ! -s "$W/$n-failed.txt"
    check "/ is on /dev/mapper/luks-$uuid, the swap luks-$suuid is on" \
        on root "findmnt -no SOURCE / | grep -qx '/dev/mapper/luks-$uuid' && test \"\$(swapon --show=NAME --noheadings --raw)\" = \"\$(realpath /dev/mapper/luks-$suuid)\""
    check "GRUB asked for the passphrase on the console" grep -qaiE 'enter passphrase for' "$W/console-$n.log"
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, \\EFI\\Q4OS_Andromeda\\shimx64.efi" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qi 'EFI.Q4OS_Andromeda.shimx64.efi'"
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    echo "== q4os: the disk and $BIG, from NVRAM, the passphrase typed at GRUB only"
    vm q4os drive typed
    shots q4os 30 60 90 150 300
    if wait_ssh root 900; then
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on (nothing typed but at GRUB)"
        volumes
        booted q4os
        on root 'cat /etc/os-release /etc/q4os_version; hostname; systemctl is-enabled ssh.service avahi-daemon.service;
                 findmnt -R /; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE; swapon --show; cat /etc/fstab /etc/crypttab;
                 for d in /dev/nvme0n1p2 /dev/nvme0n1p3; do cryptsetup luksDump $d | grep -E "^(Version|Cipher|Hash|MK bits)|^Key Slot"; done;
                 ls -la /boot /crypto_keyfile.bin; find /boot/efi -type f | sort; grep -E "^GRUB_" /etc/default/grub;
                 grep -E "^\s*(menuentry|submenu|cryptomount) " /boot/grub/grub.cfg; cat /proc/cmdline;
                 lsinitramfs /boot/initrd.img-* | grep -E "crypto_keyfile|crypttab|cryptroot"; id tester; cat /etc/q4os/q4base.conf' >"$W/q4os-facts-2.txt" 2>&1 || true
        cat "$W/q4os-facts-2.txt" >>"$W/q4os-facts.txt"
        check "it is Q4OS 6.11 on Debian 13.8" sh -c "grep -qx 'DEBIAN_VERSION_FULL=13.8' '$W/q4os-facts.txt' && grep -qx '6.11-deb13u1' '$W/q4os-facts.txt'"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "ssh and avahi are enabled" on root 'systemctl is-enabled -q ssh.service && systemctl is-enabled -q avahi-daemon.service'
        check "/ is ext4 on luks-<R>, the swap on luks-<S>: LUKS1, no GPT name, two key slots each, the key file opens both" \
            on root 'test "$(findmnt -no FSTYPE /)" = ext4 && test -z "$(blkid -s LABEL -o value "$(findmnt -no SOURCE /)")" &&
                     for d in /dev/nvme0n1p2 /dev/nvme0n1p3; do
                         test -z "$(lsblk -dno PARTLABEL $d)" && test "$(cryptsetup luksDump $d | sed -n "s/^Version:\s*//p")" = 1 &&
                         test "$(cryptsetup luksDump $d | grep -c "^Key Slot [0-7]: ENABLED")" = 2 &&
                         cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin $d || exit 1
                     done'
        check "the ESP is vfat at /boot/efi (GPT p1, name EFI, 300 MiB at 2 MiB); p3 ends 67 sectors before the end; the swap's label swap; /tmp a tmpfs" \
            on root 'test "$(findmnt -no FSTYPE /boot/efi)" = vfat && test "$(findmnt -no SOURCE /boot/efi)" = /dev/nvme0n1p1 &&
                     test "$(lsblk -dno PARTLABEL /dev/nvme0n1p1)" = EFI &&
                     test "$(cat /sys/class/block/nvme0n1p1/start)" = 4096 && test "$(cat /sys/class/block/nvme0n1p1/size)" = 614400 &&
                     n=$(cat /sys/class/block/nvme0n1/size) && s=$(cat /sys/class/block/nvme0n1p3/start) && z=$(cat /sys/class/block/nvme0n1p3/size) &&
                     test $((s + z - 1)) = $((n - 67)) && test "$(cat /sys/class/block/nvme0n1p2/start)" = 618496 &&
                     test "$(blkid -s LABEL -o value "$(swapon --show=NAME --noheadings --raw)")" = swap &&
                     test "$(findmnt -no FSTYPE /tmp)" = tmpfs'
        check "fstab: defaults everywhere, the ESP check 2, / 1, the swap, /tmp tmpfs (NVMe: an SSD)" \
            on root "grep -qE '^UUID=\S+ +/boot/efi +vfat +defaults +0 2$' /etc/fstab &&
                     grep -qE '^/dev/mapper/luks-$uuid +/ +ext4 +defaults +0 1$' /etc/fstab &&
                     grep -qE '^/dev/mapper/luks-$suuid +swap +swap +defaults +0 0$' /etc/fstab &&
                     grep -qE '^tmpfs +/tmp +tmpfs +defaults,noatime,mode=1777 +0 0$' /etc/fstab"
        check "crypttab: both volumes, /crypto_keyfile.bin (600, 2048 bytes), keyscript=/bin/cat" \
            on root "test \"\$(grep -cv '^#' /etc/crypttab)\" = 2 && grep -qE '$(want_crypttab "$uuid")' /etc/crypttab &&
                     grep -qE '$(want_crypttab "$suuid")' /etc/crypttab && test \"\$(stat -c %a.%s /crypto_keyfile.bin)\" = 600.2048"
        check "GRUB: cryptdevice=, root=, resume= on the command line, GRUB_ENABLE_CRYPTODISK=y, GRUB_DISTRIBUTOR 'Q4OS_Andromeda'" \
            on root "grep -qx \"GRUB_CMDLINE_LINUX_DEFAULT='quiet cryptdevice=UUID=$uuid:luks-$uuid root=/dev/mapper/luks-$uuid resume=/dev/mapper/luks-$suuid loglevel=3 systemd.log_color=0 systemd.show_status=1'\" /etc/default/grub &&
                     grep -qx GRUB_ENABLE_CRYPTODISK=y /etc/default/grub && grep -qx \"GRUB_DISTRIBUTOR='Q4OS_Andromeda'\" /etc/default/grub &&
                     grep -qE '^\s*cryptomount -u ' /boot/grub/grub.cfg && ! grep -q '(on /dev/' /boot/grub/grub.cfg && grep -q 'resume=/dev/mapper/luks-$suuid' /proc/cmdline"
        check "the ESP: EFI/Q4OS_Andromeda's shim, GRUB, mm and stub; BOOTX64.EFI shim, its GRUB beside it" \
            on root 'e=/boot/efi/EFI/Q4OS_Andromeda; for f in shimx64.efi grubx64.efi mmx64.efi grub.cfg; do test -s $e/$f || exit 1; done &&
                     f=$(find /boot/efi/EFI -maxdepth 2 -ipath "*/boot/bootx64.efi" | head -n 1) && test -n "$f" && cmp -s $e/shimx64.efi "$f" &&
                     test -s "$(dirname "$f")/grubx64.efi"'
        check "the initramfs (600): the key file, crypttab, cryptroot; resume set to the swap volume" \
            on root 'i=$(ls /boot/initrd.img-* | head -n 1) && test "$(stat -c %a "$i")" = 600 && l=$(lsinitramfs "$i") &&
                     grep -qE "^(\./)?crypto_keyfile\.bin$" <<<"$l" && grep -qE "^(\./)?cryptroot/crypttab$" <<<"$l" &&
                     test "$(cat /sys/power/resume)" = "$(lsblk -dno MAJ:MIN "$(swapon --show=NAME --noheadings --raw)" | tr -d " ")"'
        check "no installer left: no calamares, no live-boot, install_type=live, the Live profile" \
            on root '! command -v calamares >/dev/null && ! dpkg-query -W -f "\${db:Status-Status}\n" live-boot 2>/dev/null | grep -qx installed &&
                     grep -qx install_type=live /etc/q4os/q4base.conf && grep -qx appliedprofile=q4os-live /etc/q4os/q4base.conf'
        check "the user tester (sudo), its password in /root/tester-password (600); root's and its hashes SHA-512" \
            on root 'id -nG tester | tr " " "\n" | grep -qx sudo && test "$(stat -c %a /root/tester-password)" = 600 &&
                     for u in tester root; do case $(getent shadow $u | cut -d: -f2) in "\$6\$"*) ;; *) exit 1 ;; esac; done'
        check "the passphrase is in no file of /etc, /root or /boot" no_leak /etc /root /boot
        echo "== q4os: BackShot1's bs1-adopt, twice"
        adopt q4os
        on root "umount $B" || true
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the installed disk never answered on SSH (console-q4os.log, screen-q4os-*.png: a second prompt in the initramfs?)"
        fails+=(q4os-boot)
    fi
    vm_kill
    unpass
fi

if ((${#fails[@]} == 0)); then
    echo "== q4os-nodrive: the disk alone, the passphrase typed at GRUB"
    t0=$SECONDS
    vm q4os-nodrive - typed
    shots q4os-nodrive 30 60 90 150 300
    if wait_ssh root 900; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed"
        booted q4os-nodrive
        on root 'mkdir -p -m 700 /run/bs1-check' || true
        timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/ || true
        on root 'bash /run/bs1-check/bs1-verify --unlock' >"$W/unlock-nodrive.txt" 2>&1 || true
        cat "$W/unlock-nodrive.txt"
        check "bs1-verify --unlock: UNLOCK=attended" grep -qx UNLOCK=attended "$W/unlock-nodrive.txt"
        check "the passphrase is in no file of /etc, /root, /var/log or /boot" no_leak /etc /root /var/log /boot
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the disk alone never answered on SSH with the passphrase typed (console-q4os-nodrive.log, screen-q4os-nodrive-*.png)"
        fails+=(q4os-nodrive-boot)
    fi
    vm_kill
    unpass
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
