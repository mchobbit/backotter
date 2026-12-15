#!/usr/bin/env bash
# Rehearse obarun-bootstrap.sh end to end in QEMU (docs/design/obarun.md,
# "Rehearsal"): the rescue stick installs Obarun (the JWM ISO, obinstall
# 0.4.0, theme jwm) onto a blank NVMe disk with the user's layout (the ESP
# at /boot, a LUKS2 root holding XFS, GRUB), from the ISO on a fake
# mybig512; then that disk boots by the NVRAM entry "obarun" that
# grub-install made, its passphrase typed at the encrypt hook's prompt; then
# again.  On a KVM host, through QEMU's user network: the install downloads
# its packages from Obarun's and Arch's repositories, so the host must
# reach them.
#
#   obarun-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO obarun-JWM-2026.12.01-x86_64.iso (its size and sha256 are
# checked by obarun-bootstrap.sh).  Give them as absolute paths (cmp-run.sh
# runs this from ~/backotter-work).  Everything is written in WORK_DIR: the
# stick's copy (with a fresh key added by stick/add-ssh-key.sh), a fake
# mybig512 (USB, GPT, one 12 GiB XFS partition labelled mybig512), OVMF's
# variables, keys, console logs, screenshots; the 40 GiB NVMe disk (serial
# BKOOBARUNTEST) too, unless DISK_DIR names another directory (a cool disk:
# the install grows it to some 8 GiB).  The drive is staged over SSH as
# mybig512 is: the ISO and the script in backshot1/obarun/, the keys in
# backshot1/keys/ with a fresh disk-passphrase (24 lower-case letters and
# digits; no final newline).  OVMF's Secure Boot build with an empty store:
# Secure Boot off but supported, as on the testbeds.  8 GiB of RAM.  The
# boots:
#
#   rescue   the stick, the blank disk and the drive: obarun-bootstrap.sh
#            (BKO-OBARUN-INSTALL-OK, the passphrase in neither log); then
#            the teardown: nothing of the disk or /run/bko-obarun still
#            mounted, in any process's mount namespace, no LUKS mapping
#            left open, no loop device left on the ISO or its squashfs; an
#            NVRAM entry "obarun" for \EFI\obarun\grubx64.efi; the drive
#            unmounts
#   obarun   the disk alone, from NVRAM, the passphrase typed blind
#            (omarchy/type-luks-passphrase.py) until root's SSH answers with
#            the fixed host key.  Then: PID 1 is 66's (66-scandir); 66
#            settled (no service starting, stopping, finishing or
#            restarting, none failed or enabled and down) and sshd up; the
#            firmware booted \EFI\obarun\grubx64.efi; os-release ID=obarun;
#            the host name; the layout: / XFS on /dev/mapper/cryptroot,
#            LUKS2 on p2 (no GPT name), the ESP vfat at /boot (1 GiB at
#            1 MiB, the ESP type); fstab by UUID, crypttab without a line;
#            the kernel's command line and grub.cfg with cryptdevice= and
#            root=; mkinitcpio.conf's HOOKS with encrypt before filesystems
#            and the image with the encrypt hook; boot@system's CRYPTTAB=!yes;
#            the user tester (wheel), its password file 600; the passphrase
#            in no file of /etc, /root or /boot
#   obarun-again  the disk alone again, typed again: root's SSH, 66 settled,
#            sshd up, the same command line
#
# No BackShot1 boot: this checks the install and its boots, not adopt
# (bs1-adopt's 66 arm has its own tests, test_bs1_obarun.py; docs/design/
# obarun.md, "BackShot1 under 66").  PORT (default 3031, which no other bootstrap
# rehearsal takes) must be free on 127.0.0.1; vm() checks it.  ADD_SSH_KEY=FILE
# is stick/add-ssh-key.sh, where it isn't ../../stick's.
#
# TARGET_BUS=virtio puts the internal disk on virtio-blk (serial
# BKOOBARUNTEST still, /dev/vda, on the root bus) instead of NVMe behind a
# root port; the install is the same.
#
# GUEST_OUT=DIR (TARGET_BUS virtio, its default then) builds HoltTest1's
# guest instead: DIR is ~/backotter-work/vms/obarun on the one host that has
# it (the user's OS-branch exception, 2026-12-15: not in the vm-store,
# docs/design/obarun.md "HoltTest guest").  On virtio because mkinitcpio's
# autodetect keeps only the modules of the devices the install saw (the
# stick's sysfs): an NVMe install's image has no virtio_blk, and ht1.sh's
# boots are virtio.  obarun-bootstrap.sh's image check then wants the
# virtio disk's drivers (virtio_blk and its controller's) in every image;
# the boot below proves them.  The firmware is vm-run --uefi
# --no-secure-boot's (OVMF_CODE_4M.fd on a plain q35, no SMM), so
# grub-install's NVRAM entry is made in the variable store that ht1.sh
# boots the guest on.  The boots: rescue as above; obarun, the disk alone,
# the passphrase typed, with the same checks; no obarun-again (the guest is
# booted once).  On a PASS DIR gets, as ht1.sh reads a guest's folder
# (DIR's name is the guest's):
#   NAME.qcow2       the installed disk, after one clean power-off
#   uefi-vars.fd     OVMF's variables, with the "obarun" entry for
#                    \EFI\obarun\grubx64.efi (EFI/BOOT/BOOTX64.EFI is there too)
#   vm-run-options   --uefi --no-secure-boot
#   id_ed25519{,.pub}  root's login key
#   luks-passphrase  the volume's passphrase, as typed (no final newline)
# DIR must not exist; it is made as DIR.part and renamed at the end.
#
# Run it under `cmp-run.sh --reserve 8 12` with WEAR_TAG=obarun:rehearse and
# DISK_DIR on /bkoscratch, on a host `pick-host --reserve 8 12` gives
# (QEMU's 8 GiB and its overhead; in WORK_DIR the stick's copy and the fake
# mybig512 holding a copy of the 1.8 GB ISO).
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: obarun-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-3031}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOOBARUNTEST HOST=obaruntest
SIZE=40G
GUEST_OUT=${GUEST_OUT:-}
TARGET_BUS=${TARGET_BUS:-$([[ -n $GUEST_OUT ]] && echo virtio || echo nvme)}
LOADER='EFI.obarun.grubx64.efi'   # \EFI\obarun\grubx64.efi, as efibootmgr -v prints it (grep -i)
BIG=mybig512                       # as bs1.conf's BACKUP_LABEL
B=/mnt/bs1-backup                  # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/obarun
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "obarun-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# The installed system's power-off.
OFF='poweroff || 66 poweroff'
# target_dev BUS: "TDEV ROOTP ESPP" for the internal disk on BUS (as the
# stick and the installed system both name it: the stick's own disks are USB).
target_dev() {
    case $1 in
    nvme) echo "nvme0n1 /dev/nvme0n1p2 /dev/nvme0n1p1" ;;
    virtio) echo "vda /dev/vda2 /dev/vda1" ;;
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
read -r TDEV ROOTP ESPP <<<"$tdev"
if [[ -n $GUEST_OUT ]]; then
    [[ $TARGET_BUS == virtio ]] || die "GUEST_OUT needs TARGET_BUS=virtio: mkinitcpio's autodetect keeps the install's disk drivers only, so an NVMe install boots on NVMe only"
    [[ $GUEST_OUT == /* ]] || GUEST_OUT=$PWD/$GUEST_OUT
    guest_out_ok "$GUEST_OUT" || exit 1
fi

[[ $IMG == /* && $ISO == /* ]] || die "TEST_IMG and ISO take absolute paths (cmp-run.sh runs this from ~/backotter-work)"
mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C obarun-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@obarun-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'obarun-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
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
      -o HostKeyAlias=obarun-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900).
# Root's login shell on Obarun is zsh (the jwm theme's): its commands go
# through sh -c, so they mean the same as on the stick ($u:c is a zsh
# modifier, =word a zsh expansion).
on() {
    local who=$1 cmd
    shift
    cmd="$*"
    [[ $who != root ]] || cmd="exec sh -c $(printf '%q' "$cmd")"
    timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$cmd"
}
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
vm() {      # vm NAME [rescue]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL")
    case $TARGET_BUS in
    nvme) d+=(-device "pcie-root-port,id=diskport,bus=pcie.0,addr=0x10,chassis=1,slot=1"
              -device "nvme,drive=internal,serial=$SERIAL,bus=diskport,addr=0x0") ;;
    virtio) d+=(-device "virtio-blk-pci,drive=internal,serial=$SERIAL") ;;
    esac
    local big=(-drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512")
    # hpet=off: with QEMU's HPET the CMOS RTC's update interrupt never
    # arrives and hwclock --hctosys fails (docs/design/kaos.md, rehearsal 6).
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on,hpet=off -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    # The guest's: vm-run --uefi --no-secure-boot's firmware, whose store
    # uefi-vars.fd is (OVMF_CODE_4M.fd: no SMM, so no secure flash).
    # shellcheck disable=SC2054
    [[ -z $GUEST_OUT ]] || fw=(-machine q35,hpet=off -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd")
    case ${2:-} in
    rescue) d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1" "${big[@]}") ;;
    esac
    rm -f "$W/monitor-$1.sock" "$W/qmp-$1.sock"
    # The port free, so another session's VM on this host is never reached.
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
put "$HERE/obarun-bootstrap.sh" "$P/obarun-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
t0=$SECONDS
set +e
ON_TIMEOUT=10800 on backotter "sudo -n bash -c 'cd / && bash $P/obarun-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  obarun-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^(== |obinstall-cli took|kernel |/boot/initramfs|sshd -T|66 status sshd|disk driver |obarun-bootstrap: )' "$W/bootstrap.log" | tail -n 40 || true
tail -n 3 "$W/bootstrap.log"
check "obarun-bootstrap.sh ran to the end" grep -qx BKO-OBARUN-INSTALL-OK "$W/bootstrap.log"
check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|/dev/mapper/cryptroot'"
check "no LUKS mapping is left open" on backotter "! test -e /dev/mapper/cryptroot"
check "nothing of the bootstrap's /run/bko-obarun is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-obarun' && ! test -e /run/bko-obarun"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-obarun /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-obarun|\\.sfs\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "grub-install made the NVRAM entry \"obarun\" for \\EFI\\obarun\\grubx64.efi" \
    sh -c "grep -E '^Boot[0-9A-Fa-f]{4}\\*? obarun' '$W/efibootmgr-rescue.txt' | grep -qi '$LOADER'"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

# settled NAME: 66 settled.  `66 status` lists every tree's services as
# "|-NAME (pid=P, state=Enabled, type=T, tree=R)"; each one enabled is asked
# `66 status NAME` for its Status line ("enabled, up (pid N) since ... by boot",
# "enabled, done since ...").  Polled up to 4 minutes while one is starting,
# stopping, finishing or restarting; then every one must be up or done, and
# sshd up.  The words are in WORK_DIR/NAME-66.txt.
SETTLED_Q='for s in $(66 status | sed -n "s/^[|\`]-\([^ ]*\) (pid=.*state=Enabled.*/\1/p"); do printf "%s: " "$s"; 66 status "$s" | sed -n "s/^Status *: //p" | head -n 1; done'
settled() {
    local n=$1 end=$((SECONDS + 240)) bad
    while :; do
        on root "$SETTLED_Q" 2>&1 | sed 's/\x1b\[[0-9;]*m//g' >"$W/$n-66.txt" || true
        grep -qwE 'starting|stopping|finishing|restarting' "$W/$n-66.txt" || break
        ((SECONDS < end)) || break
        sleep 10
    done
    on root '66 status' >"$W/$n-66-tree.txt" 2>&1 || true
    echo "  66: $(grep -c . "$W/$n-66.txt") services enabled; $(grep -c ': enabled, up ' "$W/$n-66.txt") up, $(grep -c ': enabled, done ' "$W/$n-66.txt") done"
    check "66 knows services (66 status)" test "$(grep -c . "$W/$n-66.txt")" -ge 10
    bad=$(grep -vE '^[^ ]+: enabled, (up \(pid [0-9]+\)|done) ' "$W/$n-66.txt") || true
    check "66 settled: every enabled service up or done: $(tr -s ' \n' ' ' <<<"$bad")" test -z "$bad"
    check "66: sshd is up" grep -qE '^sshd: enabled, up \(pid [0-9]+\)' "$W/$n-66.txt"
}
# booted NAME: a boot's own checks (facts in WORK_DIR/NAME-facts.txt).
booted() {
    local n=$1 cur
    on root 'efibootmgr -v | grep -Ev "^ +(dp|data):"; findmnt -R /; cat /proc/cmdline; readlink /proc/1/exe; cat /proc/1/comm' >"$W/$n-facts.txt" 2>&1 || true
    check "PID 1 is 66's (66-scandir)" on root 'test "$(cat /proc/1/comm)" = 66-scandir || readlink /proc/1/exe | grep -q 66'
    settled "$n"
    check "/ is on /dev/mapper/cryptroot" on root 'test "$(findmnt -no SOURCE /)" = /dev/mapper/cryptroot'
    check "the kernel's command line has cryptdevice=UUID=<LUKS UUID>:cryptroot root=/dev/mapper/cryptroot" \
        on root "u=\$(cryptsetup luksUUID $ROOTP); tr ' ' '\\n' </proc/cmdline | grep -qxF cryptdevice=UUID=\${u}:cryptroot &&
                 test \"\$(tr ' ' '\\n' </proc/cmdline | grep '^root=' | tail -n 1)\" = root=/dev/mapper/cryptroot"
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, \\EFI\\obarun\\grubx64.efi" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qi '$LOADER'"
}

if ((${#fails[@]} == 0)); then
    if [[ -n $GUEST_OUT ]]; then
        echo "== obarun: the disk alone (HoltTest's guest), from NVRAM, the passphrase typed at the encrypt hook's prompt"
    else
        echo "== obarun: the disk alone, from NVRAM, the passphrase typed at the encrypt hook's prompt"
    fi
    t0=$SECONDS
    vm obarun
    typer obarun 20 30 45 60 80 100 130 160 200 240
    shots obarun 12 20 35 60 120
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        booted obarun
        on root 'cat /etc/os-release; hostname; lsblk -o NAME,SIZE,FSTYPE,FSVER,PARTLABEL,PARTTYPE; cat /etc/fstab /etc/crypttab;
                 grep -E "^[[:space:]]*HOOKS" /etc/mkinitcpio.conf; grep -E "^GRUB_CMDLINE" /etc/default/grub; ls -la /boot /boot/EFI/*;
                 grep -E "^[[:space:]]*linux" /boot/grub/grub.cfg; id tester; uname -r; pacman -Q linux grub mkinitcpio cryptsetup 66 boot@-66serv obinstall openssh sshd-66serv' \
            >"$W/obarun-facts.txt" 2>&1 || true
        check "os-release says Obarun" grep -qx 'ID=obarun' "$W/obarun-facts.txt"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "/ is XFS on /dev/mapper/cryptroot, LUKS2 on ${ROOTP##*/} (no GPT name)" \
            on root "test \"\$(findmnt -no FSTYPE /)\" = xfs && test \"\$(cryptsetup luksDump $ROOTP | sed -n 's/^Version:\s*//p')\" = 2 &&
                     test -z \"\$(lsblk -dno PARTLABEL $ROOTP)\""
        # start and size in 512-byte sectors: 1 MiB and 1 GiB.
        check "the ESP is vfat at /boot, 1 GiB at 1 MiB, the ESP type, no GPT name" \
            on root "test \"\$(findmnt -no SOURCE /boot)\" = $ESPP && test \"\$(findmnt -no FSTYPE /boot)\" = vfat &&
                     test \"\$(cat /sys/class/block/${ESPP##*/}/start)\" = 2048 && test \"\$(cat /sys/class/block/${ESPP##*/}/size)\" = 2097152 &&
                     test \"\$(lsblk -dno PARTTYPE $ESPP)\" = c12a7328-f81f-11d2-ba4b-00a0c93ec93b && test -z \"\$(lsblk -dno PARTLABEL $ESPP)\""
        check "fstab: / xfs and /boot vfat by UUID (genfstab -U); crypttab has no line" \
            on root 'grep -qE "^UUID=\S+\s+/\s+xfs\s" /etc/fstab && grep -qE "^UUID=\S+\s+/boot\s+vfat\s" /etc/fstab &&
                     ! grep -qvE "^\s*(#|$)" /etc/crypttab'
        # On virtio, the image must hold virtio_blk.  obarun-bootstrap.sh's
        # own image check can't ask for it: its list is the drivers whose
        # module the stick's sysfs names, and the stick's kernel has
        # virtio_blk built in (no module link: its list is "virtio_pci").
        # mkinitcpio's autodetect resolves the stick's modaliases against
        # the target's kernel, where virtio_blk is a module.
        [[ $TARGET_BUS != virtio ]] ||
            check "the image has virtio_blk and virtio_pci (or the kernel has them built in)" \
                on root 'for m in virtio_blk virtio_pci; do lsinitcpio /boot/initramfs-linux.img | grep -qE "(^|/)$m\.ko(\.[a-z0-9]+)?$" ||
                             grep -qE "(^|/)$m\.ko$" "/usr/lib/modules/$(uname -r)/modules.builtin" || exit 1; done'
        check "mkinitcpio.conf: encrypt just before filesystems, keymap before it; the image has the encrypt hook" \
            on root 'grep -E "^[[:space:]]*HOOKS=" /etc/mkinitcpio.conf | grep -qE "keymap.* encrypt filesystems" &&
                     lsinitcpio /boot/initramfs-linux.img | grep -qE "^(\./)?hooks/encrypt$"'
        check "grub.cfg: every linux line with cryptdevice= and root=/dev/mapper/cryptroot; no GRUB_ENABLE_CRYPTODISK" \
            on root 'n=$(grep -cE "^\s*linux\s" /boot/grub/grub.cfg); test "$n" -ge 1 &&
                     test "$(grep -E "^\s*linux\s" /boot/grub/grub.cfg | grep -c "cryptdevice=UUID=.*:cryptroot root=/dev/mapper/cryptroot")" = "$n" &&
                     ! grep -qE "^\s*GRUB_ENABLE_CRYPTODISK=" /etc/default/grub'
        check "the ESP: EFI/obarun/grubx64.efi and the EFI/BOOT fallback" \
            on root 'test -s /boot/EFI/obarun/grubx64.efi && test -s /boot/EFI/BOOT/BOOTX64.EFI'
        check "boot@system: CRYPTTAB=!yes, HOSTNAME=!$HOST" \
            on root "f=\$(ls /etc/66/conf/boot@system/*/boot@system | head -n 1); grep -qx 'CRYPTTAB=!yes' \$f && grep -qx 'HOSTNAME=!$HOST' \$f"
        check "the user tester (wheel), its and root's password files 600" \
            on root 'id -nG tester | tr " " "\n" | grep -qx wheel && test "$(stat -c %a /root/tester-password)" = 600 && test "$(stat -c %a /root/root-password)" = 600'
        check "the package cache left nothing on the target" on root 'test ! -e /.bko-pkgcache'
        check "the passphrase is in no file of /etc, /root or /boot" no_leak /etc /root /boot
        vm_off root "$OFF"
    else
        typer_stop
        echo "  FAIL  the installed disk never answered on SSH (console-obarun.log, typer-obarun.log, screen-obarun-*.png)"
        fails+=(obarun-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)) && [[ -n $GUEST_OUT ]]; then
    # HoltTest's guest: the disk as that boot left it (powered off by 66),
    # and the store it booted from.
    echo "== guest: $GUEST_OUT"
    check "the installed system powered itself off (a clean disk to copy)" test "$off_clean" = 1
    if command -v virt-fw-vars >/dev/null; then
        check "the store has \"obarun\" for \\EFI\\obarun\\grubx64.efi on a partition (ht1.sh's GV_ENTRY)" \
            sh -c "virt-fw-vars -i '$W/vars.fd' --print 2>/dev/null | grep -E '^Boot[0-9A-F]{4} ' | grep -F 'title=\"obarun\"' | grep -qi 'devpath=Partition(.*$LOADER'"
    else
        echo "  note  no virt-fw-vars here: the store's entry not read back (the boot above came through it)"
    fi
    ((${#fails[@]})) ||
        check "the guest's folder is made (NAME.qcow2, uefi-vars.fd, vm-run-options, id_ed25519, luks-passphrase)" \
            guest_dir "$INTERNAL" "$W/vars.fd" "$K" "$PASS" "$GUEST_OUT"
fi

if ((${#fails[@]} == 0)) && [[ -z $GUEST_OUT ]]; then
    echo "== obarun-again: the disk alone, typed again"
    t0=$SECONDS
    vm obarun-again
    typer obarun-again 20 30 45 60 80 100 130 160 200 240
    shots obarun-again 12 20 35 60
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on"
        booted obarun-again
        if out=$(on root 'grep -rlaF -f /dev/stdin /var/log 2>/dev/null' <"$PASS"); [[ -n $out ]]; then
            echo "  note  the passphrase is in $out: the typer's later rounds land at the login prompt"
        fi
        vm_off root "$OFF"
    else
        typer_stop
        echo "  FAIL  the disk never answered on SSH the second time (screen-obarun-again-*.png, typer-obarun-again.log)"
        fails+=(obarun-again-boot)
    fi
    vm_kill
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
