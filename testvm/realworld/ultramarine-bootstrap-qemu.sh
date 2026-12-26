#!/usr/bin/env bash
# Rehearse ultramarine-bootstrap.sh end to end in QEMU: the rescue system
# installs Ultramarine Linux 45 onto a blank NVMe disk the way its Anaconda
# Web UI does "Use entire disk" with "Encrypt", from the ISO on a fake
# mybig512, then that disk boots shim by the NVRAM entry the installer's
# efibootmgr made, its passphrase typed on the keyboard; then BackShot1's
# bs1-adopt, whose family S (bs1-luks: dracut with systemd, the drive's key
# in crypttab's key field) makes it unlock from that drive.  On a KVM host
# (no network needed: everything comes from the ISO), through QEMU's user
# network:
#
#   ultramarine-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO ultramarine-45-live-anaconda-x86_64.iso (in
# /bkoscratch/rebuild-inputs/ultramarine45/ on czerny; its sha256 is checked
# by ultramarine-bootstrap.sh).  Everything is written in WORK_DIR: the
# stick's copy (with a fresh key added by stick/add-ssh-key.sh), a 40 GiB
# NVMe disk (serial BKOUMTEST), a fake mybig512 (USB, GPT, one 12 GiB XFS
# partition labelled mybig512, as the A100's), OVMF's variables, keys,
# console logs.  The drive is staged over SSH as mybig512 is: the ISO and the
# script in backshot1/ultramarine/, the keys in backshot1/keys/ with a fresh
# disk-passphrase (24 lower-case letters and digits, which QEMU's sendkey
# names as themselves; no final newline, as BackShot1 keeps it).  The
# firmware is OVMF's Secure Boot build with an empty store, so Secure Boot is
# off but supported, as on the A100.  8 GiB of RAM, as the A100 has.
# Four boots:
#
#   rescue        the stick, the blank disk and the drive:
#                 ultramarine-bootstrap.sh; then the teardown: nothing of the
#                 disk or /run/bko-ultramarine still mounted, in any
#                 process's mount namespace, no LUKS mapping left open, no
#                 loop device left on the ISO or its EROFS, an NVRAM entry
#                 Ultramarine for \EFI\fedora\shimx64.efi, and the drive
#                 unmounts
#   ultramarine   the disk and the drive, from NVRAM, the passphrase typed
#                 blind (omarchy/type-luks-passphrase.py: Plymouth asks)
#                 until root's SSH answers with the fixed host key; then the
#                 boot finished with no failed unit (but mcelog.service where
#                 mcelog refuses an AMD CPU: no_failed_unit), SELinux enforcing with
#                 no AVC (but the image's own: no_denial), the firmware booted
#                 \EFI\fedora\shimx64.efi, and
#                 the installer's layout: the ESP vfat 600 MiB ("EFI System
#                 Partition") at /boot/efi, /boot ext4 2 GiB, / and /home the
#                 btrfs subvolumes root and home (label ultramarine,
#                 compress=zstd:1) on /dev/mapper/luks-<UUID> (LUKS2,
#                 allow-discards), zram the only swap; fstab's and crypttab's
#                 lines, /etc/default/grub's command line, /etc/kernel/
#                 cmdline and the BLS entries (the kernel's and the rescue
#                 image's); graphical.target with Plasma Login Manager (the
#                 image's display manager: it has no SDDM) running, Taidan's
#                 markers gone and its trigger disabled; tester in wheel with zsh; sshd,
#                 avahi and firewalld (ssh, mdns) running.  Then BackShot1's
#                 scripts staged on the drive as `backshot1 stage` does
#                 (bs1.conf: umtest, BKOUMTEST, mybig512); bs1-adopt (sshd -T
#                 lets root in by key; the record family S, dracut,
#                 luks-<UUID>:<UUID>:S, the key on mybig512's XFS;
#                 crypttab's line the installer's with the drive's key and
#                 keyfile-timeout=30s after its options, the installer's
#                 file kept for --luks-off; the remade initramfs's crypttab
#                 gives the volume the drive's key); bs1-adopt again
#                 (nothing changed or remade); the passphrase in neither log
#   ultramarine-drive    the disk and the drive, nothing typed: it answers,
#                        and bs1-verify --unlock says UNLOCK=drive
#   ultramarine-nodrive  the disk alone: the passphrase typed after the 30 s
#                        keyfile-timeout, bs1-verify --unlock (from a copy
#                        in /run) says it was typed; the passphrase in no
#                        file of /etc, /root, /var/log or /boot
#
# The drive and nodrive boots check again that the boot finished with no
# failed unit, SELinux enforcing, / on /dev/mapper/luks-<UUID>, and the
# firmware booted \EFI\fedora\shimx64.efi.  Keys typed after the volume
# opened land in Plasma Login's password field (a failed login, logged
# without the text).
#
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR instead: a
# cool disk, as cmp-run.sh's "!" does, where a small host's RAM disk can't
# hold the install.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it
# isn't ../../stick's (a rebuild's fixed copy of testvm/ has no stick/
# beside it).
#
# ULTRAMARINE_GUEST=NAME, for testvm/make-ultramarine.sh (a rehearsal never
# sets it), installs the test guest NAME: the rescue boot as above, its
# checks made, with the host name NAME, a 32 GiB disk on virtio (vda, the
# same serial: the farm's bus) and OVMF without Secure Boot (vm-run
# --no-secure-boot's firmware, on the same variable store); then the
# ultramarine boot alone (the disk only, with a bootindex, so that it comes
# before the "EFI Internal Shell" this firmware has; the passphrase typed),
# its checks made (the partitions are vda1 to vda3), and, in BackShot1's
# adopt's place, the script ULTRAMARINE_GUEST_SETUP=FILE run as root on it
# (bash -s, its output in WORK_DIR/guest-setup.log), which makes the later
# boots ask for the passphrase on the serial console.  No drive or nodrive
# boot.  Prints INSTALLED in PASS's place; WORK_DIR/keys (id_ed25519,
# disk-passphrase), WORK_DIR/vars.fd and DISK_DIR/internal.qcow2 are then
# the guest's.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: ultramarine-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-2997}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOUMTEST HOST=umtest
GUEST=${ULTRAMARINE_GUEST:-}    # a guest's install (above)
TDEV=nvme0n1 PS=p SIZE=40G      # the target disk, and its partitions' infix (nvme0n1p1)
if [[ -n $GUEST ]]; then
    [[ -n ${ULTRAMARINE_GUEST_SETUP:-} && -s $ULTRAMARINE_GUEST_SETUP ]] ||
        { echo "ultramarine-bootstrap-qemu: ULTRAMARINE_GUEST needs ULTRAMARINE_GUEST_SETUP, the guest's setup script" >&2; exit 2; }
    HOST=$GUEST TDEV=vda PS='' SIZE=32G
