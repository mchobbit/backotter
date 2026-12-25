#!/usr/bin/env bash
# Rehearse openkylin-bootstrap.sh end to end in QEMU: the rescue stick
# installs openKylin 3.0 SP1 onto a blank NVMe disk the way its installer
# does a full-disk install with "Full disk encryption" (z.sh and its scripts,
# in a chroot of the ISO's live root), from the ISO on a fake mybig512; then
# that disk boots GRUB by the NVRAM entry grub-install made, its passphrase
# typed on the keyboard; then BackShot1's bs1-adopt, whose bs1-luks family
# decides whether it then unlocks from that drive.  On a KVM host with a
# route to openKylin's archive (the bootstrap's openssh-server), through
# QEMU's user network:
#
#   openkylin-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO openKylin-Desktop-V3.0-SP1-20261110-x86_64.iso (in
# /bkoscratch/rebuild-inputs/openkylin3sp1/ on Chopin; its sha256 is checked
# by openkylin-bootstrap.sh).  Everything is written in WORK_DIR: the stick's
# copy (with a fresh key added by stick/add-ssh-key.sh), a 96 GiB NVMe disk
# (serial BKOOKYTEST, sparse qcow2: about 30 GiB of it gets written), a fake
# mybig512 (USB, GPT, one 24 GiB XFS partition labelled mybig512, as the
# Thinkpad's, big enough for the ISO and the bootstrap's whole copy of its
# squashfs, 7.1 + 7.0 GiB), OVMF's variables, keys, console logs.
#
# Why 96 GiB: the installer's layout (autopart-efi.sh) gives the root LV 60%
# of what is left after the ESP, /boot, backup (disk/9, at least 16 GiB) and
# swap (1.2 x MemTotal, about 9.3 GiB with 8 GiB of RAM), at least 16 GiB.
# The root LV takes the ostree repo (14.2 GiB of files in the squashfs's
# /sysroot), its two deployments, kylin's overlay dirs and /var, and during
# the install a 7 GiB copy of the squashfs too: 16 GiB is too small.  96 GiB
# gives root about 40.9 GiB, data 27.3, backup 16, swap 9.3.  The layout is
# the bare-metal one: the bootstrap never runs the GUI's VM test, so nothing
# here hides the hypervisor.
#
# The drive is staged over SSH as mybig512 is: the ISO and the script in
# backshot1/openkylin/, the keys in backshot1/keys/ with a fresh
# disk-passphrase (24 lower-case letters and digits, which QEMU's sendkey
# names as themselves; no final newline, as BackShot1 keeps it).  The
# firmware is OVMF's Secure Boot build with an empty store, so Secure Boot is
# off but supported, as on the Thinkpad.  8 GiB of RAM, as the Thinkpad has.
# Four boots:
#
#   rescue     the stick, the blank disk and the drive: openkylin-bootstrap.sh;
#              then the teardown: nothing of the disk or /run/bko-openkylin
#              still mounted, in any process's mount namespace, no mapping
#              of the disk left open, the rescue's swaps as before (its zram0
#              back, no swap of the disk on), no loop device left on the
#              ISO or the squashfs, /proc/sys/crypto/af_alg_restrict back
#              to what it was before the bootstrap (it relaxes it for the
#              install), the squashfs's copy beside the ISO, an NVRAM entry
#              for \EFI\openkylin\, and the drive unmounts
#   openkylin  the disk and the drive, from NVRAM, the passphrase typed blind
#              (omarchy/type-luks-passphrase.py: cryptroot asks behind
#              Plymouth's splash) until root's SSH answers with the fixed
#              host key; then the boot finished with no failed unit but
#              KNOWN_FAILED's, each for its known cause (every failed
#              unit's status and journal saved in NAME-failed-units.txt), the
#              firmware booted \EFI\openkylin\, and the installer's layout:
#              nvme0n1p3_crypt open with sm4-xts-plain64 (256-bit key), the
#              LVs root, data, backup and swap of kylin-vg, the swap LV in
#              use, /sysroot the root LV, /boot ext4 SYSBOOT, /boot/efi vfat
#              ESP, /data DATA, /home and /root bound from it, crypttab's
#              "nvme0n1p3_crypt PARTUUID=<p3> none luks"; no installer
#              package; the user bko; sshd and avahi enabled; whether
#              /run/ostree-booted exists.  Then BackShot1's scripts staged
#              on the drive as `backshot1 stage` does (bs1.conf: okytest,
#              BKOOKYTEST, mybig512); bs1-adopt (sshd -T lets root in by
#              key; family D, which bs1-luks gives openKylin's ostree for
#              its initramfs-tools (docs/design/openkylin.md, "Rehearsal
#              ten"), in the record; crypttab's line the installer's with
#              BackShot1's keyscript after luks, the keyscript and the
#              initramfs-tools hook, and the initramfs GRUB boots (the BLS
#              entry of the running deployment, under
#              /boot/ostree/openkylin-<bootcsum>/) has the keyscript, the
#              record and xfs); bs1-adopt again (nothing changed or
#              remade); the passphrase in neither log
#   openkylin-drive    the disk and the drive, nothing typed (family D's
#                      keyscript reads the key from the drive): it answers,
#                      and bs1-verify --unlock says UNLOCK=drive
#   openkylin-nodrive  the disk alone: the passphrase typed (after the
#                      keyscript's 30 s wait for the drive), bs1-verify
#                      --unlock (from a copy in /run) says it was typed; the
#                      passphrase in no file of /etc, /root, /var/log,
#                      /var/tmp, /data or /boot
#
# BackShot1's backup and restore aren't part of this: bko-holt's load
# refuses ostree with LUKS or LVM (holt/src/load/ostree.rs), both of which
# this install has.
#
# TARGET_BUS=virtio puts the internal disk on virtio-blk instead of NVMe
# (serial BKOOKYTEST still, on the virtio device; /dev/vda, partitions vda1
# to vda3, so 10partition-efi's mapping is vda3_crypt and crypttab names
# it); the install is the same: openkylin-bootstrap.sh finds the disk by its
# serial, whatever its bus (an empty TRAN is no USB), and names its
# partitions and mapping as 10partition-efi does.
#
# GUEST_OUT=DIR (TARGET_BUS virtio, its default then; NVMe refused) builds
# HoltTest1's openkylin guest instead: DIR is ~/backotter-work/vms/openkylin
# on the one host that keeps it (the user's OS-branch exception, 2026-12-13,
# as AlmaLinux's: never in the vm-store; docs/design/openkylin.md "HoltTest
# guest").  On virtio because the installer sets MODULES=dep, so the
# initramfs has the drivers of the disk the install saw, and ht1.sh boots
# every guest on virtio.  The firmware is vm-run --uefi --no-secure-boot's
# (OVMF_CODE_4M.fd on a plain q35, no SMM, OVMF_VARS_4M.fd's store), so
# grub-install's NVRAM entry is made in the store ht1.sh boots the guest
# on.  The boots: rescue as above (the stick, the disk, the drive); then
# openkylin with the disk alone and the guest's memory (GUEST_MEM, its
# vm-run-options' --memory: argon2id's 1 GiB at the unlock, and UKUI), the
# passphrase typed, with the rehearsal's checks of the installed system; no
# bs1-adopt and no drive boots (BackShot1 changes the system, and HoltTest
# restores the installer's).  Then a clean power-off (systemd's), the
# store read back (an entry for \EFI\openkylin\grubx64.efi on a partition,
# ht1.sh's GV_ENTRY, when virt-fw-vars is here), and DIR gets, as ht1.sh
# reads a guest's folder (DIR's name is the guest's):
#   NAME.qcow2        the installed disk, after that one boot (qemu-img convert)
#   uefi-vars.fd      OVMF's variables, with grub-install's entry
#   vm-run-options    --uefi --no-secure-boot --memory GUEST_MEM
#   id_ed25519{,.pub} root's login key (KEYS_DIR's authorized_keys)
#   luks-passphrase   the volume's passphrase, as typed (no final newline);
#                     none with LAYOUT=custom (no LUKS volume)
# DIR and DIR.part must not exist (checked before anything is made); DIR is
# made as DIR.part and renamed at the end.  With LAYOUT=custom (below) it
# builds HoltTest1's second openKylin guest, openkylin-custom (DIR
# ~/backotter-work/vms/openkylin-custom; the user's request, 2026-12-20:
# "Run HoltTest1 on the custom layout"): the same steps on the custom
# layout's 256 GiB virtio disk (vda1 to vda7), nothing typed, the custom
# layout's checks of the installed system (custom_booted) on vda, with
# virtio_blk in the booted initramfs (MODULES=dep) or the kernel.
#
# LAYOUT=custom (default: default) rehearses openkylin-bootstrap.sh --layout
# custom (docs/design/openkylin-custom.md: the installer's custom-partition
# mode, no encryption; XFS root, btrfs /data, ext4 /srv, a swap partition)
# instead, on a 256 GiB disk (sparse: about 30 GiB written), so that root
# takes the A100's branch of autopart-efi-custom.sh (60% of what is left
# over 102400, capped at 102400: 8 GiB of RAM gives backup 29127, swap
# 9539, root 102400, data 110326, srv 8192, p7 9536).  No disk-passphrase is
# made or staged (the drive's keys/ get the three SSH files), nothing is
# typed, and there are no openkylin-drive or openkylin-nodrive boots (no
# LUKS).  The rescue's teardown checks say "no dm device on the disk" for
# "no mapping", and af_alg_restrict is unchanged (the bootstrap never relaxes
# it).  The openkylin boot (the disk and the drive, from NVRAM, nothing
# typed) checks the seven partitions (GPT names, types, file systems,
# labels), /sysroot p3 xfs and / p3's deployment .1, /boot p2, /boot/efi p1,
# /data p5 btrfs, /home and /root p5's, p6 ext4 at /var/srv with /srv ->
# var/srv (or at /srv where the deployment has a directory there), the
# physical root's srv empty, /backup not mounted, p7 the only swap, no dm
# device and no crypttab line, xfs.ko in the booted initramfs, no failed
# unit but the known ones, and saves systemctl status of data.mount,
# var-srv.mount and srv.mount; then bs1-adopt says "no LUKS volume ...
# nothing to do" and writes no record, twice, the second changing nothing.
# With GUEST_OUT (the openkylin-custom guest, above) the openkylin boot is
# of the disk alone and has no bs1-adopt; then the guest's folder, as the
# default layout's.
#
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR instead: a
# cool disk, as cmp-run.sh's "!" does, where a small host's RAM disk can't
# hold the install.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it
# isn't ../../stick's.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: openkylin-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-3016}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOOKYTEST HOST=okytest
SIZE=96G                        # the target disk
BIG=mybig512                    # bs1.conf's BACKUP_LABEL, as the Thinkpad's (thinkpad.conf)
BIG_GIB=24                      # its XFS: the ISO and the squashfs's copy
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/openkylin
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "openkylin-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
GUEST_OUT=${GUEST_OUT:-}
TARGET_BUS=${TARGET_BUS:-$([[ -n $GUEST_OUT ]] && echo virtio || echo nvme)}
GUEST_MEM=8192                  # the guest's memory under vm-run (vm-run-options' --memory), in MiB
LAYOUT=${LAYOUT:-default}       # openkylin-bootstrap.sh's --layout
case $LAYOUT in default|custom) ;; *) die "LAYOUT=$LAYOUT: default or custom" ;; esac
# --layout custom: root in autopart-efi-custom.sh's capped branch, as on the A100.
[[ $LAYOUT != custom ]] || SIZE=256G
# target_dev BUS: "TDEV PP MAP" for the internal disk on BUS: its name, its
# partitions' prefix (PP3 the LUKS2 volume) and 10partition-efi's mapping of
# p3 ("${disk##*/}"3_crypt, the disk with a p after it for an NVMe or a name
# ending in a digit), as the rescue, the installer and the installed system
# all name them (the stick and the drive are USB).
target_dev() {
    case $1 in
    nvme) echo "nvme0n1 /dev/nvme0n1p nvme0n1p3_crypt" ;;
    virtio) echo "vda /dev/vda vda3_crypt" ;;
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
# key KEYS/id_ed25519{,.pub}, luks-passphrase from PASS (none for an empty
# PASS: LAYOUT=custom, no LUKS volume, so ht1.sh types nothing and gives
# vm-mount no key); made in DIR.part, then renamed.
guest_dir() {
    local disk=$1 vars=$2 keys=$3 pass=$4 out=$5 tmp name
    name=$(basename "$out") tmp=$out.part
    guest_out_ok "$out" || return 1
    mkdir -p "$(dirname "$out")" && mkdir -m 755 "$tmp" || return 1
    qemu-img convert -O qcow2 "$disk" "$tmp/$name.qcow2" &&
        install -m 644 "$vars" "$tmp/uefi-vars.fd" &&
        echo "--uefi --no-secure-boot --memory $GUEST_MEM" >"$tmp/vm-run-options" &&
        install -m 600 "$keys/id_ed25519" "$tmp/id_ed25519" &&
        install -m 644 "$keys/id_ed25519.pub" "$tmp/id_ed25519.pub" &&
        { [[ -z $pass ]] || install -m 600 "$pass" "$tmp/luks-passphrase"; } &&
        mv "$tmp" "$out"
}
tdev=$(target_dev "$TARGET_BUS") || die "TARGET_BUS=$TARGET_BUS: nvme or virtio"
read -r TDEV PP MAP <<<"$tdev"
LUKSP=${PP}3                    # the LUKS2 volume, 10partition-efi's third partition
if [[ -n $GUEST_OUT ]]; then
    [[ $TARGET_BUS == virtio ]] || die "GUEST_OUT needs TARGET_BUS=virtio: MODULES=dep builds the initramfs for the disk the install saw, and ht1.sh boots on virtio"
    [[ $GUEST_OUT == /* ]] || GUEST_OUT=$PWD/$GUEST_OUT
    guest_out_ok "$GUEST_OUT" || exit 1
fi
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi hold xcheck zimaos"
# The record's fields as the rehearsal prints them (REC_FIELDS, run on the
# guest after sourcing /etc/backshot1/luks-unlock), and what bs1-adopt must
# have written for the volume UUID (want_record): family D, the generator
# initramfs-tools (bs1-luks's lk_generator on an ostree system whose
# ostree-aware update-initramfs writes the image the booted entry loads;
# rehearsal ten, before that, had family A, the generator prebuilt and no
# volume), the key on the drive's XFS.  volumes= lists the volumes
# BackShot1 unlocks from the drive, as NAME:UUID:HOW (bs1-unlock-key and
# bs1-common's unlock_mode read it so): the installer's volume by D's
# keyscript.
REC_FIELDS='echo "family=$family generator=$generator volumes=$volumes label=$label path=$path fstype=$fstype"'
want_record() {
    echo "family=D generator=initramfs-tools volumes=$MAP:$1:D label=$BIG path=/backshot1/keys/disk-passphrase fstype=xfs"
}
# The initramfs the booted BLS entry loads, as kylin's update-initramfs
# writes it (a glob, BOOTED_INITRD's output).
OSTREE_INITRD='/boot/ostree/openkylin-*/initramfs-*.img'
# want_crypttab PARTUUID: crypttab's line after bs1-adopt with family D: the
# installer's "nvme0n1p3_crypt PARTUUID=<p3> none luks" with BackShot1's
# keyscript after luks, tab-separated as bs1-luks's lk_tab_edit writes it.
want_crypttab() { printf '%s\tPARTUUID=%s\tnone\tluks,keyscript=/usr/local/lib/backshot1/unlock-key\n' "$MAP" "$1"; }

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C openkylin-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@openkylin-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'openkylin-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
# The disk passphrase: none with LAYOUT=custom (no LUKS volume).
PASS=
KEYFILES="authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub"
if [[ $LAYOUT == default ]]; then
PASS=$K/disk-passphrase
(umask 077; openssl rand -base64 64 | tr -dc 'a-z0-9' | head -c 24 >"$PASS")
[[ $(wc -c <"$PASS") -eq 24 ]] || die "a short passphrase came out of openssl; run again"
KEYFILES+=" disk-passphrase"
fi

cp "$IMG" "$W/stick.img"
"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}" --host-key "$K/ssh_host_ed25519_key" "$W/stick.img" "$K/id_ed25519.pub" >/dev/null
qemu-img create -q -f qcow2 -F raw -b "$W/stick.img" "$W/stick.qcow2" 16G
D=${DISK_DIR:-$W}
mkdir -p "$D"
INTERNAL=$(cd "$D" && pwd)/internal.qcow2
rm -f "$INTERNAL"
qemu-img create -q -f qcow2 "$INTERNAL" "$SIZE"
cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"
# The fake mybig512: GPT, one XFS partition labelled mybig512 at 1 MiB (made
# apart and copied in: mkfs.xfs has no offset), empty until staged over SSH
# (the rescue boot, below).
rm -rf "$W/$BIG.raw" "$W/$BIG.part"
truncate -s "${BIG_GIB}G" "$W/$BIG.part"
mkfs.xfs -q -L "$BIG" "$W/$BIG.part"
truncate -s "$((BIG_GIB * 1024 + 2))M" "$W/$BIG.raw"
sfdisk -q --label gpt "$W/$BIG.raw" <<<"start=2048,size=$((BIG_GIB * 2097152)),type=L"
dd if="$W/$BIG.part" of="$W/$BIG.raw" bs=1M seek=1 conv=notrunc,sparse status=none
rm -f "$W/$BIG.part"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=openkylin-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=openkylin-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).  --foreground: ssh may
# read a terminal on stdin.
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
vm() {      # vm NAME [rescue|drive]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL")
    case $TARGET_BUS in
    nvme) d+=(-device "nvme,drive=internal,serial=$SERIAL") ;;
    virtio) d+=(-device "virtio-blk-pci,drive=internal,serial=$SERIAL") ;;
    esac
    local big=(-drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512")
    local mem=8192
    # Secure Boot's firmware with an empty store (off, but supported, as on
    # the Thinkpad).
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    # The guest's: vm-run --uefi --no-secure-boot's firmware, whose store
    # uefi-vars.fd is (OVMF_CODE_4M.fd: no SMM, so no secure flash), and,
    # but for the rescue's (the install's) boot, the guest's memory.
    if [[ -n $GUEST_OUT ]]; then
        fw=(-machine q35 -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd")
        [[ ${2:-} == rescue ]] || mem=$GUEST_MEM
    fi
    case ${2:-} in
    rescue) d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1" "${big[@]}") ;;
    drive) d+=("${big[@]}") ;;
    esac
    # The monitor, for the keyboard (type-luks-passphrase.py), and QMP, for
    # screendumps.
    rm -f "$W/monitor-$1.sock" "$W/qmp-$1.sock"
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m "$mem" -display none \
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
trap 'typer_stop; vm_kill' EXIT

