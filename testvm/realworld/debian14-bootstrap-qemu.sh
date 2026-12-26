#!/usr/bin/env bash
# Rehearse debian14-bootstrap.sh end to end in QEMU: the rescue stick
# installs Debian 14 "forky" (testing) onto a blank NVMe disk the way d-i
# does it with encrypted volumes (debootstrap from the netinst ISO, LUKS2
# under /, /home and the ZFS pool tank, a plain /boot and swap), from the
# ISO on a fake mybig512; then that disk boots shim by the NVRAM entry
# grub-install made, the passphrase typed on the keyboard at the initramfs's
# prompt (cryptsetup-initramfs asks on the screen, not the serial port);
# then BackShot1's bs1-adopt, whose family D (bs1-luks: initramfs-tools'
# cryptroot, BackShot1's keyscript) makes the root's volume unlock from that
# drive, /home's and tank's being their own (key files on the root;
# docs/design/debian14.md).  On a KVM host with a route to deb.debian.org,
# through QEMU's user network:
#
#   debian14-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO debian-testing-amd64-netinst.iso (its sha256 is checked by
# debian14-bootstrap.sh; DEBIAN14_ISO_SHA256=SUM, set here, is passed on to
# it for another weekly build).  Everything is written in WORK_DIR: the
# stick's copy (with a fresh key added by stick/add-ssh-key.sh), a 40 GiB
# NVMe disk (serial BKODEB14TEST), a fake mybig512 (USB, GPT, one 12 GiB XFS
# partition labelled mybig512, as the A100's), OVMF's variables, keys,
# console logs, screendumps.  The drive is staged over SSH as mybig512 is:
# the ISO and the script in backshot1/debian14/, the keys in
# backshot1/keys/ with a fresh disk-passphrase (24 lower-case letters and
# digits, which QEMU's sendkey names as themselves; no final newline, as
# BackShot1 keeps it).  The firmware is OVMF's Secure Boot build with an
# empty store, so Secure Boot is off but supported, as on the A100 (zfs-dkms's
# module isn't signed by a key the firmware knows).  8 GiB of RAM.  Four
# boots:
#
#   rescue   the stick, the blank disk and the drive: debian14-bootstrap.sh;
#            then the teardown: nothing of the disk or /run/bko-debian14
#            still mounted, in any process's mount namespace, no _crypt
#            mapping left open, the pool tank not imported, no loop device
#            left on the ISO, an NVRAM entry for \EFI\debian\shimx64.efi, and
#            the drive unmounts
#   debian14 the disk and the drive, from NVRAM, the passphrase typed blind
#            (omarchy/type-luks-passphrase.py) until root's SSH answers with
#            the fixed host key; then the boot finished with no failed unit,
#            the firmware booted \EFI\debian\shimx64.efi, and the layout: the
#            ESP (512 MiB at 1 MiB) vfat at /boot/efi, /boot ext4 on p2, /
#            XFS on nvme0n1p3_crypt, /home btrfs on nvme0n1p4_crypt, the pool
#            tank on nvme0n1p5_crypt (ONLINE, mounted at /tank, imported from
#            /etc/zfs/zpool.cache, zfs-dkms's module), all three LUKS2, the
#            swap on p6 (plain, 4 GiB, the resume device); fstab's lines by
#            UUID and crypttab's three; the key files (400, 512 bytes) open
#            p4 and p5; the initramfs has no key file and opens only the
#            root's volume; GRUB's stock command line, no cryptomount;
#            EFI/debian's shim, GRUB, mm and stub; os-release forky; the user
#            tester (sudo), root locked; ssh and avahi enabled.  Then
#            BackShot1's scripts staged on the drive as `backshot1 stage`
#            does (bs1.conf: deb14test, BKODEB14TEST, mybig512); bs1-adopt
#            (sshd -T lets root in by key; the record family D,
#            initramfs-tools, nvme0n1p3_crypt:<UUID>:D, /home's and tank's
#            volumes own, the key on mybig512's XFS; crypttab's root line the
#            installer's with BackShot1's keyscript after its luks,discard,
#            the other two lines unchanged; the remade initrd has the
#            keyscript and the record); bs1-adopt again (nothing changed or
#            remade); the passphrase in neither log
#   debian14-drive    the disk and the drive, nothing typed: it answers, /home
#                     and /tank are mounted, and bs1-verify --unlock says
#                     UNLOCK=drive
#   debian14-nodrive  the disk alone: the passphrase typed after the
#                     keyscript's 30 s wait, bs1-verify --unlock (from a copy
#                     in /run) says it was typed; the passphrase in no file of
#                     /etc, /root, /var/log, /boot or /home
#
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR instead: a
# cool disk, as cmp-run.sh's "!" does, where a small host's RAM disk can't
# hold the install.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it
# isn't ../../stick's.  PORT (default 3047, which no other bootstrap
# rehearsal takes) must be free on 127.0.0.1; vm() checks it.
#
# DEBIAN14_GUEST=NAME, for testvm/make-debian14.sh (a rehearsal never sets
# it), installs the test guest NAME: the rescue boot as above, its checks
# made, with the host name NAME, a 32 GiB virtio disk (vda, the same
# serial: the farm's bus; the mappings vda3_crypt, vda4_crypt, vda5_crypt),
# OVMF without Secure Boot (vm-run --no-secure-boot's firmware, on the same
# variable store: grub-install's NVRAM entry is the only way to EFI/debian)
# and the network card first, in vm-run's PCI slot (2), so the interface
# the bootstrap writes in /etc/network/interfaces is the farm's; then the
# debian14 boot alone (the disk only, the passphrase typed blind as above),
# its checks made, and, in BackShot1's adopt's place, the script
# DEBIAN14_GUEST_SETUP=FILE run as root on it (bash -s, its output in
# WORK_DIR/guest-setup.log), which makes the later boots ask for the
# passphrase on the serial console.  No drive or nodrive boot.  Prints
# INSTALLED in PASS's place; WORK_DIR/keys (id_ed25519, disk-passphrase),
# WORK_DIR/vars.fd and DISK_DIR/internal.qcow2 are then the guest's.
#
# Run it under `cmp-run.sh --reserve 10 16` with WEAR_TAG=debian14:rehearse,
# WORK_DIR /mnt/bko-ram/debian14-rehearse and
# DISK_DIR=/bkoscratch/debian14-rehearse, on a host `testvm/pick-host
# --reserve 10 16` gives (estimates: QEMU's 8 GiB and its overhead; in
# WORK_DIR the stick's copy and the fake mybig512 holding the 1 GiB ISO; the
# 40G qcow2 in DISK_DIR).  This script can't tell whether it runs under a
# reservation.  A pass deletes the bulk (the fake drive with the ISO and the
# keys' copies, the NVMe image, the stick's copy); a failure keeps it all for
# a look: testvm/janitor-rules.tsv archives /bkoscratch/debian14-rehearse
# and only lists /mnt/bko-ram/debian14-rehearse (/mnt/bko-ram is
# protected), so move a failure's WORK_DIR there by hand.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: debian14-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-3047}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKODEB14TEST HOST=deb14test
GUEST=${DEBIAN14_GUEST:-}       # a guest's install (above)
TDEV=nvme0n1 SIZE=40G           # the target disk
if [[ -n $GUEST ]]; then
    [[ -n ${DEBIAN14_GUEST_SETUP:-} && -s $DEBIAN14_GUEST_SETUP ]] ||
        { echo "debian14-bootstrap-qemu: DEBIAN14_GUEST needs DEBIAN14_GUEST_SETUP, the guest's setup script" >&2; exit 2; }
    HOST=$GUEST TDEV=vda SIZE=32G
