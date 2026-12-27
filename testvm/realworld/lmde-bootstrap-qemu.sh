#!/usr/bin/env bash
# Rehearse lmde-bootstrap.sh end to end in QEMU: the rescue stick installs
# LMDE 7 Cinnamon onto a blank NVMe disk the way its live-installer does
# "Automated Installation" with "Use LVM" and "Encrypt", from the ISO on a
# fake mybig512, then that disk boots shim by the NVRAM entry grub-install
# made, its passphrase typed on the keyboard (initramfs-tools' cryptroot asks
# behind Plymouth; /boot isn't encrypted, so GRUB asks nothing); then
# BackShot1's bs1-adopt, whose family D (bs1-luks: cryptroot, BackShot1's
# keyscript) makes it unlock from that drive.  On an x86 KVM host; the
# bootstrap downloads openssh-server's debs once (the ISO has none) through
# QEMU's user network, unless they are beside the ISO already (ISO's name with
# .debs for .iso, with its SHA256SUMS: staged with it):
#
#   lmde-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO lmde-7-cinnamon-64bit.iso (its sha256 is checked by
# lmde-bootstrap.sh).  Everything is written in WORK_DIR: the stick's copy
# (with a fresh key added by stick/add-ssh-key.sh), a 40 GiB NVMe disk
# (serial BKOLMDETEST), a fake mybig512 (USB, GPT, one 12 GiB XFS partition
# labelled mybig512, as the A100's), OVMF's variables, keys, console logs,
# screendumps.  The drive is staged over SSH as mybig512 is: the ISO and the
# script in backshot1/lmde/, the keys in backshot1/keys/ with a fresh
# disk-passphrase (24 lower-case letters and digits, which QEMU's sendkey
# names as themselves; no final newline, as BackShot1 keeps it).  The
# firmware is OVMF's Secure Boot build with an empty store, so Secure Boot is
# off but supported, as on the testbeds.  8 GiB of RAM, so the installed
# swap volume is about 8 GB.  Four boots:
#
#   rescue        the stick, the blank disk and the drive: lmde-bootstrap.sh;
#                 the swap off, the volume group and the LUKS mapping closed
#                 after it, nothing of its mounts left (/run/bko-lmde,
#                 the target, the ISO's loops, also in other processes' mount
#                 namespaces), the stick's own swap (zram0) back as it was;
#                 live-tools' update-initramfs gone after the purge, although
#                 the chroot's command line said boot=live; an NVRAM entry
#                 for \EFI\debian\shimx64.efi
#   lmde          the disk and the drive, from NVRAM, the passphrase typed,
#                 until root's SSH answers with the fixed host key; then the
#                 boot finished with no failed unit, the firmware booted
#                 \EFI\debian\shimx64.efi, and live-installer's layout: p1
#                 the ESP at sector 4096, p2 ext4 /boot at 591872, p3 LUKS2
#                 (aes-xts-plain64, 512-bit key, argon2id, one key slot) at
#                 2593750, holding the volume group lvmlmde with / (ext4) and
#                 the swap, each partition's GPT name "primary"; the swap in
#                 use, the size of the RAM; fstab, crypttab and grub.d's
#                 61_live-installer.cfg to the byte; cryptdevice=, root= and
#                 resume= on the command line; the initramfs modules and
#                 sysfs.d; the installer's own initramfs names lvmlmde in
#                 cryptroot/crypttab, with cryptsetup and lvm and nothing of
#                 live-boot's; update-initramfs not diverted; EFI/debian's
#                 shim, GRUB and grub.cfg; "LMDE 7 Gigi" entries; no live
#                 package, no grub-pc, openssh-server, dpkg --audit clean;
#                 the user tester, root locked, LightDM, the keyboard, the
#                 locale, the time zone, /etc/hosts; the build's files gone.
#                 Then BackShot1's scripts staged on the drive as `backshot1
#                 stage` does (bs1.conf: lmdetest, BKOLMDETEST, mybig512);
#                 bs1-adopt (sshd -T lets root in by key; the record family
#                 D, initramfs-tools, lvmlmde:<UUID>:D, the key on mybig512's
#                 XFS; crypttab's line the installer's with BackShot1's
#                 keyscript added to its options, the installer's file kept
#                 for --luks-off; the keyscript and the hook; the remade
#                 initrd has them); bs1-adopt again (nothing changed or
#                 remade); the passphrase in neither log
#   lmde-drive    the disk and the drive, nothing typed: it answers, and
#                 bs1-verify --unlock says UNLOCK=drive
#   lmde-nodrive  the disk alone: the passphrase typed after the keyscript's
#                 30 s wait, bs1-verify --unlock (from a copy in /run) says
#                 it was typed; the passphrase in no file of /etc, /root,
#                 /var/log or /boot
#
# The drive and nodrive boots check again that the boot finished with no
# failed unit, / on /dev/mapper/lvmlmde-root, and the firmware booted
# \EFI\debian\shimx64.efi.  Keys typed after the volume opened land in
# LightDM's greeter (a failed login, logged without the text).
#
# The caller runs it under a reservation (docs/design/lmde.md): it cannot
# tell.  DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR
# instead: a cool disk, where a small host's RAM disk can't hold the
# install.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it isn't
# ../../stick's.  PORT defaults to 3059, which no other bootstrap rehearsal
# uses; vm() stops if it is taken.
#
# LMDE_GUEST=NAME, for testvm/make-lmde.sh (a rehearsal never sets it),
# installs the test guest NAME: the rescue boot as above, its checks made,
# with the host name NAME, a virtio disk (vda, the farm's bus; the same size
# and serial) and OVMF without Secure Boot (vm-run --no-secure-boot's
# firmware, on the same variable store); then the lmde boot alone (the disk
# only, from NVRAM, the passphrase typed), its checks made, and, in
# bs1-adopt's place, the script LMDE_GUEST_SETUP=FILE run as root on it
# (bash -s, its output in WORK_DIR/guest-setup.log), which makes the later
# boots ask for the passphrase on the serial console.  No drive or nodrive
# boot.  Prints INSTALLED in PASS's place; WORK_DIR/keys (id_ed25519,
# disk-passphrase), WORK_DIR/vars.fd and DISK_DIR/internal.qcow2 are then the
# guest's.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: lmde-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-3059}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOLMDETEST HOST=lmdetest
GUEST=${LMDE_GUEST:-}           # a guest's install (above)
TDEV=nvme0n1 TP=nvme0n1p SIZE=40G   # the target disk, its partitions' names without the number
if [[ -n $GUEST ]]; then
    [[ -n ${LMDE_GUEST_SETUP:-} && -s $LMDE_GUEST_SETUP ]] ||
        { echo "lmde-bootstrap-qemu: LMDE_GUEST needs LMDE_GUEST_SETUP, the guest's setup script" >&2; exit 2; }
    HOST=$GUEST TDEV=vda TP=vda