echo "== rescue: the stick, a blank $SERIAL ($TARGET_BUS, $TDEV) and $BIG"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/openkylin-bootstrap.sh" "$P/openkylin-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in $KEYFILES; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
# The rescue's af_alg_restrict before the bootstrap, read as the bootstrap
# reads it: after `modprobe af_alg`.  The file comes with the af_alg module
# (a module on the rescue's kernel): rehearsal five, reading it before that,
# found none and then, after the bootstrap's modprobe, 1.  "absent" after
# the modprobe: a kernel without it (before 7.3) or without af_alg.  The
# bootstrap sets it to 0 for the install only and puts back what it read.
AF_ALG_CMD='sudo -n sh -c "modprobe af_alg 2>/dev/null; cat /proc/sys/crypto/af_alg_restrict 2>/dev/null || echo absent"'
af_alg0=$(on backotter "$AF_ALG_CMD") && [[ -n $af_alg0 ]] || die "couldn't read the rescue's af_alg_restrict"
echo "  the rescue's af_alg_restrict: $af_alg0"
# af_alg_logged VALUE LOG: the bootstrap's own preflight reading (af_alg_note's
# line), the value its af_alg_restore puts back, is VALUE.
af_alg_logged() {
    case $1 in
    absent) grep -q '^AF_ALG: no /proc/sys/crypto/af_alg_restrict ' "$2" ;;
    *) [[ $1 =~ ^[0-9]+$ ]] && grep -q "^AF_ALG: af_alg_restrict $1: " "$2" ;;
    esac
}
# The rescue's own swaps (zram0) and their priorities (a negative one is the
# kernel's own count, given anew on swapon): the bootstrap turns them off
# while z.sh runs (a live session has none) and back on after; none of the
# disk's may be left on.
swaps() { on backotter 'tail -n +2 /proc/swaps | awk "{ print \$1, (\$5 < 0 ? \"auto\" : \$5) }"'; }
swaps >"$W/swaps-before.txt" 2>&1 || true
echo "  the rescue's swaps: $(paste -sd ';' "$W/swaps-before.txt")"
t0=$SECONDS
set +e
if [[ $LAYOUT == custom ]]; then
    ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/openkylin-bootstrap.sh --layout custom $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