fi
BIG=mybig512                   # bs1.conf's BACKUP_LABEL, as the A100's was
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/ultramarine
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "ultramarine-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi hold xcheck zimaos"
KEYSPEC=/backshot1/keys/disk-passphrase:LABEL=$BIG
# The record's fields as the rehearsal prints them (REC_FIELDS, run on the
# guest after sourcing /etc/backshot1/luks-unlock), and what bs1-adopt must
# have written for UUID (want_record): family S, dracut, the key on the
# drive's XFS.
REC_FIELDS='echo "family=$family generator=$generator volumes=$volumes label=$label path=$path fstype=$fstype"'
want_record() { echo "family=S generator=dracut volumes=luks-$1:$1:S label=$BIG path=/backshot1/keys/disk-passphrase fstype=xfs"; }
# want_crypttab UUID: crypttab's line after bs1-adopt: the installer's
# "luks-UUID UUID=UUID none discard,x-initrd.attach" with the drive's key in
# the key field and keyfile-timeout=30s after the installer's options,
# tab-separated as bs1-luks's lk_tab_edit writes it.
want_crypttab() { printf 'luks-%s\tUUID=%s\t%s\tdiscard,x-initrd.attach,keyfile-timeout=30s\n' "$1" "$1" "$KEYSPEC"; }

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -p "$(dirname "$K")"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C ultramarine-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@ultramarine-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'ultramarine-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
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
      -o HostKeyAlias=ultramarine-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=ultramarine-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).  --foreground: ssh may
# read a terminal on stdin.
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

# labels NAME PATH...: restorecon -nvR over those PATHs that exist, its
# output kept in $W/restorecon-NAME.txt, so a FAIL shows what is mislabelled.
# A path the run didn't make (/usr/local/lib/backshot1: family S puts nothing
# there) would otherwise fail the check on restorecon's "No such file" alone
# (rehearsal 4).  True when ssh ran it, some PATH exists and restorecon would
# change nothing and said nothing.
labels() {
    local n=$1; shift
    on root "set --; for p in $*; do if test -e \"\$p\"; then set -- \"\$@\" \"\$p\"; fi; done
             test \$# -gt 0 && restorecon -nvR \"\$@\"" >"$W/restorecon-$n.txt" 2>&1 && test ! -s "$W/restorecon-$n.txt"
}

