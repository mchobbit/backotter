#!/usr/bin/env bash
# Rehearse tuxedo-bootstrap.sh end to end in QEMU: the rescue stick installs
# TUXEDO OS (TUXEDO-OS-202610191505.iso) onto a blank NVMe disk the way its
# tux-install.sh does the encrypted whole-disk install (parted, LUKS2, LVM
# system/root ext4, rsync of the live system, Calamares's OEM modules), from
# the ISO on a fake mybig512, then that disk boots shim by the NVRAM entry
# grub-install made, its passphrase typed on the keyboard; then BackShot1's
# bs1-adopt, whose family D (bs1-luks: initramfs-tools' cryptroot,
# BackShot1's keyscript) makes it unlock from that drive.  On a KVM host
# with a route to TUXEDO's archive (openssh-server), through QEMU's user
# network:
#
#   tuxedo-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO TUXEDO-OS-202610191505.iso (in
# /bkoscratch/rebuild-inputs/tuxedo/ on Clementi; its sha256 is checked by
# tuxedo-bootstrap.sh).  Everything is written in WORK_DIR: the stick's copy
# (with a fresh key added by stick/add-ssh-key.sh), a 40 GiB NVMe disk
# (serial BKOTUXTEST), a fake mybig512 (USB, GPT, one 12 GiB XFS partition
# labelled mybig512, as the Thinkpad's), OVMF's variables, keys, console
# logs, screendumps.  The drive is staged over SSH as mybig512 is: the ISO
# and the script in backshot1/tuxedo/, the keys in backshot1/keys/ with a
# fresh disk-passphrase (24 lower-case letters and digits, which QEMU's
# sendkey names as themselves; no final newline, as BackShot1 keeps it).
# The firmware is OVMF's Secure Boot build with an empty store, so Secure
# Boot is off but supported, as on the Thinkpad.  8 GiB of RAM, as the
# Thinkpad has.  Four boots:
#
#   rescue   the stick, the blank disk and the drive: tuxedo-bootstrap.sh;
#            then the teardown: nothing of the disk, its LVM or
#            /run/bko-tuxedo still mounted, in any process's mount
#            namespace, no crypt_dev_ or system- mapping left, no loop
#            device left on the ISO or its squashfs, an NVRAM entry for
#            \EFI\<id>\shimx64.efi (<id> as the bootstrap's "efi-id:"
#            says), and the drive unmounts
#   tuxedo   the disk and the drive, from NVRAM, the passphrase typed blind
#            (omarchy/type-luks-passphrase.py: initramfs-tools' cryptroot
#            asks through the image's Plymouth, a graphical box "Please
#            unlock disk crypt_dev_nvme0n1p3") until root's SSH answers with
#            the fixed host key; then the boot finished with no failed unit,
#            the firmware booted \EFI\<id>\shimx64.efi, and the
#            installer's layout: / ext4 on /dev/mapper/system-root,
#            the LV root of the VG system, whose one PV is
#            crypt_dev_nvme0n1p3 (LUKS2, GPT name CRYPT); /boot ext3 BOOT
#            (label and GPT name), /boot/efi vfat EFI; fstab's three lines
#            and crypttab's one as fllclean prints them; GRUB's command
#            line the image's (no cryptdevice=); EFI/<id>'s shim and GRUB;
#            no installer package left (calamares*, fll-*,
#            *-livesettings, virt-what); SDDM on Plasma's Wayland session;
#            the user tester, root locked; sshd and avahi enabled; the
#            os-prober drop-in and policy-rc.d gone.  Then BackShot1's
#            scripts staged on the drive as `backshot1 stage` does
#            (bs1.conf: tuxtest, BKOTUXTEST, mybig512); bs1-adopt (sshd -T
#            lets root in by key; the record family D, initramfs-tools,
#            crypt_dev_nvme0n1p3:<UUID>:D, the key on mybig512's XFS;
#            crypttab's line the installer's with BackShot1's keyscript
#            after its luks,discard, the installer's file kept for
#            --luks-off; the keyscript and the initramfs-tools hook; the
#            remade initrd has the keyscript and the record, and its
#            cryptroot/crypttab names the keyscript); bs1-adopt again
#            (nothing changed or remade); the passphrase in neither log
#   tuxedo-drive    the disk and the drive, nothing typed: it answers, and
#                   bs1-verify --unlock says UNLOCK=drive
#   tuxedo-nodrive  the disk alone: the passphrase typed after the
#                   keyscript's 30 s wait, bs1-verify --unlock (from a copy
#                   in /run) says it was typed; the passphrase in no file of
#                   /etc, /root, /var/log or /boot
#
# The drive and nodrive boots check again that the boot finished with no
# failed unit, / on /dev/mapper/system-root over crypt_dev_nvme0n1p3, and
# the firmware booted \EFI\<id>\shimx64.efi.  Keys typed after the volume
# opened land in SDDM's password field (a failed login for tester, logged
# without the text).
#
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR instead: a
# cool disk, as cmp-run.sh's "!" does, where a small host's RAM disk can't
# hold the install.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it
# isn't ../../stick's.  PORT (default 3015, which no other bootstrap
# rehearsal takes) must be free on 127.0.0.1; vm() checks it.
#
# TUXEDO_GUEST=NAME, for testvm/make-tuxedo.sh (a rehearsal never sets it),
# installs the test guest NAME: the rescue boot as above, its checks made,
# with the host name NAME, a 32 GiB virtio disk (vda, the same serial: the
# farm's bus, so tux-install.sh names the partitions vda1-vda3 and the
# mapping crypt_dev_vda3, no "p") and OVMF without Secure Boot (vm-run
# --no-secure-boot's firmware, on the same variable store), and two more
# checks of that store: BootOrder starts with grub-install's
# \EFI\<id>\shimx64.efi entry (this firmware has an EFI shell, and the
# guest's every boot is on this store: no bootindex) and tuxedo-webfai-grub's
# \EFI\BOOT\iPXE.efi entry is there; then the tuxedo boot alone (the disk
# only, from NVRAM, the passphrase typed), its checks made, and, in
# BackShot1's adopt's place, the script TUXEDO_GUEST_SETUP=FILE run as root
# on it (bash -s, its output in WORK_DIR/guest-setup.log), which makes the
# later boots ask for the passphrase on the serial console.  No drive or
# nodrive boot.  Prints INSTALLED in PASS's place; WORK_DIR/keys
# (id_ed25519, disk-passphrase), WORK_DIR/vars.fd (the installer's two
# entries) and DISK_DIR/internal.qcow2 are then the guest's.
#
# Run it under `cmp-run.sh --reserve 10 16` with WEAR_TAG=tuxedo:rehearse,
# WORK_DIR /mnt/bko-ram/tuxedo-rehearse and DISK_DIR=/bkoscratch/tuxedo-rehearse,
# on a host `testvm/pick-host --reserve 10 16` gives (estimates: QEMU's 8 GiB
# and its overhead; in WORK_DIR the stick's copy and the fake mybig512
# holding the 5 GiB ISO; the 40G qcow2, which the copy of the live system
# grows by some 15 GiB, in DISK_DIR).  This script can't tell whether it
# runs under a reservation.  A pass deletes the bulk (the fake drive with
# the ISO and the keys' copies, the NVMe image, the stick's copy); a failure
# keeps it all for a look: testvm/janitor-rules.tsv archives
# /bkoscratch/tuxedo-rehearse (a record, 14 days) and only lists
# /mnt/bko-ram/tuxedo-rehearse (/mnt/bko-ram is protected), so move a
# failure's WORK_DIR there by hand.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: tuxedo-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-3015}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOTUXTEST HOST=tuxtest
GUEST=${TUXEDO_GUEST:-}         # a guest's install (above)
TDEV=nvme0n1 SIZE=40G           # the target disk
if [[ -n $GUEST ]]; then
    [[ -n ${TUXEDO_GUEST_SETUP:-} && -s $TUXEDO_GUEST_SETUP ]] ||
        { echo "tuxedo-bootstrap-qemu: TUXEDO_GUEST needs TUXEDO_GUEST_SETUP, the guest's setup script" >&2; exit 2; }
    HOST=$GUEST TDEV=vda SIZE=32G