else
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/openkylin-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
fi
rc=$?
set -e
echo "  openkylin-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^(layout|z\.sh|NVRAM)' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
swaps >"$W/swaps-after.txt" 2>&1 || true
check "openkylin-bootstrap.sh ran to the end" grep -qx BKO-OPENKYLIN-INSTALL-OK "$W/bootstrap.log"
[[ -z $PASS ]] || check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|$MAP|kylin--vg'"
if [[ $LAYOUT == custom ]]; then
    check "no dm device on the disk (nothing but the disk and its partitions)" on backotter "! lsblk -nro TYPE /dev/$TDEV | grep -qvxE 'disk|part'"
else
check "no mapping of the disk is left open" on backotter "! ls /dev/mapper | grep -qE '^($MAP|kylin--vg-)'"
fi
check "nothing of the bootstrap's /run/bko-openkylin is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-openkylin' && ! test -e /run/bko-openkylin"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-openkylin /proc/[0-9]*/mountinfo'"
# Not any "squashfs": the rescue's own live layers (/cdrom/casper/ubuntu-server-
# minimal*.squashfs) are on loop devices too, for good.
check "the rescue's swaps are as before the bootstrap ($(paste -sd ';' "$W/swaps-before.txt")): its own back, none of the disk's" \
    sh -c "test \"\$(cat '$W/swaps-after.txt')\" = \"\$(cat '$W/swaps-before.txt')\""