# sleep_labels: bs1-adopt's sleep drop-in and its directory are there, both
# systemd_conf_t (labels would skip them if they weren't); kept in
# $W/sleep-labels.txt.  Only the type: restorecon without -F leaves the user.
SLEEP_D=/etc/systemd/sleep.conf.d
sleep_labels() {
    on root "stat -c '%C %n' $SLEEP_D $SLEEP_D/90-backshot1.conf" >"$W/sleep-labels.txt" 2>&1 &&
        test "$(grep -cE "^[a-z_]+:object_r:systemd_conf_t:s0 $SLEEP_D(/90-backshot1\.conf)?\$" "$W/sleep-labels.txt")" = 2
}

qemu_pid=
vm() {      # vm NAME [rescue|drive]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "nvme,drive=internal,serial=$SERIAL")
    local big=(-drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512")
    # Secure Boot's firmware with an empty store (off, but supported, as on
    # the A100); a guest's: virtio, and vm-run --no-secure-boot's.
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    if [[ -n $GUEST ]]; then
        d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "virtio-blk-pci,drive=internal,serial=$SERIAL")
        fw=(-machine q35 -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd")
        # The installed disk first past the rescue boot (where the stick has
        # bootindex 1): this build has an "EFI Internal Shell", which never
        # boots on (nobara44's first build).  The installer's own entry
        # Ultramarine is on that disk and first in BootOrder, so it is the
        # one the firmware takes; the ultramarine boot's check holds it to
        # that.
        [[ ${2:-} == rescue ]] || d[3]+=,bootindex=1
    fi
    case ${2:-} in
    rescue) d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1" "${big[@]}") ;;
    drive) d+=("${big[@]}") ;;
    esac
    # The monitor, for the keyboard (type-luks-passphrase.py), and QMP, for
    # screendumps.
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
vm_off() {      # vm_off USER CMD: CMD powers it off; then waits, and kills only this QEMU
    ON_TIMEOUT=60 on "$1" "$2" >/dev/null 2>&1 || true
    for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
    vm_kill
}
# vm_kill: this QEMU surely gone (TERM, then KILL) and reaped, its
# screendumps stopped; only then is qemu_pid cleared.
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
# typer NAME DELAY...: the passphrase and Enter typed after each DELAY s;
# typer_stop ends it (once SSH answers).
typer_pid=
typer() {
    python3 "$HERE/../omarchy/type-luks-passphrase.py" "$W/monitor-$1.sock" "$PASS" "${@:2}" >"$W/typer-$1.log" 2>&1 &
    typer_pid=$!
}
typer_stop() { [[ -z $typer_pid ]] || kill "$typer_pid" 2>/dev/null || true; typer_pid=; }
# shot NAME TAG: the screen as WORK_DIR/screen-NAME-TAG.png, through QMP;
# shots NAME SECONDS...: one after each (in the background).  Plymouth
# says nothing on the serial port.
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
# firmware_boots NAME: what OVMF's boot manager loaded and started, and
# what failed, from NAME's serial console (for a guest that never answered).
firmware_boots() {
    echo "        the firmware's boot options (console-$1.log):"
    grep -aoE 'BdsDxe: [^[:cntrl:]]*' "$W/console-$1.log" 2>/dev/null | sed 's/^/          /' || echo "          none on the serial console"
}
# no_leak DIR...: the passphrase (sent on ssh's stdin, never a command
# line) in no file under the installed system's DIRs.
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
# The drive staged as mybig512 is (docs/design/ultramarine.md, "Real run"):
# the script and the ISO in backshot1/ultramarine/, the keys in
# backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/ultramarine-bootstrap.sh" "$P/ultramarine-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/ultramarine-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  ultramarine-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^copy took|files had no label' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "ultramarine-bootstrap.sh ran to the end" grep -qx BKO-ULTRAMARINE-INSTALL-OK "$W/bootstrap.log"
check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|/dev/mapper/luks-'"
check "no LUKS mapping is left open" on backotter "! ls /dev/mapper | grep -q '^luks-'"
check "nothing of the bootstrap's /run/bko-ultramarine is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-ultramarine' && ! test -e /run/bko-ultramarine"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-ultramarine /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its EROFS" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-ultramarine|squashfs.img\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "an NVRAM entry Ultramarine for \\EFI\\fedora\\shimx64.efi" sh -c "grep 'Ultramarine' '$W/efibootmgr-rescue.txt' | grep -qi 'EFI.fedora.shimx64.efi'"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/systemd/sleep.conf.d/* /root/.ssh/authorized_keys 2>&1'
LUKS_FILES='sha256sum /etc/crypttab /etc/dracut.conf.d/* /boot/initramfs-*.img /etc/backshot1/luks-unlock /etc/backshot1/orig/* /usr/local/lib/backshot1/* 2>&1'
uuid=
# adopt NAME: BackShot1 staged on the drive, as `backshot1 stage` does on
# mybig512 (the keys are there already, from the rescue boot), then
# bs1-adopt twice.  Sets uuid, the root volume's LUKS UUID.
adopt() {
    local n=$1 names=() rc x f0=${#fails[@]}
    uuid=$(on root "cryptsetup luksUUID /dev/${TDEV}${PS}3" || true)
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
    # Ultramarine 45's OpenSSH prints the keyword as PermitRootLogin (rehearsal
    # 4), upstream's as permitrootlogin; the value stays exact.
    check "sshd -T: permitrootlogin prohibit-password/without-password (root by key only)" grep -qxE '(permitrootlogin|PermitRootLogin) (prohibit-password|without-password)' "$W/$n-sshd.txt"
    on root ". /etc/backshot1/luks-unlock && $REC_FIELDS" >"$W/luks-record.txt" 2>&1 || true
    cat "$W/luks-record.txt"
    check "the record: $(want_record "$uuid")" grep -qxF "$(want_record "$uuid")" "$W/luks-record.txt"
    on root 'cat /etc/crypttab' >"$W/crypttab.adopted" 2>&1 || true
    check "crypttab: luks-<UUID>'s line, its only one, the installer's with the drive's key and keyfile-timeout=30s" \
        sh -c 'test "$(grep -cv "^#" "$1")" = 1 && grep -qxF "$2" "$1"' sh "$W/crypttab.adopted" "$(want_crypttab "$uuid")"
    check "crypttab is still mode 600" on root 'test "$(stat -c %a /etc/crypttab)" = 600'
    check "the installer's crypttab (luks-<UUID> UUID=<UUID> none discard,x-initrd.attach) kept for --luks-off" \
        on root "grep -qxF 'luks-$uuid UUID=$uuid none discard,x-initrd.attach' /etc/backshot1/orig/%etc%crypttab"
    on root 'lsinitrd -f etc/crypttab /boot/initramfs-$(uname -r).img' >"$W/initramfs-crypttab.txt" 2>&1 || true
    check "the remade initramfs's crypttab gives luks-<UUID> the drive's key" \
        grep -qE "^luks-${uuid}[[:space:]]+(UUID=|/dev/disk/by-uuid/)${uuid}[[:space:]]+${KEYSPEC}[[:space:]]" "$W/initramfs-crypttab.txt"
    check "SELinux: crypttab's, the remade files' and the sleep drop-in's labels are the policy's (restorecon-adopt.txt)" \
        labels adopt /etc/crypttab /etc/backshot1 /etc/dracut.conf.d /usr/local/lib/backshot1 /etc/ssh /root/.ssh /etc/systemd/sleep.conf.d
    check "SELinux: the sleep drop-in and its directory are there, both systemd_conf_t (sleep-labels.txt)" sleep_labels
    on root "$ADOPT_FILES; $LUKS_FILES" >"$W/adopt-files.txt" || true
    set +e
    on root "sh $BS1/bs1-adopt" >"$W/adopt-2.log" 2>&1
    rc=$?
    set -e
    on root "$ADOPT_FILES; $LUKS_FILES" >"$W/adopt-files-2.txt" || true
    check "a second bs1-adopt changes nothing and remakes nothing" \
        sh -c "test $rc = 0 && grep -q \"unchanged; the initramfs isn't remade\" '$W/adopt-2.log' && cmp -s '$W/adopt-files.txt' '$W/adopt-files-2.txt'"
    check "the passphrase is in neither adopt log" sh -c "! grep -qaF -f '$PASS' '$W/adopt.log' '$W/adopt-2.log'"
}

# no_failed_unit FILE: the check that no unit failed (FILE: systemctl
# --failed's lines), with one unit excused, and only where QEMU's -cpu host
# passes an AMD CPU: mcelog.service, when its journal says mcelog refuses
# this processor.  Ultramarine installs and enables mcelog (as Fedora's live
# image has it), which decodes Intel machine checks only; on AMD family 0x17
# and later it exits 1 at every boot ("AMD Processor family 25: mcelog does
# not support this processor.  Please use the edac_mce_amd module
# instead.", rehearsal 3 on czerny).  The A100's Intel N100 runs it, so
# there it must not fail.
no_failed_unit() {
    local f=$1 vendor why excused=
    if grep -q '^mcelog\.service ' "$f"; then
        vendor=$(on root "sed -n 's/^vendor_id[[:space:]]*:[[:space:]]*//p' /proc/cpuinfo | head -n 1" 2>/dev/null || true)
        why=$(on root 'journalctl -b -u mcelog.service --no-pager -o cat' 2>/dev/null || true)
        if [[ $vendor == AuthenticAMD && $why == *"mcelog does not support this processor"* ]]; then
            grep -v '^mcelog\.service ' "$f" >"${f%.txt}-unexcused.txt" || true
            f=${f%.txt}-unexcused.txt
            excused=" (mcelog.service excused: the CPU is AuthenticAMD, which mcelog refuses)"
        fi
    fi
    check "no unit failed: $(tr '\n' ' ' <"$f")$excused" test ! -s "$f"
}

# no_denial FILE: the check that this boot has no denial (FILE: ausearch's
# output), with three records excused, the image's own at every boot:
# ultramarine-dgpu-detect.service runs udevadm under NoNewPrivileges, so it
# can't enter udev_t, and as init_t may not talk to udevd.
no_denial() {
    local init='system_u:system_r:init_t:s0' udev='system_u:system_r:udev_t:s0-s0:c0\.c1023' own other
    own="denied  \\{ nnp_transition \\} for .* comm=\"\\(udevadm\\)\" scontext=$init tcontext=$udev tclass=process2 "
    own+="|op=security_bounded_transition seresult=denied oldcontext=$init newcontext=$udev"
    own+="|denied  \\{ connectto \\} for .* comm=\"udevadm\" path=\"/run/udev/io\.systemd\.Udev\" scontext=$init tcontext=$udev "
    other=$(grep -E '^type=(AVC|USER_AVC|SELINUX_ERR) ' "$1" | grep -vE "$own" | tr '\n' ' ' || true)
    [[ -n $other ]] || grep -qE '^type=|<no matches>' "$1" || other="no answer from ausearch: $(tr '\n' ' ' <"$1")"
    check "no AVC, USER_AVC or SELINUX_ERR this boot but ultramarine-dgpu-detect.service's own${other:+: ${other:0:300}}" test -z "$other"
}

# booted NAME: a later boot's checks (facts in WORK_DIR/NAME-facts.txt).
booted() {
    local n=$1 cur
    ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/$n-state.txt" 2>&1 || true
    on root 'systemctl --failed --no-legend --plain' >"$W/$n-failed.txt" 2>&1 || true
    on root 'efibootmgr -v | grep -Ev "^ +(dp|data):"; findmnt -R /; cat /etc/crypttab /proc/cmdline' >"$W/$n-facts.txt" 2>&1 || true
    check "the boot finished: $(cat "$W/$n-state.txt")" grep -qxE 'running|degraded' "$W/$n-state.txt"
    no_failed_unit "$W/$n-failed.txt"
    check "SELinux is enforcing" test "$(on root getenforce)" = Enforcing
    check "/ is on /dev/mapper/luks-$uuid" on root "findmnt -no SOURCE / | grep -qE '^/dev/mapper/luks-$uuid\\['"
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, \\EFI\\fedora\\shimx64.efi" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qi 'EFI.fedora.shimx64.efi'"
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    if [[ -n $GUEST ]]; then
        echo "== ultramarine: the guest's disk alone, the passphrase typed"
        vm ultramarine
    else
        echo "== ultramarine: the disk and $BIG, from NVRAM, the passphrase typed"
        vm ultramarine drive
    fi
    typer ultramarine 30 45 60 80 100 130 160 200 240
    if [[ -n $GUEST ]]; then shots ultramarine 20 40 70 120 250 400; else shots ultramarine 20 40 70; fi
    if wait_ssh root 600; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/state.txt" 2>&1 || true
        on root 'systemctl --failed --no-legend --plain' >"$W/failed.txt" 2>&1 || true
        on root 'cat /etc/os-release; hostname; efibootmgr -v | grep -Ev "^ +(dp|data):"; getenforce; findmnt -R /;
                 lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE,MOUNTPOINTS; swapon --show; cat /etc/fstab /etc/crypttab;
                 cryptsetup luksDump /dev/'"$TDEV$PS"'3 | grep -E "^(Version|Flags)|PBKDF|sector"; ls -la /boot /boot/loader/entries;
                 cat /boot/loader/entries/*.conf; find /boot/efi -type f | sort; cat /proc/cmdline /etc/kernel/cmdline;
                 grep -E "^GRUB_" /etc/default/grub; btrfs subvolume list /; systemctl get-default; firewall-cmd --list-all;
                 id tester; getent passwd tester; mokutil --sb-state; ls -la /root; readlink /etc/systemd/system/display-manager.service;
                 grep -m 1 "^vendor_id" /proc/cpuinfo; journalctl -b -u mcelog.service --no-pager | tail -n 5' >"$W/ultramarine-facts.txt" 2>&1 || true
        on root 'ausearch --input-logs -m AVC,USER_AVC,SELINUX_ERR -ts boot 2>&1' >"$W/ultramarine-avc.txt" || true
        check "the boot finished: $(cat "$W/state.txt")" grep -qxE 'running|degraded' "$W/state.txt"
        no_failed_unit "$W/failed.txt"
        check "os-release says Ultramarine 45" sh -c "grep -qx 'ID=ultramarine' '$W/ultramarine-facts.txt' && grep -qx 'VERSION_ID=45' '$W/ultramarine-facts.txt'"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "getenforce: Enforcing" test "$(on root getenforce)" = Enforcing
        no_denial "$W/ultramarine-avc.txt"
        check "GPT: p1 the ESP, 600 MiB, \"EFI System Partition\", vfat at /boot/efi; p2 ext4 2 GiB at /boot; p3 LUKS2; three partitions, the first at 1 MiB" \
            on root "d=/dev/$TDEV n=$TDEV$PS; "'test "$(lsblk -dno PTTYPE $d)" = gpt && test "$(lsblk -nro TYPE $d | grep -c part)" = 3 &&
                     test "$(findmnt -nro SOURCE /boot/efi)" = /dev/${n}1 && test "$(lsblk -dno FSTYPE /dev/${n}1)" = vfat &&
                     test "$(lsblk -bdno SIZE /dev/${n}1)" = 629145600 && test "$(lsblk -dno PARTLABEL /dev/${n}1)" = "EFI System Partition" &&
                     test "$(lsblk -dno PARTTYPE /dev/${n}1)" = c12a7328-f81f-11d2-ba4b-00a0c93ec93b &&
                     test "$(cat /sys/class/block/${n}1/start)" = 2048 &&
                     test "$(findmnt -nro SOURCE /boot)" = /dev/${n}2 && test "$(lsblk -dno FSTYPE /dev/${n}2)" = ext4 &&
                     test "$(lsblk -bdno SIZE /dev/${n}2)" = 2147483648 && test -z "$(lsblk -dno PARTLABEL /dev/${n}2)" &&
                     test "$(lsblk -dno FSTYPE /dev/${n}3)" = crypto_LUKS && test -z "$(lsblk -dno PARTLABEL /dev/${n}3)" &&
                     test $(( ($(cat /sys/class/block/${n}3/start) + $(cat /sys/class/block/${n}3/size)) % 2048 )) = 0'
        check "/ and /home: the btrfs subvolumes root and home (label ultramarine, compress=zstd:1) on /dev/mapper/luks-<UUID>, LUKS2 with allow-discards" \
            on root "p=/dev/$TDEV${PS}3; "'for m in /:root /home:home; do
                         test "$(findmnt -no FSTYPE ${m%%:*})" = btrfs || exit 1
                         o=$(findmnt -no OPTIONS ${m%%:*} | tr , "\n"); grep -qx "subvol=/${m#*:}" <<<"$o" && grep -qx "compress=zstd:1" <<<"$o" || exit 1
                         findmnt -no SOURCE ${m%%:*} | grep -qE "^/dev/mapper/luks-[0-9a-f-]{36}\[" || exit 1
                     done
                     map=$(findmnt -no SOURCE / | sed "s/\[.*//"); test "$(blkid -s LABEL -o value "$map")" = ultramarine &&
                     test "${map#/dev/mapper/luks-}" = "$(cryptsetup luksUUID $p)" &&
                     d=$(cryptsetup luksDump $p) && grep -qE "^Version:\s+2$" <<<"$d" && grep -qE "^Flags:\s+allow-discards" <<<"$d" &&
                     grep -qE "cipher:\s+aes-xts-plain64" <<<"$d" && grep -qE "PBKDF:\s+argon2id" <<<"$d" &&
                     test "$(btrfs subvolume list / | awk "{ print \$NF }" | sort | paste -sd " " -)" = "home root"'
        check "the only swap is zram" on root 'test -n "$(swapon --show=NAME --noheadings)" && ! swapon --show=NAME --noheadings | grep -qv "^/dev/zram"'
        check "fstab: the installer's four lines (libmount's, one space apart), no /var/tmp tmpfs" \
            on root 'test "$(grep -cvE "^(#|$)" /etc/fstab)" = 4 &&
                     grep -qE "^UUID=[0-9a-f-]{36} / btrfs subvol=root,compress=zstd:1,x-systemd.device-timeout=0 0 0$" /etc/fstab &&
                     grep -qE "^UUID=[0-9a-f-]{36} /boot ext4 defaults 1 2$" /etc/fstab &&
                     grep -qE "^UUID=[0-9A-F]{4}-[0-9A-F]{4} /boot/efi vfat umask=0077,shortname=winnt 0 2$" /etc/fstab &&
                     grep -qE "^UUID=[0-9a-f-]{36} /home btrfs subvol=home,compress=zstd:1,x-systemd.device-timeout=0 0 0$" /etc/fstab &&
                     ! grep -q /var/tmp /etc/fstab'
        check "crypttab: luks-<UUID> UUID=<UUID> none discard,x-initrd.attach, mode 600; no /crypto_keyfile.bin" \
            on root 'test "$(grep -cv "^#" /etc/crypttab)" = 1 && grep -qE "^luks-([0-9a-f-]{36}) UUID=\1 none discard,x-initrd.attach$" /etc/crypttab &&
                     test "$(stat -c %a /etc/crypttab)" = 600 && test ! -e /crypto_keyfile.bin'
        check "GRUB: /etc/default/grub's command line rd.luks.uuid=luks-<UUID> rhgb quiet; /etc/kernel/cmdline and every BLS entry's options root=UUID=<btrfs> ro rootflags=subvol=root ..." \
            on root "p=/dev/$TDEV${PS}3; "'u=$(cryptsetup luksUUID $p) b=$(findmnt -no UUID /); w="root=UUID=$b ro rootflags=subvol=root rd.luks.uuid=luks-$u rhgb quiet";
                     grep -qx "GRUB_CMDLINE_LINUX=\"rd.luks.uuid=luks-$u rhgb quiet\"" /etc/default/grub && grep -qx "GRUB_ENABLE_BLSCFG=true" /etc/default/grub &&
                     c=$(cat /etc/kernel/cmdline) && [[ $c == "$w" || $c == "$w " ]] &&
                     for e in /boot/loader/entries/*.conf; do o=$(sed -n "s/^options //p" $e); [[ $o == "$w" || $o == "$w " ]] || exit 1; done'
        check "BLS entries: the kernel's and the rescue image's, both under this machine-id; grubenv menu_auto_hide=1" \
            on root 'm=$(cat /etc/machine-id); test -f /boot/loader/entries/$m-$(uname -r).conf && test -f /boot/loader/entries/$m-0-rescue.conf &&
                     grub2-editenv list | grep -qx menu_auto_hide=1'
        check "the ESP: EFI/fedora's shim, GRUB and grub.cfg stub, EFI/BOOT/BOOTX64.EFI" \
            on root 'for f in fedora/shimx64.efi fedora/grubx64.efi fedora/grub.cfg BOOT/BOOTX64.EFI; do test -s /boot/efi/EFI/$f || exit 1; done;
                     grep -q "^configfile \$prefix/grub.cfg$" /boot/efi/EFI/fedora/grub.cfg'
        check "the running initramfs has dracut's systemd and crypt modules, and the volume's crypttab line" \
            on root 'i=/boot/initramfs-$(uname -r).img; m=$(lsinitrd -m $i); for x in systemd crypt; do grep -qx $x <<<"$m" || exit 1; done;
                     lsinitrd -f etc/crypttab $i | grep -q "^luks-"'
        cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
        check "the firmware booted Boot$cur, Ultramarine, \\EFI\\fedora\\shimx64.efi" \
            sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/ultramarine-facts.txt' | grep 'Ultramarine' | grep -qi 'EFI.fedora.shimx64.efi'"
        # Ultramarine 45's KDE has Plasma Login Manager (plasma-login-manager),
        # not SDDM: the image's display-manager.service is plasmalogin's.
        check "graphical.target, Plasma Login Manager the display manager and running; Taidan's markers gone and its trigger disabled" \
            on root 'test "$(systemctl get-default)" = graphical.target &&
                     test "$(readlink /etc/systemd/system/display-manager.service)" = /usr/lib/systemd/system/plasmalogin.service &&
                     systemctl is-active -q plasmalogin.service &&
                     test ! -e /.unconfigured && test ! -e /var/.unconfigured &&
                     ! systemctl is-enabled -q taidan-initial-setup-reconfiguration.service'
        check "tester in wheel with /usr/bin/zsh, /root/tester-password 600; root's password locked" \
            on root 'id -nG tester | tr " " "\n" | grep -qx wheel && test "$(getent passwd tester | cut -d: -f7)" = /usr/bin/zsh &&
                     test "$(stat -c %a /root/tester-password)" = 600 && getent shadow root | cut -d: -f2 | grep -q "^!"'
        check "sshd, avahi-daemon and firewalld running; firewalld lets ssh and mdns in" \
            on root 'systemctl is-active -q sshd.service avahi-daemon.service firewalld.service &&
                     s=" $(firewall-cmd --list-services) "; [[ $s == *" ssh "* && $s == *" mdns "* ]]'
        check "the SELinux labels of root's keys, the host key, crypttab, fstab and tester's home are the policy's (restorecon-ultramarine.txt)" \
            labels ultramarine /root/.ssh /root/tester-password /etc/ssh /etc/crypttab /etc/fstab /etc/hostname /home/tester
        check "the passphrase is in no file of /etc, /root, /boot, /var/log, /home or /var/tmp" no_leak /etc /root /boot /var/log /home /var/tmp
        if [[ -n $GUEST ]]; then
            echo "== $GUEST: the guest's setup (guest-setup.log)"
            if ((${#fails[@]} == 0)); then
                set +e
                ON_TIMEOUT=1800 on root 'bash -s' <"$ULTRAMARINE_GUEST_SETUP" >"$W/guest-setup.log" 2>&1
                rc=$?
                set -e
                check "the guest's setup ran (exit $rc)" test "$rc" = 0
                check "the passphrase is not in guest-setup.log" sh -c "! grep -qaF -f '$PASS' '$W/guest-setup.log'"
            else
                echo "  (skipped: this boot's checks failed)"
            fi
        else
            echo "== ultramarine: BackShot1's bs1-adopt, twice"
            # By design, not after a failed check: the run stops after this boot.
            if ((${#fails[@]} == 0)); then adopt ultramarine; else echo "  (skipped: this boot's checks failed)"; fi
            on root "! mountpoint -q $B || umount $B" || true
        fi
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        echo "  FAIL  the installed disk never answered on SSH (screen-ultramarine-*.png, typer-ultramarine.log)"
        [[ -z $GUEST ]] || firmware_boots ultramarine
        fails+=(ultramarine-boot)
    fi
    vm_kill
fi
if [[ -n $GUEST ]]; then
    if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
    echo INSTALLED
    exit 0
fi

if ((${#fails[@]} == 0)); then
    echo "== ultramarine-drive: the disk and $BIG, nothing typed"
    t0=$SECONDS
    vm ultramarine-drive drive
    shots ultramarine-drive 20 35 50 80 120
    if wait_ssh root 400; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, nothing typed"
        booted ultramarine-drive
        on root "$MOUNT_BIG && bash $BS1/bs1-verify --unlock" >"$W/unlock-drive.txt" 2>&1 || true
        cat "$W/unlock-drive.txt"
        check "bs1-verify --unlock: UNLOCK=drive, luks-<UUID> drive" sh -c "grep -qx UNLOCK=drive '$W/unlock-drive.txt' && grep -qx '  luks-$uuid drive' '$W/unlock-drive.txt'"
        on root "umount $B" || true
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the disk never answered on SSH with $BIG and nothing typed (screen-ultramarine-drive-*.png)"
        fails+=(ultramarine-drive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)); then
    echo "== ultramarine-nodrive: the disk alone, the passphrase typed after the 30 s keyfile-timeout"
    t0=$SECONDS
    vm ultramarine-nodrive
    typer ultramarine-nodrive 60 75 90 110 140 170 210 250 290
    shots ultramarine-nodrive 20 45 70 100 140
    if wait_ssh root 600; then
        typer_stop
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed"
        booted ultramarine-nodrive
        on root 'mkdir -p -m 700 /run/bs1-check' || true
        timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/ || true
        on root 'bash /run/bs1-check/bs1-verify --unlock' >"$W/unlock-nodrive.txt" 2>&1 || true
        cat "$W/unlock-nodrive.txt"
        check "bs1-verify --unlock: typed, not the drive (UNLOCK=attended, luks-<UUID> typed)" \
            sh -c "grep -qx UNLOCK=attended '$W/unlock-nodrive.txt' && grep -qx '  luks-$uuid typed' '$W/unlock-nodrive.txt'"
        check "the passphrase is in no file of /etc, /root, /var/log or /boot" no_leak /etc /root /var/log /boot
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        echo "  FAIL  the disk alone never answered on SSH with the passphrase typed (screen-ultramarine-nodrive-*.png, typer-ultramarine-nodrive.log)"
        fails+=(ultramarine-nodrive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