fi
# P1-P3 (BOOT, EFI, CRYPT) as tux-install.sh names them: "p" between only
# when the name has "nvm" in it (tuxedo-bootstrap.sh's tux_part).
case $TDEV in *nvm*) P1=${TDEV}p1 P2=${TDEV}p2 P3=${TDEV}p3 ;; *) P1=${TDEV}1 P2=${TDEV}2 P3=${TDEV}3 ;; esac
CRYPT=crypt_dev_$P3             # the installer's name for its LUKS mapping
BIG=mybig512                   # bs1.conf's BACKUP_LABEL, as the Thinkpad's (thinkpad.conf)
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/tuxedo
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "tuxedo-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi"
# The record's fields as the rehearsal prints them (REC_FIELDS, run on the
# guest after sourcing /etc/backshot1/luks-unlock), and what bs1-adopt must
# have written for UUID (want_record): family D, initramfs-tools, the key on
# the drive's XFS.
REC_FIELDS='echo "family=$family generator=$generator volumes=$volumes label=$label path=$path fstype=$fstype"'
want_record() { echo "family=D generator=initramfs-tools volumes=$CRYPT:$1:D label=$BIG path=/backshot1/keys/disk-passphrase fstype=xfs"; }
# want_crypttab UUID: crypttab's line after bs1-adopt: the installer's
# "crypt_dev_nvme0n1p3 UUID=UUID none luks,discard" with BackShot1's
# keyscript after its options, tab-separated as bs1-luks's lk_tab_edit
# writes it.
want_crypttab() { printf '%s\tUUID=%s\tnone\tluks,discard,keyscript=/usr/local/lib/backshot1/unlock-key\n' "$CRYPT" "$1"; }
# installer_crypttab UUID: fllclean's line, as the installer wrote it.
installer_crypttab() { printf '%s\t\tUUID=%s\t\tnone    luks,discard\n' "$CRYPT" "$1"; }
# nvram_first FILE ID: in efibootmgr -v's FILE, BootOrder starts with the
# entry for \EFI\ID\shimx64.efi (a guest's store: before OVMF's shell).
nvram_first() {
    local first
    first=$(sed -n 's/^BootOrder: *\([0-9A-Fa-f]\{4\}\).*/\1/p' "$1")
    [[ -n $first && -n $2 ]] && grep -E "^Boot$first\*? " "$1" | grep -qiF "\\EFI\\$2\\shimx64.efi"
}
# nvram_ipxe FILE: tuxedo-webfai-grub's entry, \EFI\BOOT\iPXE.efi, is in it.
nvram_ipxe() { grep -E '^Boot[0-9A-Fa-f]{4}' "$1" | grep -qiF '\EFI\BOOT\iPXE.efi'; }

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C tuxedo-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@tuxedo-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'tuxedo-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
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
      -o HostKeyAlias=tuxedo-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=tuxedo-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).  --foreground: ssh may