check "no loop device is left on the ISO or the squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-openkylin|filesystem.squashfs\")\"'"
# Not reached when the bootstrap stopped before its preflight said af_alg_restrict
# (no AF_ALG: line at all; rehearsal seven): its own failure is the FAIL.
if grep -q '^AF_ALG: ' "$W/bootstrap.log"; then
    check "the bootstrap read af_alg_restrict as $af_alg0 too (what it puts back)" af_alg_logged "$af_alg0" "$W/bootstrap.log"
else
    echo "  --    the bootstrap read af_alg_restrict as $af_alg0 too: not reached (it stopped before its AF_ALG: line)"
fi
check "af_alg_restrict on the rescue is back to its original value ($af_alg0)" on backotter "test \"\$($AF_ALG_CMD)\" = '$af_alg0'"
[[ $LAYOUT != custom ]] || check "the bootstrap never relaxed af_alg_restrict (--layout custom: no luksFormat)" sh -c "! grep -qE '^AF_ALG: af_alg_restrict [0-9]+ -> 0 ' '$W/bootstrap.log'"
check "the squashfs's whole copy is beside the ISO" on backotter "test \"\$(stat -c %s $P/openKylin-Desktop-V3.0-SP1-20261110-x86_64.filesystem.squashfs)\" = 7475769344"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "grub-install made an NVRAM entry for \\EFI\\openkylin\\" grep -qiE 'EFI.openkylin.(grub|shim)x64.efi' "$W/efibootmgr-rescue.txt"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/systemd/sleep.conf.d/* /root/.ssh/authorized_keys 2>&1'
LUKS_FILES='sha256sum /etc/crypttab /etc/initramfs-tools/hooks/backshot1 /boot/initrd.img-* /boot/ostree/*/initramfs-* /etc/backshot1/luks-unlock /etc/backshot1/orig/* /usr/local/lib/backshot1/* 2>&1'
# BOOTED_INITRD: on the guest, the initramfs GRUB booted: the BLS entry (ostree's,
# /boot/loader/entries) whose options have the running ostree= argument.
BOOTED_INITRD='o=$(tr " " "\n" </proc/cmdline | grep "^ostree=" | head -n 1); e=$(grep -lxF -- "$(grep -h "^options " /boot/loader/entries/*.conf | grep -F -- " $o" | head -n 1)" /boot/loader/entries/*.conf | head -n 1); echo "/boot$(sed -n "s/^initrd //p" "$e")"'
uuid="" partuuid="" family=""
# adopt: BackShot1 staged on the drive, as `backshot1 stage` does on
# mybig512 (the keys are there already, from the rescue boot), then
# bs1-adopt twice.  Sets uuid and partuuid (p3's), family (the record's).
adopt() {
    local names=() rc x f0=${#fails[@]} initrd
    uuid=$(on root "cryptsetup luksUUID $LUKSP" || true)
    partuuid=$(on root "blkid -o value -s PARTUUID $LUKSP" || true)
    check "the drive mounts on the installed system" on root "$MOUNT_BIG && mkdir -p $BS1/bin $BS1/runs"
    printf 'SOURCE_HOST=%s\nINTERNAL_SERIAL=%s\nBACKUP_LABEL=%s\n' "$HOST" "$SERIAL" "$BIG" >"$W/bs1.conf"
    for x in $BS1_SCRIPTS; do names+=("$HERE/backshot1/bs1-$x"); done
    check "BackShot1's scripts staged on the drive" timeout --foreground 600 scp "${SCP_OPTS[@]}" "${names[@]}" "$HERE/../ostree_paths.py" "$W/bs1.conf" "root@127.0.0.1:$BS1/"
    ((${#fails[@]} == f0)) || return 0
    on root "chmod 755 $BS1/bs1-*; chmod 700 $BS1/keys; chmod 600 $BS1/keys/*"
    on root 'cat /etc/crypttab' >"$W/crypttab.installed" 2>&1 || true
    set +e
    on root "sh $BS1/bs1-adopt" >"$W/adopt.log" 2>&1
    rc=$?
    set -e
    echo "  bs1-adopt: exit $rc (adopt.log)"
    grep -E '^luks: |^bs1-adopt: ' "$W/adopt.log" | tail -n 12 || true
    check "bs1-adopt passes" test "$rc" = 0
    on root 'sshd -T | grep -i "^permitrootlogin"' >"$W/openkylin-sshd.txt" 2>&1 || true
    check "sshd -T: permitrootlogin prohibit-password/without-password (root by key only)" grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/openkylin-sshd.txt"
    on root ". /etc/backshot1/luks-unlock && $REC_FIELDS" >"$W/luks-record.txt" 2>&1 || true
    cat "$W/luks-record.txt"
    family=$(sed -n 's/^family=\([A-Z]\) .*/\1/p' "$W/luks-record.txt")
    echo "  bs1-luks's family: ${family:-none} (D expected: openKylin's initramfs-tools on ostree)"
    check "the record: $(want_record "$uuid")" grep -qxF "$(want_record "$uuid")" "$W/luks-record.txt"
    on root 'cat /etc/crypttab' >"$W/crypttab.adopted" 2>&1 || true
    if [[ $family == D ]]; then
        check "crypttab: $MAP's line, its only one, the installer's with BackShot1's keyscript after luks" \
            sh -c 'test "$(grep -cv "^#" "$1")" = 1 && grep -qxF "$2" "$1"' sh "$W/crypttab.adopted" "$(want_crypttab "$partuuid")"
        check "the keyscript is the drive's bs1-unlock-key; the initramfs-tools hook backshot1 adds the drive's modules (xfs)" \
            on root "test -x /usr/local/lib/backshot1/unlock-key && cmp -s /usr/local/lib/backshot1/unlock-key $BS1/bs1-unlock-key &&
                     test -x /etc/initramfs-tools/hooks/backshot1 && grep -q 'manual_add_modules' /etc/initramfs-tools/hooks/backshot1 &&
                     grep -qw xfs /etc/initramfs-tools/hooks/backshot1"
        initrd=$(on root "$BOOTED_INITRD" || true)
        echo "  the initramfs GRUB boots: $initrd"
        check "it is kylin's, in the bootcsum dir ($OSTREE_INITRD)" sh -c 'case $1 in $2) exit 0 ;; esac; exit 1' sh "$initrd" "$OSTREE_INITRD"
        on root "lsinitramfs '$initrd' | sed 's|^\./||'" >"$W/initrd-list.txt" 2>&1 || true
        check "that initramfs has the keyscript, the record and xfs" \
            sh -c "grep -qx usr/local/lib/backshot1/unlock-key '$W/initrd-list.txt' && grep -qx etc/backshot1/luks-unlock '$W/initrd-list.txt' &&
                   grep -qE '/xfs\\.ko(\\.[a-z]+)?\$' '$W/initrd-list.txt'"
        on root "d=\$(mktemp -d /tmp/bko-initrd.XXXXXX) && unmkinitramfs '$initrd' \"\$d\" &&
                 find \"\$d\" -path '*/cryptroot/crypttab' -exec cat {} +; rc=\$?; rm -rf \"\$d\"; exit \$rc" >"$W/initrd-crypttab.txt" 2>&1 || true
        check "its cryptroot/crypttab gives $MAP BackShot1's keyscript" \
            grep -qE "^${MAP}[[:space:]].*keyscript=/usr/local/lib/backshot1/unlock-key" "$W/initrd-crypttab.txt"
    else
        check "crypttab as the installer left it (family ${family:-none})" cmp -s "$W/crypttab.installed" "$W/crypttab.adopted"
    fi
    on root "$ADOPT_FILES; $LUKS_FILES" >"$W/adopt-files.txt" || true
    set +e
    on root "sh $BS1/bs1-adopt" >"$W/adopt-2.log" 2>&1
    rc=$?
    set -e
    on root "$ADOPT_FILES; $LUKS_FILES" >"$W/adopt-files-2.txt" || true
    check "a second bs1-adopt changes nothing" sh -c "test $rc = 0 && cmp -s '$W/adopt-files.txt' '$W/adopt-files-2.txt'"
    check "the passphrase is in neither adopt log" sh -c "! grep -qaF -f '$PASS' '$W/adopt.log' '$W/adopt-2.log'"
}