fi
# PP: the target's partitions' prefix, as the bootstrap's part() names them
# (nvme0n1p3, vda3).
case $TDEV in *[0-9]) PP=${TDEV}p ;; *) PP=$TDEV ;; esac
RMAP=${PP}3_crypt HMAP=${PP}4_crypt TMAP=${PP}5_crypt   # partman-crypto's names
BIG=mybig512                   # bs1.conf's BACKUP_LABEL, as the A100's was
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/debian14
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "debian14-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi hold xcheck zimaos"
# The record's fields as the rehearsal prints them (REC_FIELDS, run on the
# guest after sourcing /etc/backshot1/luks-unlock), and what bs1-adopt must
# have written for the root's UUID (want_record): family D,
# initramfs-tools, the key on the drive's XFS; and its own= list
# (want_own HOME_UUID TANK_UUID, in either order).
REC_FIELDS='echo "family=$family generator=$generator volumes=$volumes label=$label path=$path fstype=$fstype"; echo "own=$own"'
want_record() { echo "family=D generator=initramfs-tools volumes=$RMAP:$1:D label=$BIG path=/backshot1/keys/disk-passphrase fstype=xfs"; }
want_own() { printf '%s\n' "own=$HMAP:$1 $TMAP:$2" "own=$TMAP:$2 $HMAP:$1"; }
# want_crypttab UUID: the root's crypttab line after bs1-adopt: the
# installer's with BackShot1's keyscript after its luks,discard,
# tab-separated as bs1-luks's lk_tab_edit writes it.
want_crypttab() { printf '%s\tUUID=%s\tnone\tluks,discard,keyscript=/usr/local/lib/backshot1/unlock-key\n' "$RMAP" "$1"; }

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C debian14-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@debian14-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'debian14-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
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
      -o HostKeyAlias=debian14-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=debian14-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
