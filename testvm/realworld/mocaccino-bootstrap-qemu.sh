#!/usr/bin/env bash
# Rehearse mocaccino-bootstrap.sh end to end in QEMU: the rescue stick
# installs MocaccinoOS v26.12 (KDE) onto a blank NVMe disk the way its
# Calamares does "Erase disk" with "Encrypt system", from the ISO on a fake
# mybig512; then that disk boots GRUB by the NVRAM entry grub-install made,
# the passphrase typed at GRUB's prompt and at the initramfs's; then
# BackShot1's bs1-adopt, which can only record this install as attended
# (family A, for GRUB opening /boot inside LUKS: bs1-luks's reason is
# grub_luks_reason's; docs/design/mocaccino.md).  On a KVM host,
# through QEMU's user network (the install needs no network):
#
#   mocaccino-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO MocaccinoOS-KDE-0.20261201.iso (its sha256 is checked by
# mocaccino-bootstrap.sh).  Everything is written in WORK_DIR: the stick's
# copy (with a fresh key added by stick/add-ssh-key.sh), a 40 GiB NVMe disk
# (serial BKOMOCTEST), a fake mybig512 (USB, GPT, one 12 GiB XFS partition
# labelled mybig512, as the Thinkpad's), OVMF's variables, keys, console
# logs.  The drive is staged over SSH as mybig512 is: the ISO and the script
# in backshot1/mocaccino/, the keys in backshot1/keys/ with a fresh
# disk-passphrase (24 lower-case letters and digits, which QEMU's sendkey
# names as themselves; no final newline, as BackShot1 keeps it).  The
# firmware is OVMF's Secure Boot build with an empty store, so Secure Boot is
# off but supported, as on the Thinkpad.  8 GiB of RAM, as the Thinkpad has.
# Three boots:
#
#   rescue     the stick, the blank disk and the drive: mocaccino-bootstrap.sh;
#              then the teardown: nothing of the disk or /run/bko-mocaccino
#              still mounted, in any process's mount namespace, no LUKS
#              mapping left open, no loop device left on the ISO or its
#              squashfs, an NVRAM entry for \EFI\Mocaccino_Linux\grubx64.efi,
#              and the drive unmounts
#   mocaccino  the disk and the drive, from NVRAM.  GRUB's prompt is on
#              OVMF's console, which QEMU's serial carries: console-boot.py
#              types the passphrase there.  Once GRUB says a key slot
#              opened, the passphrase is typed blind on the keyboard too
#              (omarchy/type-luks-passphrase.py: dracut's crypt module asks
#              behind Plymouth's splash, if it asks), until root's SSH
#              answers with the fixed host key.  Then the boot finished with
#              no failed unit, the firmware booted
#              \EFI\Mocaccino_Linux\grubx64.efi, and the installer's layout:
#              / ext4 on /dev/mapper/luks-<UUID> (LUKS1, GPT name root, two
#              key slots: the passphrase and /crypto_keyfile.bin), the ESP
#              vfat at /boot/efi, /tmp a tmpfs, /swapfile the swap; fstab's
#              and crypttab's lines; dracutlukscfg's file; GRUB's command
#              line with rd.luks.uuid=, GRUB_ENABLE_CRYPTODISK=y,
#              GRUB_DISTRIBUTOR 'Mocaccino Linux'; EFI/Mocaccino_Linux's GRUB
#              and EFI/boot/bootx64.efi the same; no installer left; the user
#              tester; sshd and avahi enabled.  Whether the initramfs asked
#              too is written down (mocaccino-facts.txt), not checked.  Then
#              BackShot1's scripts staged on the drive as `backshot1 stage`
#              does (bs1.conf: moctest, BKOMOCTEST, mybig512); bs1-adopt
#              (sshd -T lets root in by key; the record family A, dracut, GRUB's reason;
#              crypttab as the installer left it); bs1-adopt again (nothing
#              changed); the passphrase in neither log
#   mocaccino-nodrive  the disk alone, typed as above: it answers, and
#              bs1-verify --unlock says UNLOCK=attended; the passphrase in
#              no file of /etc, /root, /var/log or /boot
#
# No drive boot: with family A the drive unlocks nothing (backshot1's cycle
# refuses an attended run; the restore is done by hand, as Manjaro's GRUB
# cryptodisk was).  Keys typed after the volume opened land in SDDM's
# password field (a failed login for tester, logged without the text).
#
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR instead: a
# cool disk, as cmp-run.sh's "!" does, where a small host's RAM disk can't
# hold the install.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it
# isn't ../../stick's.  PORT (default 2996, which no other bootstrap
# rehearsal takes) must be free on 127.0.0.1; vm() checks it.
#
# Run it under `cmp-run.sh --reserve 8 12` with WEAR_TAG=mocaccino:rehearse
# and DISK_DIR on /bkoscratch, on a host `pick-host --reserve 8 12` gives
# (estimates, as alma's and centos's 8 GiB guests: QEMU's 8 GiB and its
# overhead; in WORK_DIR the stick's copy and the fake mybig512 holding a copy
# of the ISO; the 40G qcow2, which a full KDE install grows, on DISK_DIR).
# This script can't tell whether it runs under a reservation.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: mocaccino-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-2996}                  # a default no other bootstrap rehearsal uses; vm() checks it is free
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOMOCTEST HOST=moctest
TDEV=nvme0n1 SIZE=40G           # the target disk
BIG=mybig512                   # bs1.conf's BACKUP_LABEL, as the Thinkpad's (thinkpad.conf)
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/mocaccino
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "mocaccino-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi"
# The record's fields as the rehearsal prints them (REC_FIELDS, run on the
# guest after sourcing /etc/backshot1/luks-unlock), and what bs1-adopt must
# have written (want_family_a, a pattern): family A, dracut, GRUB's reason
# first (lk_grub_luks puts it first, whatever else follows it).
REC_FIELDS='echo "family=$family generator=$generator volumes=$volumes reason=$reason"'
want_family_a() { echo '^family=A generator=dracut volumes= reason=GRUB asks for the passphrase of [^ ]+ before Linux: /boot is inside LUKS'; }
# want_crypttab UUID: crypttab's line as the installer wrote it, which
# family A leaves alone.
want_crypttab() { printf 'luks-%s +UUID=%s +none luks$\n' "$1" "$1"; }

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -p -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C mocaccino-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@mocaccino-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'mocaccino-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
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
      -o HostKeyAlias=mocaccino-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=mocaccino-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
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
    # the Thinkpad).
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
    # The monitor, for the keyboard (type-luks-passphrase.py), and QMP, for
    # screendumps.
    rm -f "$W/monitor-$1.sock" "$W/qmp-$1.sock"
    # The port free, so another session's VM on this host is never reached.
    # SO_REUSEADDR: the last boot's TIME_WAIT sockets on the port (its ssh
    # sessions through the forward) are no conflict, as they are none to
    # QEMU's forward; a listening socket (another VM's forward) still is.
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$PORT" 2>/dev/null ||
        die "127.0.0.1:$PORT is taken (another session's VM?): give another PORT"
    ${wrap[@]+"${wrap[@]}"} qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none \
        -monitor "unix:$W/monitor-$1.sock,server,nowait" -qmp "unix:$W/qmp-$1.sock,server,nowait" \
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
# gone and reaped, the typer and the screendumps stopped.
vm_kill() {
    typer_stop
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
# typer_after_grub NAME DELAY...: once GRUB's console says a key slot opened
# (or after 300 s), the passphrase and Enter typed on the keyboard after each
# DELAY s, for the initramfs's prompt behind Plymouth; typer_stop ends it.
typer_pid=
typer_after_grub() {
    local n=$1; shift
    ( end=$((SECONDS + 300))
      until grep -qaE 'Slot [0-9]+ opened' "$W/console-$n.log" 2>/dev/null || ((SECONDS >= end)); do sleep 2; done
      exec python3 "$HERE/../omarchy/type-luks-passphrase.py" "$W/monitor-$n.sock" "$PASS" "$@" ) >"$W/typer-$n.log" 2>&1 &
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
# The drive staged as mybig512 is (backshot1/README.md; docs/design/mocaccino.md,
# "Real run"): the script and the ISO in backshot1/mocaccino/, the keys in
# backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/mocaccino-bootstrap.sh" "$P/mocaccino-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/mocaccino-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  mocaccino-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^copy took|^GRUB.s image|^initramfs ' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "mocaccino-bootstrap.sh ran to the end" grep -qx BKO-MOCACCINO-INSTALL-OK "$W/bootstrap.log"
check "GRUB's image opens the volume itself (cryptomount -u in grubx64.efi)" grep -qE "^GRUB's image: cryptomount -u [0-9a-f-]+$" "$W/bootstrap.log"
check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|/dev/mapper/luks-'"
check "no LUKS mapping is left open" on backotter "! ls /dev/mapper | grep -q '^luks-'"
check "nothing of the bootstrap's /run/bko-mocaccino is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-mocaccino' && ! test -e /run/bko-mocaccino"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-mocaccino /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-mocaccino|rootfs.squashfs\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "grub-install made an NVRAM entry for \\EFI\\Mocaccino_Linux\\grubx64.efi" grep -qi 'EFI.Mocaccino_Linux.grubx64.efi' "$W/efibootmgr-rescue.txt"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/crypttab /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/systemd/sleep.conf.d/* /root/.ssh/authorized_keys /etc/backshot1/luks-unlock /boot/initramfs-* 2>&1'
uuid=
# adopt NAME: BackShot1 staged on the drive, as `backshot1 stage` does on
# mybig512 (the keys are there already, from the rescue boot), then
# bs1-adopt twice.  Sets uuid, the root volume's LUKS UUID.
adopt() {
    local n=$1 names=() rc x f0=${#fails[@]}
    uuid=$(on root 'cryptsetup luksUUID /dev/nvme0n1p2' || true)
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
    # Case-blind keyword: MocaccinoOS 26.12's sshd -T prints "PermitRootLogin"
    # (rehearsal), older OpenSSH lower-cases it; still whole-line.
    check "sshd -T: permitrootlogin prohibit-password/without-password (root by key only)" grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/$n-sshd.txt"
    on root ". /etc/backshot1/luks-unlock && $REC_FIELDS" >"$W/luks-record.txt" 2>&1 || true
    cat "$W/luks-record.txt"
    check "the record: family A (attended), dracut, GRUB's reason first" grep -qE "$(want_family_a)" "$W/luks-record.txt"
    on root 'cat /etc/crypttab' >"$W/crypttab.adopted" 2>&1 || true
    check "crypttab as the installer wrote it: luks-<UUID> UUID=<UUID> none luks, its only line" \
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
             journalctl -b -o cat | grep -iE "passphrase|cryptsetup|crypto_keyfile" | head -n 20' >"$W/$n-facts.txt" 2>&1 || true
    check "the boot finished: $(cat "$W/$n-state.txt")" grep -qxE 'running|degraded' "$W/$n-state.txt"
    check "no unit failed: $(tr '\n' ' ' <"$W/$n-failed.txt")" test ! -s "$W/$n-failed.txt"
    check "/ is on /dev/mapper/luks-$uuid" on root "findmnt -no SOURCE / | grep -qx '/dev/mapper/luks-$uuid'"
    check "GRUB asked for the passphrase on the console" grep -qaiE 'enter passphrase for' "$W/console-$n.log"
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, \\EFI\\Mocaccino_Linux\\grubx64.efi" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qi 'EFI.Mocaccino_Linux.grubx64.efi'"
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    echo "== mocaccino: the disk and $BIG, from NVRAM, the passphrase typed at GRUB and on the keyboard"
    vm mocaccino drive typed
    typer_after_grub mocaccino 10 20 30 45 60 90 120 160
    shots mocaccino 30 60 90 150
    if wait_ssh root 900; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        uuid=$(on root 'cryptsetup luksUUID /dev/nvme0n1p2' || true)
        booted mocaccino
        on root 'cat /etc/os-release; hostname; systemctl is-enabled sshd.service avahi-daemon.service;
                 findmnt -R /; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE; swapon --show; cat /etc/fstab /etc/crypttab;
                 cryptsetup luksDump /dev/nvme0n1p2 | grep -E "^(Version|Cipher|Hash|MK bits)|^Key Slot"; ls -la /boot /crypto_keyfile.bin;
                 find /boot/efi -type f | sort; grep -E "^GRUB_" /etc/default/grub; grep -E "^\s*(menuentry|submenu|cryptomount) " /boot/grub/grub.cfg;
                 cat /proc/cmdline; lsinitrd -m /boot/initramfs-*-mocaccino | tail -n 40; id tester' >"$W/mocaccino-facts-2.txt" 2>&1 || true
        cat "$W/mocaccino-facts-2.txt" >>"$W/mocaccino-facts.txt"
        check "os-release says MocaccinoOS" grep -qx 'ID=mocaccinoos' "$W/mocaccino-facts.txt"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "sshd and avahi are enabled" on root 'systemctl is-enabled -q sshd.service && systemctl is-enabled -q avahi-daemon.service'
        check "/ is ext4 on luks-<UUID>: LUKS1, GPT name root, no file system label, two key slots" \
            on root 'test "$(findmnt -no FSTYPE /)" = ext4 && d=/dev/nvme0n1p2 && test "$(lsblk -dno PARTLABEL $d)" = root &&
                     test "$(cryptsetup luksDump $d | sed -n "s/^Version:\s*//p")" = 1 && test -z "$(blkid -s LABEL -o value "$(findmnt -no SOURCE /)")" &&
                     test "$(cryptsetup luksDump $d | grep -c "^Key Slot [0-7]: ENABLED")" = 2 &&
                     cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin $d'
        check "the ESP is vfat at /boot/efi (GPT p1, 300 MiB at 2 MiB), /tmp a tmpfs, /swapfile the swap (512 MiB, 600)" \
            on root 'test "$(findmnt -no FSTYPE /boot/efi)" = vfat && test "$(findmnt -no SOURCE /boot/efi)" = /dev/nvme0n1p1 &&
                     test "$(cat /sys/class/block/nvme0n1p1/start)" = 4096 && test "$(cat /sys/class/block/nvme0n1p1/size)" = 614400 &&
                     test "$(findmnt -no FSTYPE /tmp)" = tmpfs && test "$(swapon --show=NAME,TYPE --noheadings --raw)" = "/swapfile file" &&
                     test "$(stat -c %s.%a /swapfile)" = 536870912.600'
        check "fstab: defaults everywhere, / check 1, the ESP 2, /swapfile, /tmp tmpfs (NVMe: an SSD)" \
            on root 'grep -qE "^UUID=\S+ +/boot/efi +vfat +defaults +0 2$" /etc/fstab &&
                     grep -qE "^/dev/mapper/luks-\S+ +/ +ext4 +defaults +0 1$" /etc/fstab &&
                     grep -qE "^/swapfile +swap +swap +defaults +0 0$" /etc/fstab &&
                     grep -qE "^tmpfs +/tmp +tmpfs +defaults,noatime,mode=1777 +0 0$" /etc/fstab'
        check "crypttab: luks-<UUID> UUID=<UUID> none luks; /crypto_keyfile.bin 600; dracutlukscfg's file" \
            on root "test \"\$(grep -cv '^#' /etc/crypttab)\" = 1 && grep -v '^#' /etc/crypttab | grep -qE '$(want_crypttab "$uuid")' &&
                     test \"\$(stat -c %a.%s /crypto_keyfile.bin)\" = 600.2048 &&
                     grep -qx 'install_items+=\" /etc/crypttab /crypto_keyfile.bin \"' /etc/dracut.conf.d/calamares-luks.conf"
        check "GRUB: rd.luks.uuid= on the command line, GRUB_ENABLE_CRYPTODISK=y, GRUB_DISTRIBUTOR 'Mocaccino Linux'" \
            on root "grep -qE \"^GRUB_CMDLINE_LINUX_DEFAULT='quiet rd.luks.uuid=$uuid( splash)?( |')\" /etc/default/grub &&
                     grep -qx GRUB_ENABLE_CRYPTODISK=y /etc/default/grub && grep -qx \"GRUB_DISTRIBUTOR='Mocaccino Linux'\" /etc/default/grub &&
                     grep -qE '^\s*cryptomount -u ' /boot/grub/grub.cfg && ! grep -q '(on /dev/' /boot/grub/grub.cfg && test -x /etc/grub.d/30_os-prober"
        check "the ESP: EFI/Mocaccino_Linux/grubx64.efi, and EFI/boot/bootx64.efi the same (installEFIFallback)" \
            on root 'e=/boot/efi/EFI; test -s $e/Mocaccino_Linux/grubx64.efi &&
                     f=$(find $e -maxdepth 2 -iname bootx64.efi | head -n 1) && test -n "$f" && cmp -s $e/Mocaccino_Linux/grubx64.efi "$f"'
        # The live initramfs had this very name (the ISO's /boot/Initrd links
        # to it, and may stay if no package owns the link): the rebuilt one is
        # told by its crypttab, which the live system hasn't.
        check "the initramfs: dracut's own (mocaccino-dracut), its crypt module and /etc/crypttab, not the live one" \
            on root 'i=$(ls /boot/initramfs-vanilla-x86_64-*-mocaccino) && test "$(echo "$i" | wc -l)" = 1 && lsinitrd -m "$i" | grep -qx crypt &&
                     lsinitrd "$i" | grep -qE "(^|[[:space:]])etc/crypttab$"'
        check "no installer left: no calamares, no /etc/calamares, no Installer.desktop for tester" \
            on root '! command -v calamares >/dev/null && test ! -e /etc/calamares &&
                     for f in /home/tester/Desktop/Installer.desktop /etc/skel/Desktop/Installer.desktop; do test ! -e $f && test ! -L $f || exit 1; done'
        check "the user tester (wheel), its password in /root/tester-password (600); root's and its hashes yescrypt" \
            on root 'id -nG tester | tr " " "\n" | grep -qx wheel && test "$(stat -c %a /root/tester-password)" = 600 &&
                     for u in tester root; do case $(getent shadow $u | cut -d: -f2) in "\$y\$"*) ;; *) exit 1 ;; esac; done'
        check "the passphrase is in no file of /etc, /root or /boot" no_leak /etc /root /boot
        echo "  the initramfs's prompt (not checked): $(grep -ciE 'passphrase' "$W/mocaccino-facts.txt" || true) journal lines about a passphrase; typer: $(tr '\n' ' ' <"$W/typer-mocaccino.log")"
        echo "== mocaccino: BackShot1's bs1-adopt, twice"
        adopt mocaccino
        on root "umount $B" || true
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the installed disk never answered on SSH (console-mocaccino.log, screen-mocaccino-*.png, typer-mocaccino.log)"
        fails+=(mocaccino-boot)
    fi
    vm_kill
    unpass
fi

if ((${#fails[@]} == 0)); then
    echo "== mocaccino-nodrive: the disk alone, the passphrase typed at GRUB and on the keyboard"
    t0=$SECONDS
    vm mocaccino-nodrive - typed
    typer_after_grub mocaccino-nodrive 10 20 30 45 60 90 120 160
    shots mocaccino-nodrive 30 60 90 150
    if wait_ssh root 900; then
        typer_stop
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed"
        booted mocaccino-nodrive
        on root 'mkdir -p -m 700 /run/bs1-check' || true
        timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/ || true
        on root 'bash /run/bs1-check/bs1-verify --unlock' >"$W/unlock-nodrive.txt" 2>&1 || true
        cat "$W/unlock-nodrive.txt"
        check "bs1-verify --unlock: UNLOCK=attended" grep -qx UNLOCK=attended "$W/unlock-nodrive.txt"
        check "the passphrase is in no file of /etc, /root, /var/log or /boot" no_leak /etc /root /var/log /boot
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the disk alone never answered on SSH with the passphrase typed (console-mocaccino-nodrive.log, screen-mocaccino-nodrive-*.png)"
        fails+=(mocaccino-nodrive-boot)
    fi
    vm_kill
    unpass
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