# read a terminal on stdin.
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
vm() {      # vm NAME [rescue|drive]: starts QEMU in the background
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
    if ss -Hltn "sport = :$PORT" 2>/dev/null | grep -q .; then die "port $PORT is taken on this host"; fi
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
# screendumps stopped; only then is qemu_pid cleared (a boot that never
# answers must not leave QEMU holding the port and the disks' locks).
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
# shots NAME SECONDS...: one after each (in the background).  The kernel
# and cryptroot say nothing on the serial port (no console=ttyS0).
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
trap 'typer_stop; vm_kill' EXIT

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue rescue
shots rescue 60
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
# The drive staged as mybig512 is (backshot1/README.md; docs/design/tuxedo.md,
# "Real run"): the script and the ISO in backshot1/tuxedo/, the keys in
# backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/tuxedo-bootstrap.sh" "$P/tuxedo-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/tuxedo-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  tuxedo-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^copy took|^efi-id: ' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
EFI_ID=$(sed -n 's/^efi-id: //p' "$W/bootstrap.log" | tail -n 1)
check "tuxedo-bootstrap.sh ran to the end" grep -qx BKO-TUXEDO-INSTALL-OK "$W/bootstrap.log"
check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|/dev/mapper/($CRYPT|system-)'"
check "no crypt_dev_ or system- mapping is left" on backotter "! ls /dev/mapper | grep -qE '^($CRYPT|system-)'"
check "nothing of the bootstrap's /run/bko-tuxedo is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-tuxedo' && ! test -e /run/bko-tuxedo"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-tuxedo /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-tuxedo|tuxedo.amd64\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "grub-install made an NVRAM entry for \\EFI\\${EFI_ID:-?}\\shimx64.efi" \
    sh -c "test -n '$EFI_ID' && grep -qiF '\\EFI\\$EFI_ID\\shimx64.efi' '$W/efibootmgr-rescue.txt'"
if [[ -n $GUEST ]]; then
    # The guest boots on this store from now on (vars.fd, then its
    # uefi-vars.fd), with no bootindex, as vm-run boots it, on a firmware
    # with an EFI shell: grub-install's entry must come first.
    check "BootOrder starts with \\EFI\\${EFI_ID:-?}\\shimx64.efi's entry" nvram_first "$W/efibootmgr-rescue.txt" "$EFI_ID"
    check "tuxedo-webfai-grub's entry \\EFI\\BOOT\\iPXE.efi is in NVRAM" nvram_ipxe "$W/efibootmgr-rescue.txt"
fi
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/systemd/sleep.conf.d/* /root/.ssh/authorized_keys 2>&1'
LUKS_FILES='sha256sum /etc/crypttab /etc/initramfs-tools/hooks/backshot1 /boot/initrd.img-* /etc/backshot1/luks-unlock /etc/backshot1/orig/* /usr/local/lib/backshot1/* 2>&1'
uuid=
# adopt NAME: BackShot1 staged on the drive, as `backshot1 stage` does on
# mybig512 (the keys are there already, from the rescue boot), then
# bs1-adopt twice.  Sets uuid, the root volume's LUKS UUID.
adopt() {
    local n=$1 names=() rc x f0=${#fails[@]}
    uuid=$(on root "cryptsetup luksUUID /dev/$P3" || true)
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
    check "crypttab: $CRYPT's line, its only one, the installer's with BackShot1's keyscript after luks,discard" \
        sh -c 'test "$(grep -cv "^#" "$1")" = 1 && grep -qxF "$2" "$1"' sh "$W/crypttab.adopted" "$(want_crypttab "$uuid")"
    on root 'cat /etc/backshot1/orig/%etc%crypttab' >"$W/crypttab.orig" 2>&1 || true
    check "the installer's crypttab (fllclean's line, its tabs and spaces) kept for --luks-off" \
        sh -c 'test "$(cat "$1")" = "$2"' sh "$W/crypttab.orig" "$(installer_crypttab "$uuid")"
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
    check "the initrd's cryptroot/crypttab gives $CRYPT BackShot1's keyscript" \
        grep -qE "^${CRYPT}[[:space:]].*keyscript=/usr/local/lib/backshot1/unlock-key" "$W/initrd-crypttab.txt"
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

# root_on_lvm: / is ext4 on /dev/mapper/system-root, whose one slave is
# the installer's crypt mapping, LUKS on the disk's third partition.
ROOT_ON_LVM='test "$(findmnt -no SOURCE /)" = /dev/mapper/system-root && test "$(findmnt -no FSTYPE /)" = ext4 &&
             dm=$(basename "$(readlink -f /dev/mapper/system-root)") && test "$(ls /sys/block/$dm/slaves)" = "$(basename "$(readlink -f /dev/mapper/'"$CRYPT"')")" &&
             test "$(cryptsetup status '"$CRYPT"' | sed -n "s/^ *device: *//p")" = /dev/'"$P3"
# booted NAME: a later boot's checks (facts in WORK_DIR/NAME-facts.txt).
booted() {
    local n=$1 cur
    ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/$n-state.txt" 2>&1 || true
    on root 'systemctl --failed --no-legend --plain' >"$W/$n-failed.txt" 2>&1 || true
    on root 'efibootmgr -v | grep -Ev "^ +(dp|data):"; findmnt -R /; cat /etc/crypttab /proc/cmdline' >"$W/$n-facts.txt" 2>&1 || true
    check "the boot finished: $(cat "$W/$n-state.txt")" grep -qxE 'running|degraded' "$W/$n-state.txt"
    check "no unit failed: $(tr '\n' ' ' <"$W/$n-failed.txt")" test ! -s "$W/$n-failed.txt"
    check "/ is ext4 on /dev/mapper/system-root over $CRYPT ($P3)" on root "$ROOT_ON_LVM"
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, \\EFI\\$EFI_ID\\shimx64.efi" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qiF '\\EFI\\$EFI_ID\\shimx64.efi'"
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    if [[ -n $GUEST ]]; then
        echo "== tuxedo: the guest's disk alone, from NVRAM, the passphrase typed"
        vm tuxedo
    else
        echo "== tuxedo: the disk and $BIG, from NVRAM, the passphrase typed"
        vm tuxedo drive
    fi
    typer tuxedo 30 45 60 80 100 130 160 200 240
    shots tuxedo 20 40 70 120
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        booted tuxedo
        on root 'cat /usr/lib/os-release; hostname; systemctl is-enabled ssh.service avahi-daemon.service;
                 lsblk -o NAME,SIZE,TYPE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE; lvs; cat -A /etc/fstab /etc/crypttab; ls -la /boot;
                 find /boot/efi -type f | sort; ls -la /etc/default/grub.d; grep -hE "^GRUB_" /etc/default/grub /etc/default/grub.d/*.cfg;
                 grep -E "^\s*(menuentry|submenu) " /boot/grub/grub.cfg; cat /proc/cmdline; cat /etc/sddm.conf; ls -la /root;
                 mokutil --sb-state; id tester; passwd -S root' >"$W/tuxedo-facts.txt" 2>&1 || true
        check "os-release says TUXEDO OS on noble" sh -c "grep -qx 'ID=tuxedo' '$W/tuxedo-facts.txt' && grep -qx 'VERSION_CODENAME=noble' '$W/tuxedo-facts.txt'"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "sshd and avahi are enabled" on root 'systemctl is-enabled -q ssh.service && systemctl is-enabled -q avahi-daemon.service'
        check "LVM: the VG system, its one LV root on its one PV /dev/mapper/$CRYPT" \
            on root "test \"\$(vgs --noheadings -o vg_name | tr -d ' ')\" = system && test \"\$(lvs --noheadings -o lv_name system | tr -d ' ')\" = root &&
                     test \"\$(pvs --noheadings -o pv_name | tr -d ' ')\" = /dev/mapper/$CRYPT"
        check "the LUKS2 volume is $P3, GPT name CRYPT" \
            on root "test \"\$(lsblk -dno PARTLABEL /dev/$P3)\" = CRYPT && test \"\$(cryptsetup luksDump /dev/$P3 | sed -n 's/^Version:\s*//p')\" = 2"
        check "/boot is ext3 BOOT on $P1, /boot/efi vfat EFI on $P2 (the ESP), label and GPT name each" \
            on root "test \"\$(findmnt -no SOURCE /boot)\" = /dev/$P1 && test \"\$(findmnt -no FSTYPE /boot)\" = ext3 &&
                     test \"\$(lsblk -dno LABEL /dev/$P1)\" = BOOT && test \"\$(lsblk -dno PARTLABEL /dev/$P1)\" = BOOT &&
                     test \"\$(findmnt -no SOURCE /boot/efi)\" = /dev/$P2 && test \"\$(findmnt -no FSTYPE /boot/efi)\" = vfat &&
                     test \"\$(lsblk -dno LABEL /dev/$P2)\" = EFI && test \"\$(lsblk -dno PARTLABEL /dev/$P2)\" = EFI &&
                     test \"\$(lsblk -dno PARTTYPE /dev/$P2)\" = c12a7328-f81f-11d2-ba4b-00a0c93ec93b"
        on root 'cat /etc/fstab; echo ===; cat /etc/crypttab; echo ===; for d in /dev/mapper/system-root /dev/'"$P1"' /dev/'"$P2"' /dev/'"$P3"'; do blkid -s UUID -o value $d; done' \
            >"$W/tabs.txt" 2>&1 || true
        check "fstab and crypttab are fllclean's, to the byte" python3 - "$W/tabs.txt" "$CRYPT" <<'PY'
import sys
text = open(sys.argv[1]).read()
fstab, crypttab, uuids = text.split("===\n")
sysid, bootid, efiid, cryptid = uuids.split()
want_fstab = ("UUID=%s         /               ext4            defaults,noatime        0  1\n" % sysid
              + "UUID=%s                /boot           ext3            defaults,noatime        0  2\n" % bootid
              + "UUID=%s                 /boot/efi       vfat            umask=007               0  0\n" % efiid)
want_crypttab = "%s\t\tUUID=%s\t\tnone    luks,discard\n" % (sys.argv[2], cryptid)
sys.exit(not (fstab == want_fstab and crypttab == want_crypttab))
PY
        check "GRUB: no cryptdevice= on the kernel's command line (cryptroot reads crypttab)" on root '! grep -q cryptdevice /proc/cmdline'
        check "the ESP: EFI/$EFI_ID's shim and GRUB" on root "test -s /boot/efi/EFI/$EFI_ID/shimx64.efi && test -s /boot/efi/EFI/$EFI_ID/grubx64.efi"
        check "no installer package left (calamares*, fll-*, *-livesettings, virt-what)" \
            on root '! dpkg-query -W -f "\${db:Status-Status} \${Package}\n" 2>/dev/null | grep -qE "^installed (.*calamares.*|fll-.*|.*-livesettings|virt-what)$"'
        check "SDDM: Plasma's Wayland session (Session=plasma), no state.conf" \
            on root 'grep -qx "Session=plasma" /etc/sddm.conf && test ! -e /var/lib/sddm/state.conf'
        check "the build's os-prober drop-in and policy-rc.d are gone; the live user's sudoers file too" \
            on root 'test ! -e /etc/default/grub.d/zz-bko-build-no-os-prober.cfg && test ! -e /usr/sbin/policy-rc.d && test ! -e /etc/sudoers.d/15_TUXEDO-OS'
        check "the user tester (sudo), its password in /root/tester-password (600); root locked; no live user tux" \
            on root 'id -nG tester | tr " " "\n" | grep -qx sudo && test "$(stat -c %a /root/tester-password)" = 600 &&
                     passwd -S root | grep -q "^root L" && ! id tux >/dev/null 2>&1'
        check "the passphrase is in no file of /etc, /root, /var/log or /boot" no_leak /etc /root /var/log /boot
        if [[ -n $GUEST ]]; then
            echo "== $GUEST: the guest's setup (guest-setup.log)"
            if ((${#fails[@]} == 0)); then
                set +e
                ON_TIMEOUT=1800 on root 'bash -s' <"$TUXEDO_GUEST_SETUP" >"$W/guest-setup.log" 2>&1
                rc=$?
                set -e
                check "the guest's setup ran (exit $rc)" test "$rc" = 0
                check "the passphrase is not in guest-setup.log" sh -c "! grep -qaF -f '$PASS' '$W/guest-setup.log'"
            fi
        else
            echo "== tuxedo: BackShot1's bs1-adopt, twice"
            adopt tuxedo
            on root "umount $B" || true
        fi
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        echo "  FAIL  the installed disk never answered on SSH (screen-tuxedo-*.png, typer-tuxedo.log)"
        fails+=(tuxedo-boot)
    fi
    vm_kill
fi
if [[ -n $GUEST ]]; then
    if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
    echo INSTALLED
    exit 0
fi

if ((${#fails[@]} == 0)); then
    echo "== tuxedo-drive: the disk and $BIG, nothing typed"
    t0=$SECONDS
    vm tuxedo-drive drive
    shots tuxedo-drive 20 35 50 80 120
    if wait_ssh root 300; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, nothing typed"
        booted tuxedo-drive
        on root "$MOUNT_BIG && bash $BS1/bs1-verify --unlock" >"$W/unlock-drive.txt" 2>&1 || true
        cat "$W/unlock-drive.txt"
        check "bs1-verify --unlock: UNLOCK=drive, $CRYPT drive" sh -c "grep -qx UNLOCK=drive '$W/unlock-drive.txt' && grep -qx '  $CRYPT drive' '$W/unlock-drive.txt'"
        on root "umount $B" || true
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the disk never answered on SSH with $BIG and nothing typed (screen-tuxedo-drive-*.png)"
        fails+=(tuxedo-drive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)); then
    echo "== tuxedo-nodrive: the disk alone, the passphrase typed after the keyscript's 30 s wait"
    t0=$SECONDS
    vm tuxedo-nodrive
    typer tuxedo-nodrive 60 75 90 110 140 170 210 250
    shots tuxedo-nodrive 20 45 70 100
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed"
        booted tuxedo-nodrive
        on root 'mkdir -p -m 700 /run/bs1-check' || true
        timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/ || true
        on root 'bash /run/bs1-check/bs1-verify --unlock' >"$W/unlock-nodrive.txt" 2>&1 || true
        cat "$W/unlock-nodrive.txt"
        check "bs1-verify --unlock: typed, not the drive (UNLOCK=attended, $CRYPT typed)" \
            sh -c "grep -qx UNLOCK=attended '$W/unlock-nodrive.txt' && grep -qx '  $CRYPT typed' '$W/unlock-nodrive.txt'"
        check "the passphrase is in no file of /etc, /root, /var/log or /boot" no_leak /etc /root /var/log /boot
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        echo "  FAIL  the disk alone never answered on SSH with the passphrase typed (screen-tuxedo-nodrive-*.png, typer-tuxedo-nodrive.log)"
        fails+=(tuxedo-nodrive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
# A pass deletes the bulk (and the copies of the keys on the fake drive).
rm -f "$W/$BIG.raw" "$INTERNAL" "$W/stick.qcow2" "$W/stick.img"
echo PASS