fi
MAP=lvmlmde                     # the LUKS mapping, and the volume group in it
ROOTDEV=/dev/mapper/lvmlmde-root
BIG=mybig512                   # bs1.conf's BACKUP_LABEL, as the A100's was
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/lmde
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "lmde-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi hold xcheck zimaos"
# The record's fields as the rehearsal prints them (REC_FIELDS, run on the
# guest after sourcing /etc/backshot1/luks-unlock), and what bs1-adopt must
# have written for UUID (want_record): family D, initramfs-tools, the key on
# the drive's XFS.
REC_FIELDS='echo "family=$family generator=$generator volumes=$volumes label=$label path=$path fstype=$fstype"'
want_record() { echo "family=D generator=initramfs-tools volumes=$MAP:$1:D label=$BIG path=/backshot1/keys/disk-passphrase fstype=xfs"; }
# want_crypttab UUID: crypttab's line after bs1-adopt: the installer's
# options with BackShot1's keyscript added, tab-separated as bs1-luks's
# lk_tab_edit writes it.
want_crypttab() { printf '%s\tUUID=%s\tnone\tluks,discard,tries=3,keyscript=/usr/local/lib/backshot1/unlock-key\n' "$MAP" "$1"; }

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
DEBS=${ISO%.iso}.debs
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C lmde-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@lmde-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'lmde-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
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
      -o HostKeyAlias=lmde-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=lmde-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).  --foreground: ssh may