vm() {      # vm NAME [rescue|drive]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "nvme,drive=internal,serial=$SERIAL")
    local big=(-drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512")
    # Secure Boot's firmware with an empty store (off, but supported, as on
    # the A100); a guest's: vm-run --no-secure-boot's, on a virtio disk.
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    # shellcheck disable=SC2054  # QEMU's own commas
    local nic=(-netdev "user,id=n,hostfwd=tcp:127.0.0.1:$PORT-:22" -device virtio-net-pci,netdev=n) first=()
    if [[ -n $GUEST ]]; then
        d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "virtio-blk-pci,drive=internal,serial=$SERIAL")
        fw=(-machine q35 -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd")
        # The card first, in vm-run's slot (its -nic's, after the VGA's):
        # enp0s2, the name the bootstrap writes in /etc/network/interfaces
        # (the rescue's), as mageia-bootstrap-qemu.sh's guest has it.
        nic[3]+=,addr=0x2; first=("${nic[@]}"); nic=()
    fi
    case ${2:-} in
    rescue) d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1" "${big[@]}") ;;
    drive) d+=("${big[@]}") ;;
    esac
    # The port free, so another session's VM on this host is never reached.
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$PORT" 2>/dev/null ||
        die "127.0.0.1:$PORT is taken (another session's VM?): give another PORT"
    # The monitor, for the keyboard (type-luks-passphrase.py), and QMP, for
    # screendumps.
    rm -f "$W/monitor-$1.sock" "$W/qmp-$1.sock"
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none \
        -monitor "unix:$W/monitor-$1.sock,server,nowait" -qmp "unix:$W/qmp-$1.sock,server,nowait" \
        "${fw[@]}" -drive "if=pflash,format=raw,unit=1,file=$W/vars.fd" \
        ${first[@]+"${first[@]}"} -device qemu-xhci,id=usb -device virtio-rng-pci "${d[@]}" \
        ${nic[@]+"${nic[@]}"} \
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
# shots NAME SECONDS...: one after each (in the background).  The
# initramfs's prompt is on the screen only (GRUB's stock command line has
# no serial console).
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

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
# The drive staged as mybig512 is (backshot1/README.md): the script and the
# ISO in backshot1/debian14/, the keys in backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/debian14-bootstrap.sh" "$P/debian14-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
envs=""
if [[ -n ${DEBIAN14_ISO_SHA256:-} ]]; then
    [[ $DEBIAN14_ISO_SHA256 =~ ^[0-9a-f]{64}$ ]] || die "DEBIAN14_ISO_SHA256 isn't a sha256"
    envs="DEBIAN14_ISO_SHA256=$DEBIAN14_ISO_SHA256"
