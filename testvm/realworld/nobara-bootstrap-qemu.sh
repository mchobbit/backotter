#!/usr/bin/env bash
# Rehearse nobara-bootstrap.sh end to end in QEMU: the rescue stick installs
# Nobara 44 onto a blank NVMe disk the way Nobara's Calamares does "Erase
# disk" with "Encrypt system" (its default: ext4 with LVM in LUKS2, a plain
# ext4 /boot), from the ISO on a fake mybig512, then that disk boots through
# the ESP's fallback shim (fbx64 makes the Fedora NVRAM entry), its
# passphrase typed on the keyboard; then BackShot1's bs1-adopt, whose family
# S (bs1-luks: dracut with systemd, the drive's key in crypttab's key field,
# keyfile-timeout=30s) makes it unlock from that drive.  On a KVM host
# (nothing of the install needs the network):
#
#   nobara-bootstrap-qemu.sh [--fs ext4|btrfs] [--swap suspend|file] TEST_IMG ISO WORK_DIR [PORT]
#
# --fs and --swap are nobara-bootstrap.sh's (the installer's file system and
# swap drop-downs; --swap file only with btrfs), passed through to it.
# Without them (or with --fs ext4) the rehearsal is the one below, the
# bootstrap's command line as before.  With --fs btrfs the layout checks are
# the btrfs layout's (docs/design/nobara.md, "The btrfs layout"), in the
# LVM ones' place:
#
#            the GPT: EFI and boot as below, then root (LUKS2, type 0fc63daf,
#            4096-byte sectors), and with --swap suspend p4 (no GPT name,
#            type 0657fd6d, swap labelled swap), with file no p4; p3 (and
#            p4) of the plan's sizes (bootstrap.log's "plan: btrfs" line);
#            no LVM (no PV, no LV, no nobara_reserve, no
#            90-nobara-lvm.conf); / and /home the subvolumes /@ and /@home
#            of the unlabelled btrfs on luks-<UUID> (compress=zstd:1), the
#            top level's subvolumes exactly @, @home (and @swap with file);
#            the swap in use p4, or /swap/swapfile in @swap (512 MiB, mode
#            600, chattr C); fstab's /dev/mapper/luks-<UUID> subvol= lines,
#            pass 0, the swap's line, /tmp on a tmpfs as the disk's
#            rotational says; crypttab's padded luks,discard,x-initrd.attach
#            line; calamares-luks.conf; GRUB's rd.luks words with resume=
#            for p4 (none with file), and root=UUID= rootflags=subvol=@ on
#            /proc/cmdline; storage.json {"fs": "btrfs"}.  The adopt's
#            checks take crypttab's padded line and no 90-nobara-lvm.conf
#            (the record is the same: family S, dracut), and the later
#            boots check / is @ on luks-<UUID>.
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO Nobara-44-Desktop-2026-12-04.iso (in
# /bkoscratch/rebuild-inputs/nobara44/ on cinqcent; its sha256 is checked by
# nobara-bootstrap.sh).  Everything is written in WORK_DIR: the stick's copy
# (with a fresh key added by stick/add-ssh-key.sh), a 128 GiB NVMe disk
# (serial BKONOBTEST; the installer's LVM plan refuses a disk under about 98
# GiB: root 40 GiB at least, the rollback reserve 105% of it, home 4 GiB),
# a fake mybig512 (USB, GPT, one 12 GiB XFS partition labelled mybig512, as
# the Thinkpad's), OVMF's variables, keys, console logs.  The drive is
# staged over SSH as mybig512 is: the ISO and the script in
# backshot1/nobara/, the keys in backshot1/keys/ with a fresh
# disk-passphrase (24 lower-case letters and digits, which QEMU's sendkey
# names as themselves; no final newline, as BackShot1 keeps it).  The
# firmware is OVMF's Secure Boot build with an empty store, so Secure Boot is
# off but supported, as on the Thinkpad.  8 GiB of RAM (MemTotal under 8
# GiB: the installer's swap is 8 GiB x 1.1).  Four boots:
#
#   rescue   the stick, the blank disk and the drive: nobara-bootstrap.sh;
#            then the teardown: nothing of the disk or /run/bko-nobara still
#            mounted, in any process's mount namespace, no LUKS mapping or
#            nobara_* volume left, no loop device left on the ISO or its
#            squashfs, the drive unmounts; the NVRAM as the installer's
#            efibootmgr call left it is recorded (efibootmgr-rescue.txt:
#            its -d carries grub2-probe's newline, so likely no entry)
#   nobara   the disk and the drive, the passphrase typed blind
#            (omarchy/type-luks-passphrase.py: systemd-cryptsetup asks behind
#            Plymouth; the typing starts at 45 s, after GRUB's 5 s menu)
#            until root's SSH answers with the fixed host key; then the boot
#            finished with no failed unit, fbx64's entry for
#            \EFI\fedora\shimx64.efi first in BootOrder (this guest has no
#            TPM, so fbx64 starts that entry itself without a reset and
#            BootCurrent stays on OVMF's own NVMe option; the later boots
#            check BootCurrent), and the installer's
#            layout: GPT names EFI, boot and "Nobara LVM (system, home,
#            rollback)", the ESP vfat with no label, /boot ext4 with no
#            label, LUKS2 with 4096-byte sectors opened as luks-<UUID>, the
#            VG nobara_<12 hex> on it with root, home, swap and
#            nobara_reserve (read-only, tagged nobara.rollback.reserve) of
#            the plan's sizes (bootstrap.log's plan line), / and /home ext4
#            nobara_root and nobara_home, the swap volume in use; fstab's
#            UUID= lines with the mount module's options and no /tmp line;
#            crypttab's luks,discard,x-initrd.attach line; no
#            /crypto_keyfile.bin; 90-nobara-lvm.conf; GRUB's defaults
#            (GRUB_DISTRIBUTOR 'Nobara', GRUB_DEFAULT 'saved', the rd.luks
#            words); the ESP's stub grub.cfg searching for /boot's UUID; no
#            calamares; the user tester (wheel); sshd and avahi enabled.
#            Then BackShot1's scripts staged on the drive as `backshot1
#            stage` does (bs1.conf: nobtest, BKONOBTEST, mybig512); bs1-adopt
#            (sshd -T lets root in by key; the record family S, dracut,
#            luks-<UUID>:<UUID>:S, the key on mybig512's XFS; crypttab's line
#            with the drive's key and keyfile-timeout=30s; the installer's
#            file kept for --luks-off; rd.luks.options=<UUID> gone from
#            /etc/default/grub, /etc/kernel/cmdline, every BLS entry and
#            90-nobara-lvm.conf, rd.luks.uuid kept, the installer's GRUB
#            defaults kept for --luks-off; the remade initramfs has that
#            crypttab and no rd.luks.options in etc/cmdline.d); bs1-adopt
#            again (nothing changed or remade); the passphrase in neither
#            log.
#   nobara-drive    the disk and the drive, nothing typed: it answers, its
#                   /proc/cmdline has no rd.luks.options, and bs1-verify
#                   --unlock says UNLOCK=drive
#   nobara-nodrive  the disk alone: the passphrase typed after
#                   keyfile-timeout's 30 s, bs1-verify --unlock (from a copy
#                   in /run) says it was typed; the passphrase in no file of
#                   /etc, /root, /var/log or /boot
#
# The drive and nodrive boots check again that the boot finished with no
# failed unit, / on LVM on /dev/mapper/luks-<UUID>, and the firmware booted
# \EFI\fedora\shimx64.efi.  Keys typed after the volume opened land in the
# Tessel greeter.
#
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR instead: a
# cool disk, as cmp-run.sh's "!" does, where a small host's RAM disk can't
# hold the install.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it
# isn't ../../stick's (a rebuild's fixed copy of testvm/ has no stick/
# beside it).
#
# NOBARA_GUEST=NAME, for testvm/make-nobara.sh (a rehearsal never sets it),
# installs the test guest NAME: the rescue boot as above, its checks made,
# with the host name NAME, the same 128 GiB disk on virtio (vda, the same
# serial: the farm's bus; the installer's plan refuses a disk under about
# 98 GiB) and OVMF without Secure Boot (vm-run --no-secure-boot's
# firmware, on the same variable store); then the nobara boot alone (the
# disk only, first in the boot order: that firmware's NVRAM has its "EFI
# Internal Shell" before the disk's own option; the passphrase typed), its
# checks made (the partitions are
# vda1 to vda3), and, in BackShot1's adopt's place, the script
# NOBARA_GUEST_SETUP=FILE run as root on it (bash -s, its output in
# WORK_DIR/guest-setup.log), which makes the later boots ask for the
# passphrase on the serial console.  No drive or nodrive boot.  --fs and
# --swap work here as in a rehearsal (make-nobara.sh passes them for its
# btrfs guests nobara44btrfs and nobara44btrfsfile, none for nobara44).  Prints
# INSTALLED in PASS's place; WORK_DIR/keys (id_ed25519, disk-passphrase),
# WORK_DIR/vars.fd and DISK_DIR/internal.qcow2 are then the guest's.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
USAGE="usage: nobara-bootstrap-qemu.sh [--fs ext4|btrfs] [--swap suspend|file] TEST_IMG ISO WORK_DIR [PORT]"
# The layout options, as nobara-bootstrap.sh takes them (and refuses them).
FS=ext4 SWAP=suspend
while [[ $# -gt 0 && $1 == --* ]]; do
    case $1 in
    --fs) [[ $# -ge 2 ]] || { echo "$USAGE" >&2; exit 2; }; FS=$2; shift 2 ;;
    --swap) [[ $# -ge 2 ]] || { echo "$USAGE" >&2; exit 2; }; SWAP=$2; shift 2 ;;
    *) echo "$USAGE" >&2; exit 2 ;;
    esac
done
[[ $FS == ext4 || $FS == btrfs ]] || { echo "nobara-bootstrap-qemu: --fs takes ext4 or btrfs, not \"$FS\"" >&2; exit 2; }
[[ $SWAP == suspend || $SWAP == file ]] || { echo "nobara-bootstrap-qemu: --swap takes suspend or file, not \"$SWAP\"" >&2; exit 2; }
[[ $FS == btrfs || $SWAP == suspend ]] || { echo "nobara-bootstrap-qemu: --swap $SWAP is for --fs btrfs" >&2; exit 2; }
IMG=${1:?$USAGE}
ISO=${2:?$USAGE}
W=${3:?$USAGE}
PORT=${4:-3014}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKONOBTEST HOST=nobtest
GUEST=${NOBARA_GUEST:-}         # a guest's install (above)
TDEV=nvme0n1 PS=p SIZE=128G     # the target disk, and its partitions' infix (nvme0n1p1)
if [[ -n $GUEST ]]; then
    [[ -n ${NOBARA_GUEST_SETUP:-} && -s $NOBARA_GUEST_SETUP ]] ||
        { echo "nobara-bootstrap-qemu: NOBARA_GUEST needs NOBARA_GUEST_SETUP, the guest's setup script" >&2; exit 2; }
    HOST=$GUEST TDEV=vda PS=
fi
BIG=mybig512                   # bs1.conf's BACKUP_LABEL, as the Thinkpad's (thinkpad.conf)
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/nobara
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "nobara-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi hold xcheck zimaos"
# The record's fields as the rehearsal prints them (REC_FIELDS, run on the
# guest after sourcing /etc/backshot1/luks-unlock), and what bs1-adopt must
# have written for UUID (want_record): family S, dracut, the key on the
# drive's XFS.
REC_FIELDS='echo "family=$family generator=$generator volumes=$volumes label=$label path=$path fstype=$fstype"'
want_record() { echo "family=S generator=dracut volumes=luks-$1:$1:S label=$BIG path=/backshot1/keys/disk-passphrase fstype=xfs"; }
# want_crypttab_re UUID: crypttab's line after bs1-adopt, as an extended
# regex: the installer's "luks-UUID UUID=UUID none luks,discard,x-initrd.attach"
# with the drive's key in the key field and keyfile-timeout=30s last of its
# options, tab-separated as bs1-luks's lk_tab_edit writes it.
want_crypttab_re() { printf '^luks-%s\tUUID=%s\t/backshot1/keys/disk-passphrase:LABEL=%s\tluks,discard,x-initrd.attach,keyfile-timeout=30s$' "$1" "$1" "$BIG"; }
# The layout's words: BOOTSTRAP_ARGS, what nobara-bootstrap.sh is told
# before SERIAL (nothing for ext4, its default: the command line as before
# --fs); with btrfs, nobara-bootstrap.sh's BTRFS_OPTS and BTRFS_SWAP_OPTS
# (mount.conf's), SWAPFILE_B (the fstab module's 512 MiB) and SUBVOLS, the
# top level's subvolumes (mount.conf's btrfsSubvolumes).
BOOTSTRAP_ARGS=
if [[ $FS == btrfs ]]; then
    BOOTSTRAP_ARGS="--fs btrfs --swap $SWAP "
    BTRFS_OPTS=defaults,relatime,compress=zstd:1,discard=async,X-fstrim.notrim,x-systemd.device-timeout=0
    BTRFS_SWAP_OPTS=defaults,relatime,discard=async,X-fstrim.notrim
    SWAPFILE_B=$((512 * 1048576))
    SUBVOLS="@ @home"
    [[ $SWAP != file ]] || SUBVOLS="@ @home @swap"
fi
# btrfs_plan LOG: the btrfs plan line's partitions, "p3 BYTES" and with the
# swap partition "p4 BYTES" after it (nobara-bootstrap.sh prints the root
# partition's bytes, and the swap partition's: last usable - root's end).
btrfs_plan() {
    sed -n -e 's/^plan: btrfs root partition \([0-9]*\) B, swap partition \([0-9]*\) B.*/p3 \1 p4 \2/p' \
        -e 's/^plan: btrfs root partition \([0-9]*\) B, swap file .*/p3 \1/p' \
        -e 's/^plan: btrfs root partition \([0-9]*\) B, swap none .*/p3 \1/p' "$1"
}

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
for t in qemu-system-x86_64 qemu-img sfdisk mkfs.xfs ssh-keygen openssl python3; do command -v $t >/dev/null || die "no $t"; done
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C nobara-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@nobara-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'nobara-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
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
      -o HostKeyAlias=nobara-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=nobara-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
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
    # the Thinkpad); a guest's: virtio, and vm-run --no-secure-boot's.
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    if [[ -n $GUEST ]]; then
        d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "virtio-blk-pci,drive=internal,serial=$SERIAL")
        fw=(-machine q35 -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd")
        # The installed disk first (bootindex), past the rescue boot: the
        # installer's efibootmgr call made no entry, and that firmware's
        # NVRAM after the rescue boot is UiApp, the stick, then "EFI
        # Internal Shell" (the Secure Boot build has no shell), with the
        # disk's own option (EFI/BOOT/BOOTX64.EFI: shim, whose fbx64 makes
        # Fedora's entry) appended after them: without a bootindex the
        # firmware starts the shell, which never boots on.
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
# shots NAME SECONDS...: one after each (in the background).  rhgb's
# Plymouth says nothing on the serial port.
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
# firmware_boots NAME: what OVMF's boot manager loaded and started, and
# what failed, from NAME's serial console (for a boot that never answered).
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
[[ $FS == ext4 ]] || echo "  the installer's btrfs layout: nobara-bootstrap.sh $BOOTSTRAP_ARGS..."
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
# The drive staged as mybig512 is (backshot1/README.md; docs/design/nobara.md,
# "Real run"): the script and the ISO in backshot1/nobara/, the keys in
# backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/nobara-bootstrap.sh" "$P/nobara-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/nobara-bootstrap.sh ${BOOTSTRAP_ARGS}$SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  nobara-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^(copy took|plan:)' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "nobara-bootstrap.sh ran to the end" grep -qx BKO-NOBARA-INSTALL-OK "$W/bootstrap.log"
check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|/dev/mapper/(luks-|nobara_)'"
check "no LUKS mapping or nobara_* volume is left" on backotter "! ls /dev/mapper | grep -qE '^(luks-|nobara_)'"
check "nothing of the bootstrap's /run/bko-nobara is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-nobara' && ! test -e /run/bko-nobara"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-nobara /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-nobara|squashfs.img\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
echo "  NVRAM after the installer's efibootmgr call (efibootmgr-rescue.txt):"
grep -E '^(BootNext|BootOrder):' "$W/efibootmgr-rescue.txt" | sed 's/^/        /' || true
grep -iE 'fedora|calamares-root' "$W/efibootmgr-rescue.txt" | sed 's/^/        /' || echo "        no fedora entry (the installer's -d carried grub2-probe's newline)"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

PLAN=$(sed -n 's/^plan: root=\([0-9]*\) home=\([0-9]*\) reserve=\([0-9]*\) swap=\([0-9]*\) .*/root \1 home \2 nobara_reserve \3 swap \4/p' "$W/bootstrap.log")
BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/systemd/sleep.conf.d/* /root/.ssh/authorized_keys 2>&1'
LUKS_FILES='sha256sum /etc/crypttab /boot/initramfs-* /etc/dracut.conf.d/* /etc/default/grub /etc/kernel/cmdline /boot/loader/entries/* /boot/grub2/grubenv /etc/backshot1/luks-unlock /etc/backshot1/orig/* 2>&1'
LUKS_PART="lsblk -lnpo NAME,PARTLABEL /dev/$TDEV | awk '/Nobara LVM/ { print \$1 }'"
if [[ $FS == btrfs ]]; then
    # The partitions' sizes the plan line gave, and the LUKS partition by
    # its GPT name (layoutApply's root).
    PLAN=$(btrfs_plan "$W/bootstrap.log")
    LUKS_PART="lsblk -lnpo NAME,PARTLABEL /dev/$TDEV | awk '\$2 == \"root\" { print \$1 }'"
fi
uuid=
# adopt_ext4 (adopt's checks of what bs1-adopt made of the installer's
# default layout's files; its lines are the rehearsal's of before --fs, to
# the byte): nobaralvm's single-spaced crypttab line kept for --luks-off,
# rd.luks.options off 90-nobara-lvm.conf too, and the initramfs's
# etc/cmdline.d/01-default.conf (90-nobara-lvm.conf's kernel_cmdline).
adopt_ext4() {
    check "the installer's crypttab kept for --luks-off" \
        on root "grep -v '^#' /etc/backshot1/orig/%etc%crypttab | grep -qxF 'luks-$uuid UUID=$uuid none luks,discard,x-initrd.attach'"
    on root 'lsinitrd -f etc/crypttab "/boot/initramfs-$(uname -r).img"' >"$W/initramfs-crypttab.txt" 2>&1 || true
    check "the remade initramfs has that crypttab" grep -qE "^luks-${uuid}[[:space:]]+(UUID=|/dev/disk/by-uuid/)${uuid}[[:space:]]+/backshot1/keys/disk-passphrase:LABEL=$BIG" "$W/initramfs-crypttab.txt"
    # rd.luks.options=<UUID> (which would override crypttab's options) off
    # every command line the next boot or a restore's grub2-mkconfig and
    # kernel-install read; rd.luks.uuid stays.
    check "rd.luks.options=<UUID> gone from /etc/default/grub, /etc/kernel/cmdline, every BLS entry and 90-nobara-lvm.conf; rd.luks.uuid kept" \
        on root "f='/etc/default/grub /etc/kernel/cmdline /etc/dracut.conf.d/90-nobara-lvm.conf'; ls /boot/loader/entries/*.conf >/dev/null &&
                 ! grep -q 'rd.luks.options=$uuid' \$f /boot/loader/entries/*.conf &&
                 for e in \$f /boot/loader/entries/*.conf; do grep -q 'rd.luks.uuid=$uuid' \$e || exit 1; done"
    check "the installer's GRUB defaults kept for --luks-off" \
        on root "grep -q '^GRUB_CMDLINE_LINUX_DEFAULT=.* rd.luks.options=$uuid=discard,x-initrd.attach ' /etc/backshot1/orig/%etc%default%grub"
    # 90-nobara-lvm.conf's kernel_cmdline, baked into the initramfs: dracut
    # reads it, systemd-cryptsetup-generator reads /proc/cmdline.
    on root 'lsinitrd -f etc/cmdline.d/01-default.conf "/boot/initramfs-$(uname -r).img"' >"$W/initramfs-cmdline.txt" 2>&1 || true
    echo "  the initramfs's etc/cmdline.d/01-default.conf: $(tr '\n' ' ' <"$W/initramfs-cmdline.txt")"
    check "the initramfs's etc/cmdline.d/01-default.conf has rd.luks.uuid=<UUID> and no rd.luks.options" \
        sh -c "grep -q 'rd.luks.uuid=$uuid' '$W/initramfs-cmdline.txt' && ! grep -q rd.luks.options '$W/initramfs-cmdline.txt'"
}
# adopt_btrfs: the same for --fs btrfs.  The installer's crypttab line is
# the fstab module's padded one (no nobaralvm rewrite); there is no
# 90-nobara-lvm.conf and no kernel_cmdline in dracut's configuration, so
# no etc/cmdline.d file of the initramfs may carry rd.luks.options;
# grub2-mkconfig's root=UUID= and rootflags=subvol=@ stay on
# /etc/kernel/cmdline and the running kernel's entry.
adopt_btrfs() {
    check "the installer's crypttab kept for --luks-off (the fstab module's padded line)" \
        on root "grep -v '^#' /etc/backshot1/orig/%etc%crypttab | grep -qxF '$(btrfs_crypttab_line "$uuid")'"
    on root 'lsinitrd -f etc/crypttab "/boot/initramfs-$(uname -r).img"' >"$W/initramfs-crypttab.txt" 2>&1 || true
    check "the remade initramfs has that crypttab" grep -qE "^luks-${uuid}[[:space:]]+(UUID=|/dev/disk/by-uuid/)${uuid}[[:space:]]+/backshot1/keys/disk-passphrase:LABEL=$BIG" "$W/initramfs-crypttab.txt"
    check "rd.luks.options=<UUID> gone from /etc/default/grub, /etc/kernel/cmdline and every BLS entry; rd.luks.uuid kept; no 90-nobara-lvm.conf" \
        on root "f='/etc/default/grub /etc/kernel/cmdline'; ls /boot/loader/entries/*.conf >/dev/null && test ! -e /etc/dracut.conf.d/90-nobara-lvm.conf &&
                 ! grep -q 'rd.luks.options=$uuid' \$f /boot/loader/entries/*.conf &&
                 for e in \$f /boot/loader/entries/*.conf; do grep -q 'rd.luks.uuid=$uuid' \$e || exit 1; done"
    check "root=UUID= and rootflags=subvol=@ kept on /etc/kernel/cmdline and the running kernel's entry" \
        on root "for e in /etc/kernel/cmdline /boot/loader/entries/*-\$(uname -r).conf; do
                     tr ' ' '\n' <\$e | grep -qx 'rootflags=subvol=@' && tr ' ' '\n' <\$e | grep -qE '^root=UUID=[0-9a-f-]{36}\$' || exit 1; done"
    check "the installer's GRUB defaults kept for --luks-off" \
        on root "grep -q '^GRUB_CMDLINE_LINUX_DEFAULT=.* rd.luks.options=$uuid=discard,x-initrd.attach ' /etc/backshot1/orig/%etc%default%grub"
    on root 'i="/boot/initramfs-$(uname -r).img"; for f in $(lsinitrd "$i" | awk "\$NF ~ /^etc\/cmdline\.d\// { print \$NF }"); do echo "$f: $(lsinitrd -f "$f" "$i" | tr "\n" " ")"; done' \
        >"$W/initramfs-cmdline.txt" 2>&1 || true
    echo "  the initramfs's etc/cmdline.d: $(tr '\n' ' ' <"$W/initramfs-cmdline.txt")"
    check "no etc/cmdline.d file of the initramfs has rd.luks.options" sh -c "! grep -q rd.luks.options '$W/initramfs-cmdline.txt'"
}
# adopt NAME: BackShot1 staged on the drive, as `backshot1 stage` does on
# mybig512 (the keys are there already, from the rescue boot), then
# bs1-adopt twice.  Sets uuid, the root volume's LUKS UUID.
adopt() {
    local n=$1 names=() rc x f0=${#fails[@]}
    uuid=$(on root "cryptsetup luksUUID \$($LUKS_PART)" || true)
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
    check "crypttab: luks-<UUID>'s line, its only one, the drive's key and keyfile-timeout=30s" \
        sh -c 'test "$(grep -cv "^#" "$1")" = 1 && grep -qE "$2" "$1"' sh "$W/crypttab.adopted" "$(want_crypttab_re "$uuid")"
    "adopt_$FS"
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

# booted NAME: a later boot's checks (facts in WORK_DIR/NAME-facts.txt).
booted() {
    local n=$1 cur
    ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/$n-state.txt" 2>&1 || true
    on root 'systemctl --failed --no-legend --plain' >"$W/$n-failed.txt" 2>&1 || true
    on root 'efibootmgr -v | grep -Ev "^ +(dp|data):"; findmnt -R /; cat /etc/crypttab /proc/cmdline' >"$W/$n-facts.txt" 2>&1 || true
    check "the boot finished: $(cat "$W/$n-state.txt")" grep -qxE 'running|degraded' "$W/$n-state.txt"
    check "no unit failed: $(tr '\n' ' ' <"$W/$n-failed.txt")" test ! -s "$W/$n-failed.txt"
    if [[ $FS == btrfs ]]; then
        check "/ is /@ of the btrfs on /dev/mapper/luks-$uuid (crypt)" \
            on root "test \"\$(findmnt -nvo SOURCE /)\" = /dev/mapper/luks-$uuid && test \"\$(findmnt -no FSROOT /)\" = /@ &&
                     test \"\$(lsblk -dnro TYPE /dev/mapper/luks-$uuid)\" = crypt"
    else
        check "/ is LVM on /dev/mapper/luks-$uuid" on root "lsblk -snrpo NAME,TYPE \"\$(findmnt -no SOURCE /)\" | grep -qx '/dev/mapper/luks-$uuid crypt'"
    fi
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, \\EFI\\fedora\\shimx64.efi" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qi 'EFI.fedora.shimx64.efi'"
}

# layout_ext4: the nobara boot's checks of the installer's default layout
# (LVM in LUKS2).  Its lines are the rehearsal's of before --fs, to the byte
# (their indentation too, so the commands sent are the same).
layout_ext4() {
        check "the GPT: EFI (vfat, no label), boot (ext4, no label), \"Nobara LVM (system, home, rollback)\" (LUKS2, type 0fc63daf, 4096-byte sectors)" \
            on root "d=/dev/$TDEV; e=\$(findmnt -no SOURCE /boot/efi); b=\$(findmnt -no SOURCE /boot); p=\$($LUKS_PART);
                     test \"\$e\" = \${d}${PS}1 && test \"\$b\" = \${d}${PS}2 && test \"\$p\" = \${d}${PS}3 &&
                     test \"\$(lsblk -no PARTLABEL \$e)\" = EFI && test \"\$(lsblk -no FSTYPE \$e)\" = vfat && test -z \"\$(lsblk -no LABEL \$e)\" &&
                     test \"\$(lsblk -no PARTLABEL \$b)\" = boot && test \"\$(lsblk -no FSTYPE \$b)\" = ext4 && test -z \"\$(lsblk -no LABEL \$b)\" &&
                     test \"\$(lsblk -dno PARTTYPE \$p)\" = 0fc63daf-8483-4772-8e79-3d69d8477de4 &&
                     test \"\$(cryptsetup luksDump \$p | sed -n 's/^Version:\s*//p')\" = 2 &&
                     cryptsetup luksDump \$p | grep -qE '^\s+sector: 4096 \[bytes\]' && test -e /dev/mapper/luks-\$(cryptsetup luksUUID \$p)"
        check "the ESP starts at 2 MiB and is 600 MiB, /boot 2 GiB" \
            on root "d=/sys/class/block/${TDEV}; test \$(cat \${d}/${TDEV}${PS}1/start) = 4096 && test \$(cat \${d}/${TDEV}${PS}1/size) = 1228800 &&
                     test \$(cat \${d}/${TDEV}${PS}2/start) = 1232896 && test \$(cat \${d}/${TDEV}${PS}2/size) = 4194304 && test \$(cat \${d}/${TDEV}${PS}3/start) = 5427200"
        check "the VG nobara_<12 hex> on luks-<UUID>: root, home, swap, nobara_reserve (read-only, tagged nobara.rollback.reserve)" \
            on root 'vg=$(lvs --noheadings -o vg_name "$(findmnt -no SOURCE /)" | tr -d " "); echo "$vg" | grep -qxE "nobara_[0-9a-f]{12}" &&
                     test "$(lvs --noheadings -o lv_name "$vg" | tr -d " " | sort | tr "\n" " ")" = "home nobara_reserve root swap " &&
                     lvs --noheadings -o lv_attr "$vg/nobara_reserve" | tr -d " " | grep -q "^-r" &&
                     test "$(lvs --noheadings -o lv_tags "$vg/nobara_reserve" | tr -d " ")" = nobara.rollback.reserve &&
                     pvs --noheadings -o pv_name -S "vg_name=$vg" | tr -d " " | grep -qE "^/dev/mapper/luks-[0-9a-f-]{36}$"'
        on root 'vg=$(lvs --noheadings -o vg_name "$(findmnt -no SOURCE /)" | tr -d " "); for l in root home nobara_reserve swap; do echo "$l $(lvs --noheadings --units b --nosuffix -o lv_size "$vg/$l" | tr -d " ")"; done' \
            >"$W/lv-sizes.txt" 2>&1 || true
        check "the volumes have the plan's sizes ($PLAN)" test "$(tr '\n' ' ' <"$W/lv-sizes.txt")" = "$PLAN "
        check "/ and /home are ext4 nobara_root and nobara_home; the swap volume is the swap in use" \
            on root 'test "$(findmnt -no FSTYPE /)" = ext4 && test "$(findmnt -no FSTYPE /home)" = ext4 &&
                     test "$(blkid -s LABEL -o value "$(findmnt -no SOURCE /)")" = nobara_root &&
                     test "$(blkid -s LABEL -o value "$(findmnt -no SOURCE /home)")" = nobara_home &&
                     vg=$(lvs --noheadings -o vg_name "$(findmnt -no SOURCE /)" | tr -d " ");
                     swapon --show=NAME --noheadings --raw | xargs -r -n1 readlink -f | grep -qxF "$(readlink -f /dev/$vg/swap)"'
        check "fstab: UUID= lines with the mount module's options, swap, no /tmp line" \
            on root 'grep -qE "^UUID=\S+ +/boot/efi +vfat +defaults,relatime,umask=0077 +0 2$" /etc/fstab &&
                     grep -qE "^UUID=\S+ +/boot +ext4 +defaults,relatime,nodiscard +0 2$" /etc/fstab &&
                     grep -qE "^UUID=\S+ +/ +ext4 +defaults,relatime,nodiscard +0 1$" /etc/fstab &&
                     grep -qE "^UUID=\S+ +/home +ext4 +defaults,relatime,nodiscard +0 2$" /etc/fstab &&
                     grep -qE "^UUID=\S+ +swap +swap +defaults +0 0$" /etc/fstab && ! grep -q "^tmpfs" /etc/fstab && test "$(grep -cv "^#" /etc/fstab)" = 5'
        check "crypttab: luks-<UUID> UUID=<UUID> none luks,discard,x-initrd.attach; no /crypto_keyfile.bin; 90-nobara-lvm.conf" \
            on root 'test "$(grep -cv "^#" /etc/crypttab)" = 1 && grep -v "^#" /etc/crypttab | grep -qxE "luks-([0-9a-f-]{36}) UUID=\1 none luks,discard,x-initrd.attach" &&
                     test ! -e /crypto_keyfile.bin && grep -q "^add_dracutmodules+=\" lvm crypt systemd-cryptsetup \"$" /etc/dracut.conf.d/90-nobara-lvm.conf &&
                     test -s /etc/lvm/devices/system.devices'
        check "GRUB: GRUB_DISTRIBUTOR 'Nobara', GRUB_DEFAULT 'saved', the rd.luks words and resume=; no GRUB_ENABLE_CRYPTODISK" \
            on root 'grep -qx "GRUB_DISTRIBUTOR=.Nobara." /etc/default/grub && grep -qx "GRUB_DEFAULT=.saved." /etc/default/grub &&
                     grep -qE "^GRUB_CMDLINE_LINUX_DEFAULT=.quiet rhgb rd.lvm.lv=nobara_[0-9a-f]{12}/root rd.lvm.lv=nobara_[0-9a-f]{12}/swap rd.luks.uuid=[0-9a-f-]{36} rd.luks.options=[0-9a-f-]{36}=discard,x-initrd.attach splash resume=UUID=[0-9a-f-]{36}.$" /etc/default/grub &&
                     ! grep -q ENABLE_CRYPTODISK /etc/default/grub'
        check "the ESP: EFI/fedora's shim and GRUB, its stub grub.cfg searching for /boot; EFI/BOOT/BOOTX64.EFI" \
            on root 'e=/boot/efi/EFI; for f in fedora/shimx64.efi fedora/grubx64.efi BOOT/BOOTX64.EFI; do test -s $e/$f || exit 1; done;
                     head -n 1 $e/fedora/grub.cfg | grep -qx "search --no-floppy --fs-uuid --set=dev $(findmnt -no UUID /boot)"'
        check "no calamares; offline.json and storage.json; /etc/nobara/newinstall" \
            on root '! rpm -q calamares >/dev/null 2>&1 && grep -q "\"require_offline_recovery\": true" /etc/nobara-updater/offline.json &&
                     grep -q "\"fs\": \"ext4\"" /etc/nobara-updater/storage.json && test "$(cat /etc/nobara/newinstall)" = yes'
}

# The btrfs layout's files as the rehearsal wants them, from what the
# installed system says (pure functions: the unit tests feed them
# nobara-bootstrap.sh's own fstab_btrfs_text, crypttab_text and
# grub_default_text).
# btrfs_crypttab_line LUKS_UUID: the fstab module's padded crypttab line
# (print_crypttab_line's "{:21} {:<45} {} {}"), which nothing rewrites.
btrfs_crypttab_line() { printf '%-21s %-45s %s %s' "luks-$1" "UUID=$1" none luks,discard,x-initrd.attach; }
# btrfs_fstab_ok FSTAB LUKS_UUID SWAP_UUID ROTATIONAL: FSTAB is the btrfs
# choice's: the ESP and /boot by UUID=, a /dev/mapper/luks-LUKS_UUID line
# per subvolume (subvol=/@,BTRFS_OPTS; pass 0), the swap partition's UUID=
# line (SWAP_UUID), or with --swap file /@swap's and /swap/swapfile's, a
# tmpfs on /tmp exactly when the disk's queue/rotational (ROTATIONAL) is
# 0, each once, and no other line.
btrfs_fstab_ok() {
    local m="/dev/mapper/luks-$2" res r n
    res=("^UUID=[^ ]+ +/boot/efi +vfat +defaults,relatime,umask=0077 +0 2\$"
         "^UUID=[^ ]+ +/boot +ext4 +defaults,relatime,nodiscard +0 2\$"
         "^$m +/ +btrfs +subvol=/@,$BTRFS_OPTS +0 0\$"
         "^$m +/home +btrfs +subvol=/@home,$BTRFS_OPTS +0 0\$")
    if [[ $SWAP == file ]]; then
        res+=("^$m +/swap +btrfs +subvol=/@swap,$BTRFS_SWAP_OPTS +0 0\$" "^/swap/swapfile +swap +swap +defaults +0 0\$")
    else
        res+=("^UUID=$3 +swap +swap +defaults +0 0\$")
    fi
    [[ $4 != 0 ]] || res+=("^tmpfs +/tmp +tmpfs +defaults,relatime,mode=1777 +0 0\$")
    for r in "${res[@]}"; do
        n=$(grep -cE "$r" "$1") || true
        [[ $n == 1 ]] || { echo "        $n lines match $r"; return 1; }
    done
    n=$(grep -cv '^#' "$1") || true
    [[ $n == "${#res[@]}" ]] || { echo "        $n lines, not ${#res[@]}"; return 1; }
}
# btrfs_grub_ok DEFAULT_GRUB LUKS_UUID SWAP_UUID: grubcfg's
# /etc/default/grub for btrfs: the distributor, GRUB_DEFAULT saved, the
# rd.luks words, resume= for the swap partition (SWAP_UUID; none for a
# swap file), no GRUB_ENABLE_CRYPTODISK (/boot isn't encrypted).
btrfs_grub_ok() {
    local cmd="quiet rhgb rd.luks.uuid=$2 rd.luks.options=$2=discard,x-initrd.attach splash"
    [[ -z $3 ]] || cmd="$cmd resume=UUID=$3"
    grep -qx "GRUB_DISTRIBUTOR=.Nobara." "$1" && grep -qx "GRUB_DEFAULT=.saved." "$1" &&
        grep -qx "GRUB_CMDLINE_LINUX_DEFAULT=.$cmd." "$1" && ! grep -q ENABLE_CRYPTODISK "$1"
}
# has_words FILE WORD...: each WORD a whole word of FILE (a command line).
has_words() {
    local f=$1 w
    shift
    for w in "$@"; do tr ' ' '\n' <"$f" | grep -qxF -- "$w" || { echo "        no $w"; return 1; }; done
}
# layout_btrfs: the nobara boot's layout checks for --fs btrfs
# (docs/design/nobara.md, "The btrfs layout"), in layout_ext4's place.
layout_btrfs() {
    local u b s4='' rot r='' s='' want p4=" and no p4 (a swap file)" np=3
    [[ $SWAP == file ]] || p4=", p4 (no GPT name, type 0657fd6d, swap labelled swap)" np=4
    check "the GPT: EFI (vfat, no label), boot (ext4, no label), root (LUKS2, type 0fc63daf, 4096-byte sectors)$p4" \
        on root "d=/dev/$TDEV; e=\$(findmnt -no SOURCE /boot/efi); b=\$(findmnt -no SOURCE /boot); p=\$($LUKS_PART);
                 test \"\$e\" = \${d}${PS}1 && test \"\$b\" = \${d}${PS}2 && test \"\$p\" = \${d}${PS}3 &&
                 test \"\$(lsblk -no PARTLABEL \$e)\" = EFI && test \"\$(lsblk -no FSTYPE \$e)\" = vfat && test -z \"\$(lsblk -no LABEL \$e)\" &&
                 test \"\$(lsblk -no PARTLABEL \$b)\" = boot && test \"\$(lsblk -no FSTYPE \$b)\" = ext4 && test -z \"\$(lsblk -no LABEL \$b)\" &&
                 test \"\$(lsblk -dno PARTTYPE \$p)\" = 0fc63daf-8483-4772-8e79-3d69d8477de4 &&
                 test \"\$(cryptsetup luksDump \$p | sed -n 's/^Version:\s*//p')\" = 2 &&
                 cryptsetup luksDump \$p | grep -qE '^\s+sector: 4096 \[bytes\]' && test -e /dev/mapper/luks-\$(cryptsetup luksUUID \$p) &&
                 test \$(ls -d /sys/class/block/$TDEV/$TDEV${PS}[0-9]* | wc -l) = $np &&
                 { test $np = 3 || { s=\${d}${PS}4; test \"\$(lsblk -dno PARTTYPE \$s)\" = 0657fd6d-a4ab-43c4-84e5-0933c84b4f4f &&
                     test -z \"\$(lsblk -dno PARTLABEL \$s)\" && test \"\$(lsblk -dno FSTYPE \$s)\" = swap && test \"\$(lsblk -dno LABEL \$s)\" = swap; }; }"
    # The partitions' starts and sizes (sectors): the ESP and /boot as for
    # ext4, the root's and the swap partition's from the plan line.
    read -r _ r _ s <<<"$PLAN"
    if [[ $r =~ ^[0-9]+$ ]]; then
        want="p1 4096 1228800 p2 1232896 4194304 p3 5427200 $((r / 512))"
        [[ -z $s ]] || want="$want p4 $((5427200 + r / 512)) $((s / 512))"
    else
        want="(no \"plan: btrfs\" line in bootstrap.log)"
    fi
    on root "for n in 1 2 3 4; do f=/sys/class/block/$TDEV/$TDEV$PS\$n; test ! -e \$f || echo \"p\$n \$(cat \$f/start) \$(cat \$f/size)\"; done" \
        >"$W/part-sizes.txt" 2>&1 || true
    check "the partitions have the plan's sizes ($want)" test "$(tr '\n' ' ' <"$W/part-sizes.txt")" = "$want "
    check "no LVM: no PV, no LV (no nobara_reserve), no 90-nobara-lvm.conf" \
        on root 'test -z "$(pvs --noheadings 2>/dev/null)" && test -z "$(lvs --noheadings 2>/dev/null)" &&
                 ! ls /dev/mapper | grep -q "^nobara_" && test ! -e /etc/dracut.conf.d/90-nobara-lvm.conf'
    u=$(on root "cryptsetup luksUUID \$($LUKS_PART)" || true)
    b=$(on root "blkid -s UUID -o value /dev/mapper/luks-$u" || true)
    check "/ and /home: /@ and /@home of the unlabelled btrfs on luks-<UUID>, compress=zstd:1; the top level's subvolumes: $SUBVOLS" \
        on root "m=/dev/mapper/luks-$u;
                 test \"\$(findmnt -no FSTYPE /)\" = btrfs && test \"\$(findmnt -nvo SOURCE /)\" = \$m && test \"\$(findmnt -no FSROOT /)\" = /@ &&
                 test \"\$(findmnt -no FSTYPE /home)\" = btrfs && test \"\$(findmnt -nvo SOURCE /home)\" = \$m && test \"\$(findmnt -no FSROOT /home)\" = /@home &&
                 findmnt -no OPTIONS / | tr , '\n' | grep -qx compress=zstd:1 && test -z \"\$(blkid -s LABEL -o value \$m)\" &&
                 test \"\$(btrfs subvolume list / | awk '{ print \$NF }' | sort | tr '\n' ' ')\" = '$SUBVOLS '"
    if [[ $SWAP == file ]]; then
        check "the swap in use: /swap/swapfile ($SWAPFILE_B B, mode 600, chattr C) on /swap, /@swap of the same btrfs" \
            on root "test \"\$(findmnt -no FSROOT /swap)\" = /@swap && test \"\$(findmnt -nvo SOURCE /swap)\" = /dev/mapper/luks-$u &&
                     test \"\$(stat -c '%s %a' /swap/swapfile)\" = '$SWAPFILE_B 600' && lsattr /swap/swapfile | cut -d' ' -f1 | grep -q C &&
                     swapon --show=NAME --noheadings --raw | grep -qx /swap/swapfile"
    else
        s4=$(on root "blkid -s UUID -o value /dev/$TDEV${PS}4" || true)
        check "the swap in use: p4, labelled swap" \
            on root "s=/dev/$TDEV${PS}4; test \"\$(blkid -s LABEL -o value \$s)\" = swap &&
                     swapon --show=NAME --noheadings --raw | xargs -r -n1 readlink -f | grep -qxF \"\$(readlink -f \$s)\""
    fi
    on root 'cat /etc/fstab' >"$W/fstab.txt" 2>&1 || true
    rot=$(on root "cat /sys/block/$TDEV/queue/rotational" || true)
    check "fstab: UUID= for the ESP and /boot, luks-<UUID>'s subvol= lines (pass 0), the swap's, /tmp on a tmpfs only if not rotational ($rot)" \
        btrfs_fstab_ok "$W/fstab.txt" "$u" "$s4" "$rot"
    on root 'cat /etc/crypttab' >"$W/crypttab.txt" 2>&1 || true
    check "crypttab: the fstab module's padded luks-<UUID> UUID=<UUID> none luks,discard,x-initrd.attach, its only line" \
        sh -c 'test "$(grep -cv "^#" "$1")" = 1 && grep -qxF -- "$2" "$1"' sh "$W/crypttab.txt" "$(btrfs_crypttab_line "$u")"
    check "no /crypto_keyfile.bin; calamares-luks.conf installs /etc/crypttab" \
        on root 'test ! -e /crypto_keyfile.bin && grep -qxF "install_items+=\" /etc/crypttab \"" /etc/dracut.conf.d/calamares-luks.conf'
    on root 'cat /etc/default/grub' >"$W/default-grub.txt" 2>&1 || true
    check "GRUB: GRUB_DISTRIBUTOR 'Nobara', GRUB_DEFAULT 'saved', the rd.luks words$([[ -z $s4 ]] || echo " and resume= for p4"); no GRUB_ENABLE_CRYPTODISK" \
        btrfs_grub_ok "$W/default-grub.txt" "$u" "$s4"
    on root 'cat /proc/cmdline' >"$W/nobara-cmdline.txt" 2>&1 || true
    check "/proc/cmdline: root=UUID=<btrfs> rootflags=subvol=@ rd.luks.uuid=<UUID>$([[ -z $s4 ]] || echo " resume=UUID=<p4>")" \
        has_words "$W/nobara-cmdline.txt" "root=UUID=$b" rootflags=subvol=@ "rd.luks.uuid=$u" ${s4:+"resume=UUID=$s4"}
    check "the ESP: EFI/fedora's shim and GRUB, its stub grub.cfg searching for /boot; EFI/BOOT/BOOTX64.EFI" \
        on root 'e=/boot/efi/EFI; for f in fedora/shimx64.efi fedora/grubx64.efi BOOT/BOOTX64.EFI; do test -s $e/$f || exit 1; done;
                 head -n 1 $e/fedora/grub.cfg | grep -qx "search --no-floppy --fs-uuid --set=dev $(findmnt -no UUID /boot)"'
    check "no calamares; offline.json and storage.json {\"fs\": \"btrfs\"}; /etc/nobara/newinstall" \
        on root '! rpm -q calamares >/dev/null 2>&1 && grep -q "\"require_offline_recovery\": true" /etc/nobara-updater/offline.json &&
                 grep -q "\"fs\": \"btrfs\"" /etc/nobara-updater/storage.json && test "$(cat /etc/nobara/newinstall)" = yes'
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    if [[ -n $GUEST ]]; then
        echo "== nobara: the guest's disk alone, the passphrase typed"
        vm nobara
    else
        echo "== nobara: the disk and $BIG, the passphrase typed"
        vm nobara drive
    fi
    typer nobara 45 60 75 90 110 140 170 210 250
    shots nobara 15 30 45 70 100 160 250 400
    if wait_ssh root 600; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/state.txt" 2>&1 || true
        on root 'systemctl --failed --no-legend --plain' >"$W/failed.txt" 2>&1 || true
        on root 'cat /usr/lib/os-release; hostname; efibootmgr -v | grep -Ev "^ +(dp|data):"; systemctl is-enabled sshd.service avahi-daemon.service;
                 findmnt -R /; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE; lvs -o lv_name,lv_size,lv_attr,lv_tags --units b; swapon --show;
                 cat /etc/fstab /etc/crypttab /etc/dracut.conf.d/90-nobara-lvm.conf /etc/kernel/cmdline /etc/nobara-updater/storage.json; ls -la /boot;
                 grep -H -E "^(title|options)" /boot/loader/entries/*.conf; find /boot/efi -type f | sort; cat /boot/efi/EFI/fedora/grub.cfg;
                 grep -E "^GRUB_" /etc/default/grub; cat /proc/cmdline; mokutil --sb-state; id tester' >"$W/nobara-facts.txt" 2>&1 || true
        if [[ $FS == btrfs ]]; then
            on root 'btrfs subvolume list /; findmnt -no TARGET,SOURCE,FSROOT,OPTIONS -t btrfs; lsattr /swap/swapfile;
                     cat /etc/dracut.conf.d/calamares-luks.conf' >>"$W/nobara-facts.txt" 2>&1 || true
        fi
        check "the boot finished: $(cat "$W/state.txt")" grep -qxE 'running|degraded' "$W/state.txt"
        check "no unit failed: $(tr '\n' ' ' <"$W/failed.txt")" test ! -s "$W/failed.txt"
        check "os-release says Nobara 44" sh -c "grep -qx 'ID=nobara' '$W/nobara-facts.txt' && grep -qx 'VERSION_ID=44' '$W/nobara-facts.txt'"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "sshd and avahi are enabled" on root 'systemctl is-enabled -q sshd.service && systemctl is-enabled -q avahi-daemon.service'
        "layout_$FS"
        check "the user tester (wheel), its password in /root/tester-password (600); no /home/liveuser" \
            on root 'id -nG tester | tr " " "\n" | grep -qx wheel && test "$(stat -c %a /root/tester-password)" = 600 && test ! -e /home/liveuser'
        check "the passphrase is in no file of /etc, /root or /boot" no_leak /etc /root /boot
        # No TPM here: fbx64 starts its new entry without a reset, so this
        # boot's BootCurrent is OVMF's own NVMe option; the entry must be
        # there and first in BootOrder (booted() checks BootCurrent later).
        first=$(sed -n 's/^BootOrder: \([0-9A-Fa-f]\{4\}\).*/\1/p' "$W/nobara-facts.txt")
        check "fbx64's entry Boot$first, \\EFI\\fedora\\shimx64.efi, is first in BootOrder" \
            sh -c "test -n '$first' && grep -E '^Boot$first' '$W/nobara-facts.txt' | grep -qi 'EFI.fedora.shimx64.efi'"
        if [[ -n $GUEST ]]; then
            echo "== $GUEST: the guest's setup (guest-setup.log)"
            if ((${#fails[@]} == 0)); then
                set +e
                ON_TIMEOUT=1800 on root 'bash -s' <"$NOBARA_GUEST_SETUP" >"$W/guest-setup.log" 2>&1
                rc=$?
                set -e
                check "the guest's setup ran (exit $rc)" test "$rc" = 0
                check "the passphrase is not in guest-setup.log" sh -c "! grep -qaF -f '$PASS' '$W/guest-setup.log'"
            fi
        else
            echo "== nobara: BackShot1's bs1-adopt, twice"
            adopt nobara
            on root "umount $B" || true
        fi
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        echo "  FAIL  the installed disk never answered on SSH (screen-nobara-*.png, typer-nobara.log)"
        firmware_boots nobara
        fails+=(nobara-boot)
    fi
    vm_kill
fi
if [[ -n $GUEST ]]; then
    if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
    echo INSTALLED
    exit 0
fi

if ((${#fails[@]} == 0)); then
    echo "== nobara-drive: the disk and $BIG, nothing typed"
    t0=$SECONDS
    vm nobara-drive drive
    shots nobara-drive 20 35 50 80 120
    if wait_ssh root 300; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, nothing typed"
        booted nobara-drive
        check "/proc/cmdline has rd.luks.uuid=<UUID> and no rd.luks.options" \
            on root "grep -q 'rd.luks.uuid=$uuid' /proc/cmdline && ! grep -q rd.luks.options /proc/cmdline"
        on root "$MOUNT_BIG && bash $BS1/bs1-verify --unlock" >"$W/unlock-drive.txt" 2>&1 || true
        cat "$W/unlock-drive.txt"
        check "bs1-verify --unlock: UNLOCK=drive, luks-<UUID> drive" sh -c "grep -qx UNLOCK=drive '$W/unlock-drive.txt' && grep -qx '  luks-$uuid drive' '$W/unlock-drive.txt'"
        on root "umount $B" || true
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the disk never answered on SSH with $BIG and nothing typed (screen-nobara-drive-*.png)"
        firmware_boots nobara-drive
        fails+=(nobara-drive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)); then
    echo "== nobara-nodrive: the disk alone, the passphrase typed after keyfile-timeout's 30 s"
    t0=$SECONDS
    vm nobara-nodrive
    typer nobara-nodrive 60 75 90 110 140 170 210 250
    shots nobara-nodrive 20 45 70 100
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed"
        booted nobara-nodrive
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
        echo "  FAIL  the disk alone never answered on SSH with the passphrase typed (screen-nobara-nodrive-*.png, typer-nobara-nodrive.log)"
        firmware_boots nobara-nodrive
        fails+=(nobara-nodrive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