# read a terminal on stdin.
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
OFF=
vm() {      # vm NAME [rescue|drive]: starts QEMU in the background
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
    fi
    case ${2:-} in
    rescue) d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1" "${big[@]}") ;;
    drive) d+=("${big[@]}") ;;
    esac
    # The monitor, for the keyboard (type-luks-passphrase.py), and QMP, for
    # screendumps.
    rm -f "$W/monitor-$1.sock" "$W/qmp-$1.sock"
    # The port free, so another session's VM on this host is never reached
    # (SO_REUSEADDR: the last boot's TIME_WAIT sockets are no conflict).
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$PORT" 2>/dev/null ||
        die "127.0.0.1:$PORT is taken (another session's VM?): give another PORT"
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
vm_off() {      # vm_off USER CMD: CMD powers it off; then waits, and kills only this QEMU (OFF: whether it went off by itself)
    ON_TIMEOUT=60 on "$1" "$2" >/dev/null 2>&1 || true
    for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
    OFF=yes
    ! kill -0 "$qemu_pid" 2>/dev/null || OFF=no
    vm_kill
}
# vm_kill: this QEMU surely gone (TERM, then KILL) and reaped, its typer and
# screendumps stopped; only then is qemu_pid cleared (a boot that never
# answers must not leave QEMU holding the port and the disks' locks).
vm_kill() {
    typer_stop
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
# shots NAME SECONDS...: one after each (in the background).  LMDE's kernel
# and Plymouth say nothing on the serial port.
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
# shots_stop ends them (vm_kill does); they write nothing to our stdout or
# stderr, so a caller reading those through a pipe never waits on them.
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
trap 'vm_kill' EXIT

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
# The stick's own swap (zram0) and its priority (a negative one is the
# kernel's own count, given anew on swapon): lmde-bootstrap.sh turns it off
# while it installs and back on after.
swaps() { on backotter 'tail -n +2 /proc/swaps | awk "{ print \$1, (\$5 < 0 ? \"auto\" : \$5) }"'; }
swaps_back() { test "$(swaps 2>&1)" = "$(cat "$W/swaps-before.txt")"; }
swaps >"$W/swaps-before.txt" 2>&1 || true
# foreign_swaps: of a /proc/swaps on stdin, every swap but a zram, whatever
# its path (run 1's was /dm-2, not /dev/dm-2); no_foreign_swap: the stick has
# none, and /proc/swaps was read.
foreign_swaps() { awk 'NR > 1 && $1 !~ /^\/dev\/zram[0-9]+$/ { print $1 }'; }
no_foreign_swap() {
    local s f
    s=$(on backotter 'cat /proc/swaps') && [[ $s == Filename* ]] || return 1
    f=$(foreign_swaps <<<"$s")
    [[ -z $f ]] || { echo "  still on: $f"; return 1; }
}
# The drive staged as mybig512 is (backshot1/README.md): the script and the
# ISO (and its .debs, if they are beside it here) in backshot1/lmde/, the
# keys in backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/lmde-bootstrap.sh" "$P/lmde-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
if [[ -s $DEBS/SHA256SUMS ]]; then
    for f in "$DEBS"/SHA256SUMS "$DEBS"/*.deb; do put "$f" "$P/$(basename "$DEBS")/$(basename "$f")" 644; done
    echo "  staged $(basename "$DEBS") too: the bootstrap downloads nothing"
fi
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/lmde-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  lmde-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^copy took|^swap: |^zram-reset: |^kernel: |^live packages to purge: |update-initramfs' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
SWAP_MB=$(sed -n 's/^swap: \([0-9][0-9]*\) MB.*/\1/p' "$W/bootstrap.log" | head -n 1)
check "lmde-bootstrap.sh ran to the end" grep -qx BKO-LMDE-INSTALL-OK "$W/bootstrap.log"
check "it printed the swap's size (${SWAP_MB:-none} MB)" test -n "$SWAP_MB"
check "live-tools' update-initramfs was gone after the purge, and the initrd made last names $MAP" \
    sh -c "grep -q 'is initramfs-tools. own again' '$W/bootstrap.log' && grep -qE '^    initramfs: ${MAP}[[:space:]]' '$W/bootstrap.log'"
check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|/dev/mapper/$MAP'"
check "the installed system's swap is off: no swap on the stick but its own zram" no_foreign_swap
check "no LUKS mapping and no logical volume is left" on backotter "! ls /dev/mapper | grep -q '^$MAP'"
check "the stick's own swap is back as it was: $(tr '\n' ' ' <"$W/swaps-before.txt")" swaps_back
check "nothing of the bootstrap's /run/bko-lmde is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-lmde' && ! test -e /run/bko-lmde"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-lmde /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-lmde|filesystem.squashfs\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "grub-install made an NVRAM entry \"debian\" for \\EFI\\debian\\shimx64.efi" \
    sh -c "grep -iE '^Boot[0-9A-F]{4}\\*? debian[[:space:]]' '$W/efibootmgr-rescue.txt' | grep -qi 'EFI.debian.shimx64.efi'"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/systemd/sleep.conf.d/* /root/.ssh/authorized_keys 2>&1'
LUKS_FILES='sha256sum /etc/crypttab /etc/initramfs-tools/hooks/backshot1 /boot/initrd.img-* /etc/backshot1/luks-unlock /etc/backshot1/orig/* /usr/local/lib/backshot1/* 2>&1'
uuid=
# adopt NAME: BackShot1 staged on the drive, as `backshot1 stage` does on
# mybig512 (the keys are there already, from the rescue boot), then
# bs1-adopt twice.
adopt() {
    local n=$1 names=() rc x f0=${#fails[@]}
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
    check "the record: $(want_record "$uuid")" grep -qxF "$(want_record "$uuid")" "$W/luks-record.txt"
    on root 'cat /etc/crypttab' >"$W/crypttab.adopted" 2>&1 || true
    check "crypttab: $MAP's line, its only one, the installer's with BackShot1's keyscript added to its options" \
        sh -c 'test "$(grep -cv "^#" "$1")" = 1 && grep -qxF "$2" "$1"' sh "$W/crypttab.adopted" "$(want_crypttab "$uuid")"
    check "the installer's crypttab kept for --luks-off" on root "cmp -s /etc/backshot1/orig/%etc%crypttab -" <"$W/crypttab.installed"
    check "the keyscript is the drive's bs1-unlock-key; the initramfs-tools hook backshot1 adds the drive's modules (xfs)" \
        on root "test -x /usr/local/lib/backshot1/unlock-key && cmp -s /usr/local/lib/backshot1/unlock-key $BS1/bs1-unlock-key &&
                 test -x /etc/initramfs-tools/hooks/backshot1 && grep -q 'manual_add_modules' /etc/initramfs-tools/hooks/backshot1 &&
                 grep -qw xfs /etc/initramfs-tools/hooks/backshot1"
    on root 'lsinitramfs "/boot/initrd.img-$(uname -r)" | sed "s|^\./||"' >"$W/initrd-list.txt" 2>&1 || true
    check "the remade initrd has the keyscript, the record and xfs" \
        sh -c "grep -qx usr/local/lib/backshot1/unlock-key '$W/initrd-list.txt' && grep -qx etc/backshot1/luks-unlock '$W/initrd-list.txt' &&
               grep -qE '/xfs\\.ko(\\.[a-z]+)?\$' '$W/initrd-list.txt'"
    on root 'd=$(mktemp -d /tmp/bko-initrd.XXXXXX) && unmkinitramfs "/boot/initrd.img-$(uname -r)" "$d" &&
             find "$d" -path "*/cryptroot/crypttab" -exec cat {} +; rc=$?; rm -rf "$d"; exit $rc' >"$W/initrd-crypttab.txt" 2>&1 || true
    check "the initrd's cryptroot/crypttab gives $MAP BackShot1's keyscript" \
        grep -qE "^${MAP}[[:space:]].*keyscript=/usr/local/lib/backshot1/unlock-key" "$W/initrd-crypttab.txt"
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

# booted NAME: a boot's checks (facts in WORK_DIR/NAME-facts.txt).
booted() {
    local n=$1 cur
    ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/$n-state.txt" 2>&1 || true
    on root 'systemctl --failed --no-legend --plain' >"$W/$n-failed.txt" 2>&1 || true
    on root 'efibootmgr -v | grep -Ev "^ +(dp|data):"; findmnt -R /; swapon --show; cat /etc/crypttab /proc/cmdline' >"$W/$n-facts.txt" 2>&1 || true
    check "the boot finished: $(cat "$W/$n-state.txt")" grep -qxE 'running|degraded' "$W/$n-state.txt"
    check "no unit failed: $(tr '\n' ' ' <"$W/$n-failed.txt")" test ! -s "$W/$n-failed.txt"
    check "/ is on $ROOTDEV" on root "test \"\$(findmnt -no SOURCE /)\" = $ROOTDEV"
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, \\EFI\\debian\\shimx64.efi" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qi 'EFI.debian.shimx64.efi'"
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    if [[ -n $GUEST ]]; then
        echo "== lmde: the guest's disk alone, from NVRAM, the passphrase typed"
        vm lmde
    else
        echo "== lmde: the disk and $BIG, from NVRAM, the passphrase typed"
        vm lmde drive
    fi
    typer lmde 30 45 60 80 100 130 160 200 240
    shots lmde 30 60 90 120 180
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        uuid=$(on root "cryptsetup luksUUID /dev/${TP}3" || true)
        booted lmde
        on root "TP=$TP; "'cat /usr/lib/os-release; hostname; systemctl get-default; systemctl is-enabled ssh.socket ssh.service avahi-daemon.service lightdm.service;
                 lsblk -o NAME,START,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE; cat /etc/fstab /etc/crypttab; ls -la /boot /etc/default/grub.d;
                 cryptsetup luksDump "/dev/${TP}3" | grep -E "^(Version|UUID):|^\s+(cipher|PBKDF|Hash|Key|sector):|^\s+[0-9]+: luks2";
                 pvs; vgs --units m; lvs --units m; find /boot/efi -type f | sort; grep -h "^GRUB_" /etc/default/grub /etc/default/grub.d/*.cfg;
                 grep -E "^\s*(menuentry|submenu|linux) " /boot/grub/grub.cfg; grep -vE "^\s*(#|$)" /etc/initramfs-tools/modules;
                 cat /etc/sysfs.d/local.conf /sys/power/disk /sys/power/resume /etc/hosts /etc/default/locale /etc/timezone /etc/default/keyboard; ls -l /etc/resolv.conf /etc/mtab;
                 dpkg-query -W "grub*" "shim*" "openssh*" "live-*"; mokutil --sb-state; id tester; passwd -S root' >"$W/lmde-facts-2.txt" 2>&1 || true
        cat "$W/lmde-facts-2.txt" >>"$W/lmde-facts.txt"
        check "os-release says LMDE 7" sh -c "grep -qx 'PRETTY_NAME=\"LMDE 7 (gigi)\"' '$W/lmde-facts.txt' && grep -qx 'ID=linuxmint' '$W/lmde-facts.txt' && grep -qx 'VERSION_ID=\"7\"' '$W/lmde-facts.txt'"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "sshd (its socket or service) and avahi are enabled" \
            on root '{ systemctl is-enabled -q ssh.socket || systemctl is-enabled -q ssh.service; } && systemctl is-enabled -q avahi-daemon.service'
        check "the ESP: p1, vfat, GPT name \"primary\", the ESP type, 286 MiB at sector 4096, at /boot/efi" \
            on root "TP=$TP; "'d=/dev/${TP}1; test "$(findmnt -no SOURCE /boot/efi)" = $d && test "$(findmnt -no FSTYPE /boot/efi)" = vfat &&
                     test "$(cat /sys/class/block/${TP}1/start)" = 4096 && test "$(cat /sys/class/block/${TP}1/size)" = 585728 &&
                     test "$(lsblk -dno PARTLABEL $d)" = primary && test "$(lsblk -dno PARTTYPE $d)" = c12a7328-f81f-11d2-ba4b-00a0c93ec93b'
        check "/boot: p2, ext4, 977 MiB at sector 591872, GPT name \"primary\"" \
            on root "TP=$TP; "'d=/dev/${TP}2; test "$(findmnt -no SOURCE /boot)" = $d && test "$(findmnt -no FSTYPE /boot)" = ext4 &&
                     test "$(cat /sys/class/block/${TP}2/start)" = 591872 && test "$(cat /sys/class/block/${TP}2/size)" = 2000896 &&
                     test "$(lsblk -dno PARTLABEL $d)" = primary'
        check "p3: LUKS2 at sector 2593750 (parted's, not aligned), GPT name \"primary\": aes-xts-plain64, 512-bit key, argon2id, one key slot" \
            on root "d=/dev/${TP}3; test \"\$(cat /sys/class/block/${TP}3/start)\" = 2593750 &&
                     test \"\$(lsblk -dno PARTLABEL \$d)\" = primary && test \"\$(lsblk -dno FSTYPE \$d)\" = crypto_LUKS &&
                     x=\$(cryptsetup luksDump \$d) && grep -qE '^Version:\s+2\$' <<<\"\$x\" && grep -qE '^\s+cipher:\s+aes-xts-plain64\$' <<<\"\$x\" &&
                     grep -qE '^\s+Key:\s+512 bits\$' <<<\"\$x\" && grep -qE '^\s+PBKDF:\s+argon2id\$' <<<\"\$x\" &&
                     test \"\$(grep -cE '^\s+[0-9]+: luks2\$' <<<\"\$x\")\" = 1 && test \"\$(cryptsetup luksUUID \$d)\" = '$uuid'"
        check "in it the volume group lvmlmde, its one PV /dev/mapper/$MAP, its volumes root (ext4, /) and swap" \
            on root "test \"\$(pvs --noheadings -o pv_name,vg_name | xargs)\" = '/dev/mapper/$MAP lvmlmde' &&
                     test \"\$(lvs --noheadings -o lv_name lvmlmde | xargs)\" = 'root swap' && test \"\$(findmnt -no FSTYPE /)\" = ext4"
        check "the swap volume is in use, the only swap, $SWAP_MB MB (the rescue's RAM, rounded up to a 4 MiB extent)" \
            on root "test \"\$(swapon --show=NAME --noheadings --raw | xargs readlink -f)\" = \"\$(readlink -f /dev/mapper/lvmlmde-swap)\" &&
                     test \"\$(blockdev --getsize64 /dev/mapper/lvmlmde-swap)\" = $(( (SWAP_MB + 3) / 4 * 4 * 1048576 ))"
        echo "  note: the volume group: $(on root 'vgs --noheadings --units m -o vg_size,vg_free lvmlmde' | xargs || true) (size, free; about 1024m free is expected: docs/design/lmde.md)"
        check "fstab to the byte as write_fstab writes it (the UUIDs of root, swap, p2 and p1)" \
            on root "TP=$TP; "'u() { blkid -s UUID -o value "$1"; }
                     test "$(cat /etc/fstab)" = "$(printf "#### Static Filesystem Table File\nproc\t/proc\tproc\tdefaults\t0\t0\n# /dev/mapper/lvmlmde-root\nUUID=%s /  ext4 defaults 0 1\n# /dev/mapper/lvmlmde-swap\nUUID=%s none   swap sw 0 0\n# /dev/%s2\nUUID=%s /boot  ext4 defaults 0 1\n# /dev/%s1\nUUID=%s /boot/efi  vfat defaults 0 1" "$(u /dev/mapper/lvmlmde-root)" "$(u /dev/mapper/lvmlmde-swap)" "$TP" "$(u "/dev/${TP}2")" "$TP" "$(u "/dev/${TP}1")")"'
        check "crypttab: its only line $MAP   UUID=<UUID>   none   luks,discard,tries=3, after the image's header" \
            on root "test \"\$(grep -cv '^#' /etc/crypttab)\" = 1 && test \"\$(head -n 1 /etc/crypttab)\" = \"\$(printf '# <target name>\t<source device>\t\t<key file>\t<options>')\" &&
                     grep -qx '$MAP   UUID=$uuid   none   luks,discard,tries=3' /etc/crypttab"
        check "61_live-installer.cfg as the installer writes it; no build drop-in" \
            on root "test \"\$(cat /etc/default/grub.d/61_live-installer.cfg)\" = \"\$(printf '#! /bin/sh\nset -e\n\nGRUB_CMDLINE_LINUX=\"cryptdevice=UUID=%s:lvmlmde root=/dev/mapper/lvmlmde-root resume=/dev/mapper/lvmlmde-swap\"' '$uuid')\" &&
                     test ! -e /etc/default/grub.d/zz-bko-build-no-os-prober.cfg"
        check "the kernel's command line: cryptdevice=, root= and resume= as in 61, quiet splash, no resume_offset=, no boot=live" \
            on root "grep -qF 'cryptdevice=UUID=$uuid:lvmlmde root=/dev/mapper/lvmlmde-root resume=/dev/mapper/lvmlmde-swap' /proc/cmdline &&
                     grep -qw quiet /proc/cmdline && grep -qw splash /proc/cmdline && ! grep -qE 'resume_offset=|boot=live' /proc/cmdline"
        check "the initramfs modules (aes-i586 aes_x86_64 dm-crypt dm-mod xts), once each, and sysfs.d's power/disk = shutdown" \
            on root "for m in aes-i586 aes_x86_64 dm-crypt dm-mod xts; do test \"\$(grep -cx \$m /etc/initramfs-tools/modules)\" = 1 || exit 1; done &&
                     test \"\$(cat /etc/sysfs.d/local.conf)\" = 'power/disk = shutdown'"
        on root 'd=$(mktemp -d /tmp/bko-initrd.XXXXXX) && unmkinitramfs "/boot/initrd.img-$(uname -r)" "$d" &&
                 find "$d" -path "*/cryptroot/crypttab" -exec cat {} +; rc=$?; rm -rf "$d"; exit $rc' >"$W/initrd-crypttab-installed.txt" 2>&1 || true
        check "the installer's initramfs: cryptroot/crypttab names $MAP" grep -qE "^${MAP}[[:space:]]" "$W/initrd-crypttab-installed.txt"
        on root 'lsinitramfs "/boot/initrd.img-$(uname -r)" | sed "s|^\./||"' >"$W/initrd-list-installed.txt" 2>&1 || true
        check "the installer's initramfs has cryptsetup and lvm, and nothing of live-boot's" \
            sh -c "grep -qE '(^|/)sbin/cryptsetup\$' '$W/initrd-list-installed.txt' && grep -qE '(^|/)sbin/lvm\$' '$W/initrd-list-installed.txt' &&
                   ! grep -qE '(^|/)(scripts/live|lib/live)' '$W/initrd-list-installed.txt'"
        check "update-initramfs is initramfs-tools' own, not diverted" \
            on root 'test -f /usr/sbin/update-initramfs && test ! -L /usr/sbin/update-initramfs && test -z "$(dpkg-divert --list "*update-initramfs*")" &&
                     test ! -e /usr/sbin/update-initramfs.orig.initramfs-tools'
        check "the ESP: EFI/debian's shim, GRUB and grub.cfg" \
            on root 'for f in shimx64.efi grubx64.efi grub.cfg; do test -s /boot/efi/EFI/debian/$f || exit 1; done'
        check "grub.cfg: \"LMDE 7 Gigi\" entries (adjust-grub-title), no other disk's system" \
            on root "grep -qE \"^menuentry 'LMDE 7 Gigi'\" /boot/grub/grub.cfg && ! grep -q '(on /dev/' /boot/grub/grub.cfg"
        check "no live package, no grub-pc; the pool's signed GRUB and shim; openssh-server; dpkg --audit clean" \
            on root '! dpkg-query -W -f "\${db:Status-Status} \${Package}\n" "live-*" mint-live-session gparted boot-repair grub-pc 2>/dev/null | grep -q "^installed " &&
                     for p in grub-efi-amd64 grub-efi-amd64-signed grub-efi-amd64-bin shim-signed openssh-server; do
                         test "$(dpkg-query -W -f "\${db:Status-Status}" $p)" = installed || exit 1; done && test -z "$(dpkg --audit)"'
        check "the user tester (sudo, adm, lpadmin), yescrypt, its password in /root/tester-password (600); root locked" \
            on root 'for g in sudo adm lpadmin; do id -nG tester | tr " " "\n" | grep -qx $g || exit 1; done &&
                     case $(getent shadow tester | cut -d: -f2) in "\$y\$"*) ;; *) exit 1 ;; esac &&
                     test "$(stat -c %a /root/tester-password)" = 600 && test "$(passwd -S root | cut -d" " -f2)" = L'
        check "LightDM: greeter-hide-users=false" on root 'grep -qx greeter-hide-users=false /etc/lightdm/lightdm.conf'
        check "the keyboard (XKBOPTIONS=grp:win_space_toggle; vconsole.conf the image's link), the locale, the time zone, /etc/hosts" \
            on root "grep -qx XKBOPTIONS=grp:win_space_toggle /etc/default/keyboard && grep -qx 'XKBLAYOUT=\"us\"' /etc/default/keyboard &&
                     test \"\$(readlink /etc/vconsole.conf)\" = default/keyboard && grep -qE '^LANG=.?en_US.UTF-8.?\$' /etc/default/locale &&
                     test \"\$(cat /etc/timezone)\" = Europe/Paris && test \"\$(readlink /etc/localtime)\" = /usr/share/zoneinfo/Europe/Paris &&
                     grep -qx \"\$(printf '127.0.1.1\t$HOST')\" /etc/hosts"
        check "mtab the image's link; no resolv.conf.bk; the build's policy-rc.d gone" \
            on root 'test "$(readlink /etc/mtab)" = ../proc/self/mounts && test ! -e /etc/resolv.conf.bk && test ! -e /usr/sbin/policy-rc.d'
        check "the passphrase is in no file of /etc, /root or /boot" no_leak /etc /root /boot
        if [[ -n $GUEST ]]; then
            echo "== $GUEST: the guest's setup (guest-setup.log)"
            if ((${#fails[@]} == 0)); then
                set +e
                ON_TIMEOUT=1800 on root 'bash -s' <"$LMDE_GUEST_SETUP" >"$W/guest-setup.log" 2>&1
                rc=$?
                set -e
                check "the guest's setup ran (exit $rc)" test "$rc" = 0
                check "the passphrase is not in guest-setup.log" sh -c "! grep -qaF -f '$PASS' '$W/guest-setup.log'"
            fi
        else
            echo "== lmde: BackShot1's bs1-adopt, twice"
            adopt lmde
            on root "umount $B" || true
        fi
        vm_off root 'systemctl poweroff'
        [[ -z $GUEST ]] || check "the guest powered off by itself" test "$OFF" = yes
    else
        typer_stop
        echo "  FAIL  the installed disk never answered on SSH (console-lmde.log, screen-lmde-*.png, typer-lmde.log)"
        fails+=(lmde-boot)
    fi
    vm_kill
fi
if [[ -n $GUEST ]]; then
    if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
    echo INSTALLED
    exit 0
fi

if ((${#fails[@]} == 0)); then
    echo "== lmde-drive: the disk and $BIG, nothing typed"
    t0=$SECONDS
    vm lmde-drive drive
    shots lmde-drive 20 35 50 80 120
    if wait_ssh root 300; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, nothing typed"
        booted lmde-drive
        on root "$MOUNT_BIG && bash $BS1/bs1-verify --unlock" >"$W/unlock-drive.txt" 2>&1 || true
        cat "$W/unlock-drive.txt"
        check "bs1-verify --unlock: UNLOCK=drive, $MAP drive" sh -c "grep -qx UNLOCK=drive '$W/unlock-drive.txt' && grep -qx '  $MAP drive' '$W/unlock-drive.txt'"
        on root "umount $B" || true
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the disk never answered on SSH with $BIG and nothing typed (screen-lmde-drive-*.png)"
        fails+=(lmde-drive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)); then
    echo "== lmde-nodrive: the disk alone, the passphrase typed after the keyscript's 30 s wait"
    t0=$SECONDS
    vm lmde-nodrive
    typer lmde-nodrive 60 75 90 110 140 170 210 250
    shots lmde-nodrive 20 45 70 100
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed"
        booted lmde-nodrive
        on root 'mkdir -p -m 700 /run/bs1-check' || true
        timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/ || true
        on root 'bash /run/bs1-check/bs1-verify --unlock' >"$W/unlock-nodrive.txt" 2>&1 || true
        cat "$W/unlock-nodrive.txt"
        check "bs1-verify --unlock: typed, not the drive (UNLOCK=attended, $MAP typed)" \
            sh -c "grep -qx UNLOCK=attended '$W/unlock-nodrive.txt' && grep -qx '  $MAP typed' '$W/unlock-nodrive.txt'"
        check "the passphrase is in no file of /etc, /root, /var/log or /boot" no_leak /etc /root /var/log /boot
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        echo "  FAIL  the disk alone never answered on SSH with the passphrase typed (screen-lmde-nodrive-*.png, typer-lmde-nodrive.log)"
        fails+=(lmde-nodrive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