fi
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n env $envs bash -c 'cd / && bash $P/debian14-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  debian14-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^debootstrap|^OpenZFS: |^initramfs: |^network: |^standard task|^note: |^os-release: ' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "debian14-bootstrap.sh ran to the end" grep -qx BKO-DEBIAN14-INSTALL-OK "$W/bootstrap.log"
check "the initramfs opens only the root's volume, typed" grep -qx "initramfs: cryptroot opens $RMAP (typed), and nothing else" "$W/bootstrap.log"
check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|_crypt'"
check "no _crypt mapping is left open" on backotter "! ls /dev/mapper | grep -q '_crypt\$'"
check "the pool tank isn't imported" on backotter "sudo -n sh -c '! zpool list -H -o name 2>/dev/null | grep -qx tank'"
check "nothing of the bootstrap's /run/bko-debian14 is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-debian14' && ! test -e /run/bko-debian14"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-debian14 /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-debian14\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "grub-install made an NVRAM entry for \\EFI\\debian\\shimx64.efi" grep -qi 'EFI.debian.shimx64.efi' "$W/efibootmgr-rescue.txt"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/systemd/sleep.conf.d/* /root/.ssh/authorized_keys 2>&1'
LUKS_FILES='sha256sum /etc/crypttab /etc/initramfs-tools/hooks/backshot1 /boot/initrd.img-* /etc/backshot1/luks-unlock /etc/backshot1/orig/* /usr/local/lib/backshot1/* 2>&1'
uuid='' huuid='' tuuid=''
# volumes: the LUKS UUIDs of the root's, /home's and tank's volumes.
volumes() {
    uuid=$(on root "cryptsetup luksUUID /dev/${PP}3" || true)
    huuid=$(on root "cryptsetup luksUUID /dev/${PP}4" || true)
    tuuid=$(on root "cryptsetup luksUUID /dev/${PP}5" || true)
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
    on root ". /etc/backshot1/luks-unlock && { $REC_FIELDS; }" >"$W/luks-record.txt" 2>&1 || true
    cat "$W/luks-record.txt"
    check "the record: $(want_record "$uuid")" grep -qxF "$(want_record "$uuid")" "$W/luks-record.txt"
    check "the record: /home's and tank's volumes own (their key files)" grep -qxF -f <(want_own "$huuid" "$tuuid") "$W/luks-record.txt"
    on root 'cat /etc/crypttab' >"$W/crypttab.adopted" 2>&1 || true
    check "crypttab: the root's line the installer's with BackShot1's keyscript after luks,discard; /home's and tank's unchanged" \
        sh -c 'test "$(grep -cv "^#" "$1")" = 3 && grep -qxF "$2" "$1" &&
               test "$(grep -vE "^(#|$3[[:space:]])" "$1")" = "$(grep -vE "^(#|$3[[:space:]])" "$4")"' sh \
            "$W/crypttab.adopted" "$(want_crypttab "$uuid")" "$RMAP" "$W/crypttab.installed"
    check "the installer's crypttab kept for --luks-off" \
        on root "cmp -s /etc/backshot1/orig/%etc%crypttab /dev/stdin" <"$W/crypttab.installed"
    check "the keyscript is the drive's bs1-unlock-key; the initramfs-tools hook backshot1 adds the drive's modules (xfs)" \
        on root "test -x /usr/local/lib/backshot1/unlock-key && cmp -s /usr/local/lib/backshot1/unlock-key $BS1/bs1-unlock-key &&
                 test -x /etc/initramfs-tools/hooks/backshot1 && grep -q 'manual_add_modules' /etc/initramfs-tools/hooks/backshot1 &&
                 grep -qw xfs /etc/initramfs-tools/hooks/backshot1"
    on root 'lsinitramfs "/boot/initrd.img-$(uname -r)" | sed "s|^\./||"' >"$W/initrd-list.txt" 2>&1 || true
    check "the remade initrd has the keyscript and the record, and no key file" \
        sh -c "grep -qx usr/local/lib/backshot1/unlock-key '$W/initrd-list.txt' && grep -qx etc/backshot1/luks-unlock '$W/initrd-list.txt' &&
               ! grep -qE '(^|/)cryptsetup-keys\\.d(/|\$)|_crypt\\.key\$' '$W/initrd-list.txt'"
    on root 'd=$(mktemp -d /tmp/bko-initrd.XXXXXX) && unmkinitramfs "/boot/initrd.img-$(uname -r)" "$d" &&
             find "$d" -path "*/cryptroot/crypttab" -exec cat {} +; rc=$?; rm -rf "$d"; exit $rc' >"$W/initrd-crypttab.txt" 2>&1 || true
    check "the initrd's cryptroot/crypttab gives $RMAP BackShot1's keyscript, and has no other volume" \
        sh -c "grep -qE '^${RMAP}[[:space:]].*keyscript=/usr/local/lib/backshot1/unlock-key' '$W/initrd-crypttab.txt' &&
               ! grep -qE '^($HMAP|$TMAP)[[:space:]]' '$W/initrd-crypttab.txt'"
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