# --layout custom (LAYOUT=custom).  want_parts PREFIX: the partitions as
# the installed system's lsblk -rno NAME,PARTLABEL,FSTYPE,LABEL,PARTTYPE
# lists them (PREFIX: their kernel names less the number, nvme0n1p or vda):
# 10partition-efi-custom's GPT names and types, 13mount-target-custom's file
# systems and labels.
want_parts() {
    local x
    for x in "1 EFI vfat ESP c12a7328-f81f-11d2-ba4b-00a0c93ec93b" "2 boot ext4 SYSBOOT 0fc63daf-8483-4772-8e79-3d69d8477de4" \
             "3 SYSROOT xfs SYSROOT 0fc63daf-8483-4772-8e79-3d69d8477de4" "4 backup ext4 KYLIN-BACKUP 0fc63daf-8483-4772-8e79-3d69d8477de4" \
             "5 data btrfs DATA 0fc63daf-8483-4772-8e79-3d69d8477de4" "6 srv ext4 srv 0fc63daf-8483-4772-8e79-3d69d8477de4" \
             "7 logical swap SWAP 0657fd6d-a4ab-43c4-84e5-0933c84b4f4f"; do
        echo "$1$x"
    done
}
# CUSTOM_CHECKS: run on the guest by bash with the partitions' prefix (PP,
# /dev/nvme0n1p) as $1; one line per check, "ok NAME" or "no NAME: what it
# found".  root: /sysroot p3 xfs, / p3's deployment .1; mounts: /boot p2
# ext4, /boot/efi p1 vfat, /data p5 btrfs (its top level), /home and /root
# p5's; srv: p6 ext4 at /var/srv with /srv -> var/srv, or at /srv where the
# deployment has a directory there, and the physical root's srv (the
# installer's mount point) empty; backup: /backup not mounted (noauto);
# swap: p7 the only swap in use; nodm: no dm device, no crypttab line.
CUSTOM_CHECKS=$(cat <<'EOF'
pp=$1
src() { findmnt -no SOURCE "$1" | head -n 1 | sed 's|\[/\]$||'; }
typ() { findmnt -no FSTYPE "$1" | head -n 1; }
if [ "$(src /sysroot)" = "${pp}3" ] && [ "$(typ /sysroot)" = xfs ] &&
   src / | grep -qxE "${pp}3\[/ostree/deploy/openkylin/deploy/[0-9a-f]{64}\.1\]"; then
    echo "ok root"
else
    echo "no root: / $(findmnt -no SOURCE,FSTYPE / | head -n 1), /sysroot $(findmnt -no SOURCE,FSTYPE /sysroot | head -n 1)"
fi
if [ "$(src /boot)" = "${pp}2" ] && [ "$(typ /boot)" = ext4 ] && [ "$(src /boot/efi)" = "${pp}1" ] && [ "$(typ /boot/efi)" = vfat ] &&
   [ "$(src /data)" = "${pp}5" ] && [ "$(typ /data)" = btrfs ] &&
   [ "$(src /home)" = "${pp}5[/home]" ] && [ "$(src /root)" = "${pp}5[/root]" ]; then
    echo "ok mounts"
else
    echo "no mounts: $(for m in /boot /boot/efi /data /home /root; do echo "$m $(findmnt -no SOURCE,FSTYPE "$m" | head -n 1);"; done)"
fi
t=
if [ -L /srv ]; then
    [ "$(readlink /srv)" != var/srv ] || t=/var/srv
elif [ -d /srv ]; then
    t=/srv
fi
if [ -n "$t" ] && mountpoint -q "$t" && [ "$(src "$t")" = "${pp}6" ] && [ "$(typ "$t")" = ext4 ] &&
   [ -d /sysroot/srv ] && [ -z "$(ls -A /sysroot/srv)" ]; then
    echo "ok srv $t"
else
    echo "no srv: /srv $(ls -ld /srv), ${t:-nothing}: $(findmnt -no SOURCE,FSTYPE "${t:-/srv}" | head -n 1), /sysroot/srv: $(ls -A /sysroot/srv 2>&1 | head -n 3)"
fi
if ! mountpoint -q /backup; then echo "ok backup"; else echo "no backup: $(findmnt -no SOURCE /backup)"; fi
sw=$(swapon --show=NAME --noheadings | xargs -r -n 1 readlink -f | paste -sd ' ' -)
if [ "$sw" = "$(readlink -f "${pp}7")" ]; then echo "ok swap"; else echo "no swap: ${sw:-none}"; fi
dm=$(ls /sys/class/block | grep '^dm-' | paste -sd ' ' -)
ct=$(grep -v '^\s*#' /etc/crypttab 2>/dev/null | grep -v '^\s*$')
if [ -z "$dm" ] && [ -z "$ct" ]; then echo "ok nodm"; else echo "no nodm: dm ${dm:-none}; crypttab ${ct:-empty}"; fi
EOF
)
# custom_booted NAME: the custom layout's checks of a boot (facts in
# WORK_DIR/NAME-custom-facts.txt and NAME-srv-units.txt, CUSTOM_CHECKS's
# lines in NAME-custom.txt).
custom_booted() {
    local n=$1 initrd
    on root 'systemctl status --no-pager -l data.mount var-srv.mount srv.mount' >"$W/$n-srv-units.txt" 2>&1 || true
    on root 'findmnt -R /var; ls -la /srv; readlink /srv; ls -la /sysroot /sysroot/srv; xfs_info /sysroot; btrfs filesystem show /data;
             lsblk -o NAME,SIZE,TYPE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE; swapon --show; cat /etc/fstab' >"$W/$n-custom-facts.txt" 2>&1 || true
    on root "lsblk -rno NAME,PARTLABEL,FSTYPE,LABEL,PARTTYPE /dev/$TDEV" >"$W/$n-parts.txt" 2>&1 || true
    want_parts "${PP##*/}" >"$W/$n-parts.want"
    check "the seven partitions (GPT names and types, file systems, labels): EFI vfat ESP, boot ext4 SYSBOOT, SYSROOT xfs SYSROOT, backup ext4 KYLIN-BACKUP, data btrfs DATA, srv ext4 srv, logical swap SWAP" \
        sh -c "awk 'NF == 5' '$W/$n-parts.txt' | cmp -s - '$W/$n-parts.want'"
    on root "bash -s -- $PP" <<<"$CUSTOM_CHECKS" >"$W/$n-custom.txt" 2>&1 || true
    grep -v '^ok ' "$W/$n-custom.txt" | sed 's/^/        /' || true
    check "/sysroot is ${PP}3 (xfs), / its deployment .1 (${PP}3[/ostree/deploy/openkylin/deploy/<commit>.1])" grep -qx 'ok root' "$W/$n-custom.txt"
    check "/boot ${PP}2 ext4, /boot/efi ${PP}1 vfat, /data ${PP}5 btrfs, /home and /root ${PP}5[/home] and ${PP}5[/root]" grep -qx 'ok mounts' "$W/$n-custom.txt"
    check "${PP}6 ext4 at /var/srv with /srv -> var/srv (or at /srv, a directory); the physical root's srv empty" grep -qxE 'ok srv (/var/srv|/srv)' "$W/$n-custom.txt"
    check "/backup isn't mounted (noauto)" grep -qx 'ok backup' "$W/$n-custom.txt"
    check "${PP}7 is the only swap in use" grep -qx 'ok swap' "$W/$n-custom.txt"
    check "no dm device, no crypttab line" grep -qx 'ok nodm' "$W/$n-custom.txt"
    initrd=$(on root "$BOOTED_INITRD" || true)
    echo "  the initramfs GRUB boots: $initrd"
    on root "lsinitramfs '$initrd' | sed 's|^\./||'" >"$W/$n-initrd-list.txt" 2>&1 || true
    check "that initramfs has xfs.ko (MODULES=dep took the root's)" grep -qE '(^|/)kernel/fs/xfs/xfs\.ko(\.[a-z0-9]+)?$' "$W/$n-initrd-list.txt"
    # On virtio (the openkylin-custom guest): the disk's driver too, which
    # ht1.sh's boots of the source and the restored disk need (or the
    # kernel's own, built in).
    if [[ $TARGET_BUS == virtio ]]; then
        on root 'grep -h virtio_blk /lib/modules/$(uname -r)/modules.builtin' >"$W/$n-builtin-virtio.txt" 2>&1 || true
        check "virtio_blk is in that initramfs (MODULES=dep took the disk's) or built into the kernel" \
            sh -c "grep -qE '(^|/)virtio_blk\\.ko(\\.[a-z0-9]+)?\$' '$W/$n-initrd-list.txt' || grep -qE '(^|/)virtio_blk\\.ko\$' '$W/$n-builtin-virtio.txt'"
    fi
}
# adopt_custom: as adopt, on the custom layout: bs1-adopt finds no LUKS
# volume and does nothing about one (no record, crypttab as it was); a
# second run changes nothing.
adopt_custom() {
    local names=() rc x f0=${#fails[@]}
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
    check "bs1-adopt: no LUKS volume, nothing to do" grep -qE '^luks: no LUKS volume on [^ ]+: nothing to do$' "$W/adopt.log"
    check "no LUKS record (/etc/backshot1/luks-unlock), crypttab still without a line" \
        on root '! test -e /etc/backshot1/luks-unlock && test -z "$(grep -v "^\s*#" /etc/crypttab 2>/dev/null | grep -v "^\s*$")"'
    on root 'sshd -T | grep -i "^permitrootlogin"' >"$W/openkylin-sshd.txt" 2>&1 || true
    check "sshd -T: permitrootlogin prohibit-password/without-password (root by key only)" grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/openkylin-sshd.txt"
    on root "$ADOPT_FILES; $LUKS_FILES" >"$W/adopt-files.txt" || true
    set +e
    on root "sh $BS1/bs1-adopt" >"$W/adopt-2.log" 2>&1
    rc=$?
    set -e
    on root "$ADOPT_FILES; $LUKS_FILES" >"$W/adopt-files-2.txt" || true
    check "a second bs1-adopt changes nothing" sh -c "test $rc = 0 && cmp -s '$W/adopt-files.txt' '$W/adopt-files-2.txt'"
}

# Units stock openKylin 3.0 SP1 fails on every boot, bare metal too, each
# as UNIT|PATTERN: such a unit is known (written down, not a FAIL) only when
# its own journal this boot has a line PATTERN matches (grep -E), its known
# cause; failing for anything else, it is a FAIL like any unit not listed.
# docs/design/openkylin.md "Rehearsal ten":
#   dnsmasq.service  the commit has dnsmasq 2.92-ok1 installed and enabled
#                    (/usr/etc/systemd/system/multi-user.target.wants/), its
#                    dnsmasq.conf empty: it binds port 53 on every address,
#                    which systemd-resolved's stub listener (127.0.0.53 and
#                    .54; resolved enabled too, from sysinit.target) holds.
#                    Not the bootstrap's: its openssh-server doesn't pull
#                    dnsmasq in, and it enables only ssh and avahi-daemon.
KNOWN_FAILED=('dnsmasq.service|failed to create listening socket.*Address already in use')
# On the guest: each failed unit's status and this boot's journal, under a
# "==== UNIT" line, then what listens on port 53 (WORK_DIR/NAME-failed-units.txt).
FAILED_UNITS='for u in $(systemctl --failed --no-legend --plain | awk "{ print \$1 }"); do
                  echo "==== $u"; systemctl status --no-pager -l "$u"; journalctl -b -u "$u" --no-pager -o short-monotonic | tail -n 80
              done; echo "==== port 53"; ss -Hlntup "sport = :53"'
# unknown_failed FAILED UNITS: the units FAILED (systemctl --failed's lines)
# lists that aren't known: not in KNOWN_FAILED, or with no line in their own
# "==== UNIT" part of UNITS (FAILED_UNITS's output) that their pattern matches.
unknown_failed() {
    local u k pat
    while read -r u _; do
        [[ -n $u ]] || continue
        pat=
        for k in "${KNOWN_FAILED[@]}"; do [[ ${k%%|*} == "$u" ]] && pat=${k#*|}; done
        [[ -n $pat ]] && awk -v h="==== $u" '$0 == h { on = 1; next } /^==== / { on = 0 } on' "$2" | grep -qE -- "$pat" && continue
        echo "$u"
    done <"$1"
}

# booted NAME: a later boot's checks (facts in WORK_DIR/NAME-facts.txt).
booted() {
    local n=$1 cur u unknown known=''
    ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/$n-state.txt" 2>&1 || true
    on root 'systemctl --failed --no-legend --plain' >"$W/$n-failed.txt" 2>&1 || true
    on root "$FAILED_UNITS" >"$W/$n-failed-units.txt" 2>&1 || true
    on root 'efibootmgr -v | grep -Ev "^ +(dp|data):"; findmnt -R /; cat /etc/crypttab /proc/cmdline' >"$W/$n-facts.txt" 2>&1 || true
    check "the boot finished: $(cat "$W/$n-state.txt")" grep -qxE 'running|degraded' "$W/$n-state.txt"
    unknown=$(unknown_failed "$W/$n-failed.txt" "$W/$n-failed-units.txt" | paste -sd ' ' -)
    while read -r u _; do [[ -z $u || " $unknown " == *" $u "* ]] || known+=" $u"; done <"$W/$n-failed.txt"
    [[ -z $known ]] || echo "  known stock failures, each for its known cause ($n-failed-units.txt):$known"
    check "no unit failed but the known stock ones: $unknown" test -z "$unknown"
    if [[ $LAYOUT == custom ]]; then
        check "/sysroot is ${PP}3, xfs" on root "test \"\$(findmnt -no SOURCE /sysroot | sed 's/\\[.*//')\" = ${PP}3 && test \"\$(findmnt -no FSTYPE /sysroot)\" = xfs"
    else
    check "/sysroot is kylin-vg's root LV, in $MAP" on root "test \"\$(findmnt -no SOURCE /sysroot | sed 's/\\[.*//')\" = /dev/mapper/kylin--vg-root && test -e /dev/mapper/$MAP"
    fi
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, \\EFI\\openkylin\\" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qiE 'EFI.openkylin.(grub|shim)x64.efi'"
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    if [[ -n $GUEST_OUT && $LAYOUT == custom ]]; then
        echo "== openkylin: the disk alone (HoltTest's guest, ${GUEST_MEM} MiB), from NVRAM, nothing typed (no LUKS volume)"
        vm openkylin
    elif [[ -n $GUEST_OUT ]]; then
        echo "== openkylin: the disk alone (HoltTest's guest, ${GUEST_MEM} MiB), from NVRAM, the passphrase typed"
        vm openkylin
    elif [[ $LAYOUT == custom ]]; then
        echo "== openkylin: the disk and $BIG, from NVRAM, nothing typed (no LUKS volume)"
        vm openkylin drive
    else
        echo "== openkylin: the disk and $BIG, from NVRAM, the passphrase typed"
        vm openkylin drive
    fi
    [[ $LAYOUT == custom ]] || typer openkylin 30 45 60 80 100 130 160 200 240
    shots openkylin 20 40 60 90
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        booted openkylin
        on root 'cat /usr/lib/os-release; hostname; systemctl is-enabled ssh.service avahi-daemon.service; findmnt -R /; findmnt -R /sysroot;
                 lsblk -o NAME,SIZE,TYPE,FSTYPE,FSVER,LABEL,PARTLABEL; swapon --show; cat /etc/fstab /etc/crypttab; cryptsetup status '"$MAP"';
                 lvs --units m; ls -la /boot /boot/loader/ /boot/loader/entries/; cat /boot/loader/entries/*.conf; find /boot/efi -type f | sort;
                 grep -E "^GRUB_" /etc/default/grub; grep -E "^MODULES=" /etc/initramfs-tools/initramfs.conf; cat /proc/cmdline;
                 ostree admin status; ls -la /run/ostree-booted; id bko; uname -r' >"$W/openkylin-facts.txt" 2>&1 || true
        check "os-release says openKylin 3.0" sh -c "grep -qx 'ID=openkylin' '$W/openkylin-facts.txt' && grep -qx 'VERSION_ID=\"3.0\"' '$W/openkylin-facts.txt'"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "sshd and avahi are enabled" on root 'systemctl is-enabled -q ssh.service && systemctl is-enabled -q avahi-daemon.service'
        if [[ $LAYOUT == custom ]]; then
            custom_booted openkylin
        else
        check "$MAP: LUKS2 on $LUKSP (GPT SYSROOT), sm4-xts-plain64, a 256-bit key" \
            on root "cryptsetup status $MAP | grep -qE '^ +cipher: +sm4-xts-plain64\$' && cryptsetup status $MAP | grep -qE '^ +keysize: +256 (\\[bits\\]|bits)\$' &&
                     test \"\$(cryptsetup luksDump $LUKSP | sed -n 's/^Version:\\s*//p')\" = 2 && test \"\$(lsblk -dno PARTLABEL $LUKSP)\" = SYSROOT"
        check "kylin-vg's LVs root, data, backup and swap (labels SYSROOT, DATA, KYLIN-BACKUP, SWAP); the swap LV in use" \
            on root 'test "$(lvs --noheadings -o lv_name kylin-vg | tr -d " " | sort | tr "\n" " ")" = "backup data root swap " &&
                     for x in root:SYSROOT data:DATA backup:KYLIN-BACKUP swap:SWAP; do test "$(blkid -o value -s LABEL /dev/mapper/kylin--vg-${x%%:*})" = "${x#*:}" || exit 1; done &&
                     swapon --show=NAME --noheadings | xargs -r -n 1 readlink -f | grep -qxF "$(readlink -f /dev/mapper/kylin--vg-swap)"'
        check "/boot ext4 SYSBOOT (GPT boot), /boot/efi vfat ESP (GPT EFI), /data the data LV, /home and /root from /data" \
            on root 'b=$(findmnt -no SOURCE /boot | sed "s/\[.*//"); test "$(lsblk -no LABEL "$b")" = SYSBOOT && test "$(lsblk -no PARTLABEL "$b")" = boot &&
                     e=$(findmnt -no SOURCE /boot/efi); test "$(findmnt -no FSTYPE /boot/efi)" = vfat && test "$(lsblk -no LABEL "$e")" = ESP && test "$(lsblk -no PARTLABEL "$e")" = EFI &&
                     test "$(findmnt -no SOURCE /data | sed "s/\[.*//")" = /dev/mapper/kylin--vg-data &&
                     findmnt -no SOURCE /home | grep -q "kylin--vg-data\[/home\]" && findmnt -no SOURCE /root | grep -q "kylin--vg-data\[/root\]"'
        check "crypttab: $MAP PARTUUID=<p3> none luks, its only line" \
            on root "test \"\$(grep -v '^\\s*#' /etc/crypttab | grep -v '^\\s*\$')\" = \"$MAP PARTUUID=\$(blkid -o value -s PARTUUID $LUKSP) none luks\""
        fi
        check "no installer package (kylin-os-installer, casper)" \
            on root '! dpkg-query -W -f "\${db:Status-Status} \${Package}\n" kylin-os-installer casper ukui-installer-wayland 2>/dev/null | grep -q "^installed "'
        check "the user bko (sudo)" on root 'id -nG bko | tr " " "\n" | grep -qx sudo'
        [[ -z $PASS ]] || check "the passphrase is in no file of /etc, /root, /var/log, /var/tmp, /data or /boot" no_leak /etc /root /var/log /var/tmp /data /boot
        echo "  /run/ostree-booted: $(on root 'test -e /run/ostree-booted && echo exists || echo absent' || true)"
        if [[ -z $GUEST_OUT ]]; then
            echo "== openkylin: BackShot1's bs1-adopt, twice"
            if [[ $LAYOUT == custom ]]; then adopt_custom; else adopt; fi
            on root "umount $B" || true
        fi
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        echo "  FAIL  the installed disk never answered on SSH (console-openkylin.log, typer-openkylin.log, screen-openkylin-*.png)"
        fails+=(openkylin-boot)
    fi
    vm_kill
fi

# --layout custom: no LUKS volume, so no drive or nodrive boots; with
# GUEST_OUT (the openkylin-custom guest) the folder below, as the default
# layout's.
if [[ $LAYOUT == custom && -z $GUEST_OUT ]]; then
    if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
    echo PASS
    exit 0
fi

if ((${#fails[@]} == 0)) && [[ -n $GUEST_OUT ]]; then
    # HoltTest's guest: the disk as that boot left it (powered off by
    # systemd), and the store it booted from.
    echo "== guest: $GUEST_OUT"
    check "the installed system powered itself off (a clean disk to copy)" test "$off_clean" = 1
    if command -v virt-fw-vars >/dev/null; then
        check "the store has an entry for \\EFI\\openkylin\\grubx64.efi on a partition (ht1.sh's GV_ENTRY)" \
            sh -c "virt-fw-vars -i '$W/vars.fd' --print 2>/dev/null | grep -E '^Boot[0-9A-F]{4} ' | grep -qi 'devpath=Partition(.*EFI.openkylin.grubx64.efi'"
    else
        echo "  note  no virt-fw-vars here: the store's entry not read back (the boot above came through it)"
    fi
    ((${#fails[@]})) ||
        check "the guest's folder is made (NAME.qcow2, uefi-vars.fd, vm-run-options, id_ed25519${PASS:+, luks-passphrase})" \
            guest_dir "$INTERNAL" "$W/vars.fd" "$K" "$PASS" "$GUEST_OUT"
elif ((${#fails[@]} == 0)) && [[ $family == D ]]; then
    echo "== openkylin-drive: the disk and $BIG, nothing typed"
    t0=$SECONDS
    vm openkylin-drive drive
    shots openkylin-drive 20 35 50 80 120
    if wait_ssh root 300; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, nothing typed"
        booted openkylin-drive
        on root "$MOUNT_BIG && bash $BS1/bs1-verify --unlock" >"$W/unlock-drive.txt" 2>&1 || true
        cat "$W/unlock-drive.txt"
        check "bs1-verify --unlock: UNLOCK=drive, $MAP drive" sh -c "grep -qx UNLOCK=drive '$W/unlock-drive.txt' && grep -qx '  $MAP drive' '$W/unlock-drive.txt'"
        on root "umount $B" || true
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the disk never answered on SSH with $BIG and nothing typed (screen-openkylin-drive-*.png)"
        fails+=(openkylin-drive-boot)
    fi
    vm_kill
elif ((${#fails[@]} == 0)); then
    echo "== openkylin-drive: skipped (family ${family:-none}: every boot asks for the passphrase)"
fi

if ((${#fails[@]} == 0)) && [[ -z $GUEST_OUT ]]; then
    echo "== openkylin-nodrive: the disk alone, the passphrase typed${family:+ (family $family)}"
    t0=$SECONDS
    vm openkylin-nodrive
    if [[ $family == D ]]; then typer openkylin-nodrive 60 75 90 110 140 170 210 250
    else typer openkylin-nodrive 30 45 60 80 100 130 160 200 240; fi
    shots openkylin-nodrive 20 45 70 100
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed"
        booted openkylin-nodrive
        on root 'mkdir -p -m 700 /run/bs1-check' || true
        timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/ || true
        on root 'bash /run/bs1-check/bs1-verify --unlock' >"$W/unlock-nodrive.txt" 2>&1 || true
        cat "$W/unlock-nodrive.txt"
        check "bs1-verify --unlock: typed, not the drive (UNLOCK=attended, $MAP typed)" \
            sh -c "grep -qx UNLOCK=attended '$W/unlock-nodrive.txt' && grep -qx '  $MAP typed' '$W/unlock-nodrive.txt'"
        check "the passphrase is in no file of /etc, /root, /var/log, /var/tmp, /data or /boot" no_leak /etc /root /var/log /var/tmp /data /boot
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        echo "  FAIL  the disk alone never answered on SSH with the passphrase typed (screen-openkylin-nodrive-*.png, typer-openkylin-nodrive.log)"
        fails+=(openkylin-nodrive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