# booted NAME: a boot's checks (facts in WORK_DIR/NAME-facts.txt): it
# finished, no unit failed, / /home /tank on their volumes, the firmware
# booted EFI/debian's shim.
booted() {
    local n=$1 cur
    ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/$n-state.txt" 2>&1 || true
    on root 'systemctl --failed --no-legend --plain' >"$W/$n-failed.txt" 2>&1 || true
    on root 'efibootmgr -v | grep -Ev "^ +(dp|data):"; findmnt -R /; cat /etc/crypttab /proc/cmdline /proc/swaps; zpool status -P tank' \
        >"$W/$n-facts.txt" 2>&1 || true
    check "the boot finished: $(cat "$W/$n-state.txt")" grep -qxE 'running|degraded' "$W/$n-state.txt"
    check "no unit failed: $(tr '\n' ' ' <"$W/$n-failed.txt")" test ! -s "$W/$n-failed.txt"
    check "/ on /dev/mapper/$RMAP, /home on $HMAP, /tank the pool tank on $TMAP" \
        on root "test \"\$(findmnt -no SOURCE /)\" = /dev/mapper/$RMAP && test \"\$(findmnt -no SOURCE /home)\" = /dev/mapper/$HMAP &&
                 test \"\$(findmnt -no SOURCE,FSTYPE /tank | tr -s ' ')\" = 'tank zfs' &&
                 zpool status -P tank | grep -qE '^[[:space:]]+/dev/mapper/${TMAP}[[:space:]]+ONLINE'"
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, \\EFI\\debian\\shimx64.efi" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qi 'EFI.debian.shimx64.efi'"
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    if [[ -n $GUEST ]]; then
        # On the rescue boot's store, as kubuntu's guest: grub-install's
        # NVRAM entry is the only way to EFI/debian (no EFI/BOOT copy).
        echo "== debian14: the guest's disk alone, from NVRAM, the passphrase typed at the initramfs's prompt"
        vm debian14
    else
        echo "== debian14: the disk and $BIG, from NVRAM, the passphrase typed at the initramfs's prompt"
        vm debian14 drive
    fi
    typer debian14 25 40 55 75 100 130 170 210
    shots debian14 15 30 45 70 120
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        volumes
        booted debian14
        on root 'cat /usr/lib/os-release; hostname; systemctl is-enabled ssh.service avahi-daemon.service zfs-import-cache.service;
                 findmnt -R /; lsblk -o NAME,SIZE,FSTYPE,FSVER,UUID,PARTTYPE; swapon --show; cat /etc/fstab /etc/crypttab;
                 for d in /dev/'"$PP"'3 /dev/'"$PP"'4 /dev/'"$PP"'5; do cryptsetup luksDump $d | grep -E "^Version|^\s+[0-9]+: luks2|cipher:"; done;
                 ls -la /boot /etc/cryptsetup-keys.d; find /boot/efi -type f | sort; grep -E "^GRUB_" /etc/default/grub;
                 grep -E "^\s*(menuentry|submenu|linux) " /boot/grub/grub.cfg; cat /proc/cmdline; cat /sys/power/resume;
                 zpool status -P tank; zpool get -H compatibility,cachefile tank; zfs version; modinfo -n zfs; id tester; uname -r' \
            >"$W/debian14-facts-2.txt" 2>&1 || true
        cat "$W/debian14-facts-2.txt" >>"$W/debian14-facts.txt"
        check "os-release: ID=debian, VERSION_CODENAME=forky" sh -c "grep -qx 'ID=debian' '$W/debian14-facts.txt' && grep -qx 'VERSION_CODENAME=forky' '$W/debian14-facts.txt'"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "ssh and avahi are enabled" on root 'systemctl is-enabled -q ssh.service && systemctl is-enabled -q avahi-daemon.service'
        check "/ XFS, /home btrfs, tank on LUKS2 volumes p3, p4, p5" \
            on root "test \"\$(findmnt -no FSTYPE /)\" = xfs && test \"\$(findmnt -no FSTYPE /home)\" = btrfs &&
                     for d in /dev/${PP}3 /dev/${PP}4 /dev/${PP}5; do
                         test \"\$(cryptsetup luksDump \$d | sed -n 's/^Version:\\s*//p')\" = 2 || exit 1
                     done"
        check "the ESP vfat at /boot/efi (p1, 512 MiB at 1 MiB), /boot ext4 on p2, the swap p6 plain (4 GiB) and on, the resume device" \
            on root "test \"\$(findmnt -no FSTYPE,SOURCE /boot/efi | tr -s ' ')\" = 'vfat /dev/${PP}1' &&
                     test \"\$(cat /sys/class/block/${PP}1/start)\" = 2048 && test \"\$(cat /sys/class/block/${PP}1/size)\" = 1048576 &&
                     test \"\$(findmnt -no FSTYPE,SOURCE /boot | tr -s ' ')\" = 'ext4 /dev/${PP}2' &&
                     test \"\$(swapon --show=NAME --noheadings --raw)\" = /dev/${PP}6 &&
                     test \"\$(cat /sys/class/block/${PP}6/size)\" = 8388608 &&
                     test \"\$(cat /sys/power/resume)\" = \"\$(lsblk -dno MAJ:MIN /dev/${PP}6 | tr -d ' ')\""
        check "fstab by UUID with d-i's options; crypttab: the root none, /home and tank their key files" \
            on root "grep -qE '^UUID=\\S+ +/ +xfs +defaults +0 +0$' /etc/fstab && grep -qE '^UUID=\\S+ +/boot +ext4 +defaults +0 +2$' /etc/fstab &&
                     grep -qE '^UUID=\\S+ +/boot/efi +vfat +umask=0077 +0 +1$' /etc/fstab && grep -qE '^UUID=\\S+ +/home +btrfs +defaults +0 +0$' /etc/fstab &&
                     grep -qE '^UUID=\\S+ +none +swap +sw +0 +0$' /etc/fstab && ! grep -q tank /etc/fstab &&
                     test \"\$(grep -cv '^#' /etc/crypttab)\" = 3 &&
                     grep -qx '$RMAP UUID=$uuid none luks,discard' /etc/crypttab &&
                     grep -qx '$HMAP UUID=$huuid /etc/cryptsetup-keys.d/$HMAP.key luks,discard' /etc/crypttab &&
                     grep -qx '$TMAP UUID=$tuuid /etc/cryptsetup-keys.d/$TMAP.key luks,discard' /etc/crypttab"
        check "the key files (400, 512 bytes) open p4 and p5; the root's volume has one key slot" \
            on root "for m in $HMAP:4 $TMAP:5; do f=/etc/cryptsetup-keys.d/\${m%:*}.key;
                         test \"\$(stat -c %a.%s \$f)\" = 400.512 && cryptsetup open --test-passphrase --key-file=\$f /dev/${PP}\${m#*:} || exit 1
                     done; test \"\$(cryptsetup luksDump /dev/${PP}3 | grep -cE '^\\s+[0-9]+: luks2')\" = 1"
        check "the pool: zfs-dkms's module, imported from /etc/zfs/zpool.cache, mounted at /tank" \
            on root 'modinfo -n zfs | grep -q /updates/dkms/ && test -s /etc/zfs/zpool.cache && systemctl is-active -q zfs-import-cache.service &&
                     test "$(zfs get -H -o value mountpoint tank)" = /tank && test "$(zfs get -H -o value mounted tank)" = yes'
        check "the initramfs: no key file; GRUB: no cryptomount, no GRUB_ENABLE_CRYPTODISK, the stock command line" \
            on root 'l=$(lsinitramfs /boot/initrd.img-$(uname -r)) && grep -qE "^(\./)?cryptroot/crypttab$" <<<"$l" &&
                     ! grep -qE "(^|/)cryptsetup-keys\.d(/|$)|_crypt\.key$" <<<"$l" &&
                     ! grep -q cryptomount /boot/grub/grub.cfg && ! grep -q ENABLE_CRYPTODISK /etc/default/grub &&
                     grep -qx "GRUB_CMDLINE_LINUX_DEFAULT=\"quiet\"" /etc/default/grub'
        check "the ESP: EFI/debian's shim, GRUB, mm and stub, and no EFI/BOOT (d-i's default)" \
            on root 'e=/boot/efi/EFI/debian; for f in shimx64.efi grubx64.efi mmx64.efi grub.cfg; do test -s $e/$f || exit 1; done &&
                     test -z "$(find /boot/efi/EFI -mindepth 1 -maxdepth 1 -iname boot)"'
        check "the user tester (sudo), its password in /root/tester-password (600); root locked" \
            on root 'id -nG tester | tr " " "\n" | grep -qx sudo && test "$(stat -c %a /root/tester-password)" = 600 &&
                     case $(getent shadow root | cut -d: -f2) in "!"*|"*"*) ;; *) exit 1 ;; esac'
        check "ifupdown brings the network up (networking.service), DHCP" on root 'systemctl is-active -q networking.service && grep -q "inet dhcp" /etc/network/interfaces'
        check "the passphrase is in no file of /etc, /root, /boot or /home" no_leak /etc /root /boot /home
        if [[ -n $GUEST ]]; then
            echo "== $GUEST: the guest's setup (guest-setup.log)"
            if ((${#fails[@]} == 0)); then
                set +e
                ON_TIMEOUT=1800 on root 'bash -s' <"$DEBIAN14_GUEST_SETUP" >"$W/guest-setup.log" 2>&1
                rc=$?
                set -e
                check "the guest's setup ran (exit $rc)" test "$rc" = 0
                check "the passphrase is not in guest-setup.log" sh -c "! grep -qaF -f '$PASS' '$W/guest-setup.log'"
            fi
        else
            echo "== debian14: BackShot1's bs1-adopt, twice"
            adopt debian14
            on root "umount $B" || true
        fi
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        echo "  FAIL  the installed disk never answered on SSH (screen-debian14-*.png, typer-debian14.log)"
        fails+=(debian14-boot)
    fi
    vm_kill
fi
if [[ -n $GUEST ]]; then
    if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
    echo INSTALLED
    exit 0
fi

if ((${#fails[@]} == 0)); then
    echo "== debian14-drive: the disk and $BIG, nothing typed"
    t0=$SECONDS
    vm debian14-drive drive
    shots debian14-drive 20 35 50 80 120
    if wait_ssh root 300; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, nothing typed"
        booted debian14-drive
        on root "$MOUNT_BIG && bash $BS1/bs1-verify --unlock" >"$W/unlock-drive.txt" 2>&1 || true
        cat "$W/unlock-drive.txt"
        check "bs1-verify --unlock: UNLOCK=drive, $RMAP drive" sh -c "grep -qx UNLOCK=drive '$W/unlock-drive.txt' && grep -qx '  $RMAP drive' '$W/unlock-drive.txt'"
        on root "umount $B" || true
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the disk never answered on SSH with $BIG and nothing typed (screen-debian14-drive-*.png)"
        fails+=(debian14-drive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)); then
    echo "== debian14-nodrive: the disk alone, the passphrase typed after the keyscript's 30 s wait"
    t0=$SECONDS
    vm debian14-nodrive
    typer debian14-nodrive 60 75 90 110 140 170 210 250
    shots debian14-nodrive 20 45 70 100
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed"
        booted debian14-nodrive
        on root 'mkdir -p -m 700 /run/bs1-check' || true
        timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/ || true
        on root 'bash /run/bs1-check/bs1-verify --unlock' >"$W/unlock-nodrive.txt" 2>&1 || true
        cat "$W/unlock-nodrive.txt"
        check "bs1-verify --unlock: typed, not the drive (UNLOCK=attended, $RMAP typed)" \
            sh -c "grep -qx UNLOCK=attended '$W/unlock-nodrive.txt' && grep -qx '  $RMAP typed' '$W/unlock-nodrive.txt'"
        check "the passphrase is in no file of /etc, /root, /var/log, /boot or /home" no_leak /etc /root /var/log /boot /home
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        echo "  FAIL  the disk alone never answered on SSH with the passphrase typed (screen-debian14-nodrive-*.png, typer-debian14-nodrive.log)"
        fails+=(debian14-nodrive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
# A pass deletes the bulk (and the copies of the keys on the fake drive).
rm -f "$W/$BIG.raw" "$INTERNAL" "$W/stick.qcow2" "$W/stick.img"
echo PASS
