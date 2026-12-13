#!/usr/bin/env bash
# Rehearse zimaos-bootstrap.sh end to end in QEMU: the rescue stick installs
# ZimaOS 1.8.1 onto an NVMe disk made to look used (see "old disk" below)
# the way ZimaOS's own installer does,
# from the installer image on a fake mybig512, with BackShot1's offline seed
# (root's key, the fixed host key, the host name, sshd unthrottled); then that
# disk boots by the NVRAM entry the bootstrap made, twice, and root's SSH
# must answer both times.  NOT YET RUN (docs/design/zimaos.md: the user is
# asked before any rehearsal).  On a KVM host, through QEMU's user network
# (no route outside is needed; ZimaOS's own services try to reach theirs):
#
#   zimaos-bootstrap-qemu.sh TEST_IMG IMAGE WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (read, never
# written: the stick is TEST_IMG itself under qcow2 overlays, so it must stay
# where it is, unchanged, while WORK_DIR's disks are in use); IMAGE
# zimaos-x86_64-1.8.1_installer.img (its sha256 is checked by
# zimaos-bootstrap.sh).  Everything is written in WORK_DIR: the stick
# (stick-key.qcow2 over TEST_IMG, holding only stick/add-ssh-key.sh's fresh
# key, and stick.qcow2 over that for the boot's writes), a 32 GiB NVMe disk
# (serial BKOZIMATEST), a fake mybig512 (USB, GPT, one 40 GiB XFS partition
# labelled mybig512, as the Thinkpad's, in a sparse file), OVMF's variables,
# keys, screendumps.
# Every qcow2 and the fake mybig512 are attached with discard=unmap and
# detect-zeroes=unmap: zeroes written (the zeroing of p4-p6, mkfs's and
# ext4's inode tables, the installer's images) allocate nothing and read
# back as zeroes.
#
# Its space, at the end (MiB, the most it should take): the stick's overlays
# 512; internal.qcow2 3072 (p1's FAT 128, p2 24, p3's squashfs ~1640, p7,
# p8 and what ZimaOS's two boots write there, the old disk's metadata);
# mybig512.raw IMAGE's size + 512 (XFS's own, the log, the keys); the
# records 256.  With IMAGE ~1.9 GiB about 6 GiB; it stops at once (exit 2)
# when WORK_DIR's filesystem (and DISK_DIR's) has less free.  On the farm,
# in the RAM disk:
#
#   cd /mnt/bko-ram && WEAR_TAG=zimaos:bootstrap1 ~/backotter-work/cmp-run.sh --reserve 8 10 \
#       ~/backotter-work/zimaos-wt/testvm/realworld/zimaos-bootstrap-qemu.sh TEST_IMG \
#       ~/backotter-work/zimaos-wt/dl/zimaos-x86_64-1.8.1_installer.img /mnt/bko-ram/zimaos-bootstrap1
#
# (8 GiB of RAM disk, 10 of memory: one 8 GiB guest.)
#
# The drive is staged over SSH as mybig512 is: the image and the script in
# backshot1/zimaos/, the keys in backshot1/keys/.  The firmware is OVMF's
# Secure Boot build with an empty store, so Secure Boot is off but supported,
# as on the Thinkpad (ZimaOS's GRUB isn't signed).  8 GiB of RAM.  ZimaOS
# boots with only its own disk attached: its early init needs
# root=PARTUUID on one disk only.  Three boots:
#
#   rescue   the stick, the disk, the drive and a 64 MiB decoy (USB, one
#            partition carrying casaos-system1's fixed GUID).  First the
#            old disk, made on the stick, as the Thinkpad's NVMe holds an
#            earlier BackShot1 OS: a GPT with an ESP, a swap partition, a
#            LUKS2 partition left open (its ext4 inside, unmounted) and an
#            ext4 one; stale ext4 superblocks, outside any old partition,
#            where p4, p5 and p6 will start (so their zeroing is tested on
#            something, not on zeros); NVRAM entries OldOS and ZimaOS on the
#            old ESP.  Then zimaos-bootstrap.sh in the foreground, which must
#            refuse the decoy's fixed GUID and leave the old disk as it was;
#            the decoy's GUIDs randomised; then zimaos-bootstrap.sh --detach
#            (the Thinkpad's command), waited on through /run/bko-zimaos-run/
#            exit.  Then the teardown: nothing of the disk or /run/bko-zimaos
#            still mounted, in any process's mount namespace, no loop device
#            left on the image, the log copied onto the drive, the old LUKS
#            mapping closed, the old NVRAM entries gone and one NVRAM entry
#            ZimaOS for \EFI\BOOT\BOOTX64.EFI first in BootOrder, p4-p6
#            starting where the stale ext4 was and carrying no signature, the
#            drive unmounts
#   zimaos   the disk alone, from NVRAM (its first boot: MACHINE_ID empty,
#            casaos-first-boot.service), until root's SSH answers by key
#            with the fixed host key, then until systemd's startup is done
#            (systemctl is-system-running --wait: sshd isn't ordered after
#            casaos-first-boot, which sets the host name); then slot A booted (rauc.slot=A,
#            root=PARTUUID of casaos-system0), ZimaOS 1.8.1, /etc an overlay,
#            sshd enabled and active, sshd -T's root login by key only and no
#            per-source limit or penalty, the host name the seeded one
#            (hostname, /etc/hostname, after casaos-first-boot.service ran
#            the seed's ExecStartPost), the fixed host key, root's
#            authorized_keys in /DATA/.ssh, grubenv's MACHINE_ID written;
#            then SSH asked again after SETTLE s (default 180), when
#            ZimaOS's own services (zimaos, zimaos-user) have started, and 12
#            connections in a row from one address
#   zimaos-again  the disk alone again (not a first boot): root's SSH and
#            startup done, the
#            host name and sshd as above, the hostname helper's log written
#            once, zimaos-mark-good's result in grubenv (A_OK=1, A_TRY=0),
#            rauc status, the unit states; SSH asked again after SETTLE s
#
# What the boots print is recorded in WORK_DIR (facts-*.txt) for
# docs/design/zimaos.md's open questions.  ZimaOS's kernel says nothing on
# the serial port (CMDLINE.TXT: console=tty1 only), so the screen is dumped
# through QMP while it boots (screen-*.png).
#
# DISK_DIR=DIR puts the NVMe disk's image in DIR instead (a cool disk).
# ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it isn't ../../stick's.
# PORT defaults to 2985, which no other bootstrap rehearsal uses.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: zimaos-bootstrap-qemu.sh TEST_IMG IMAGE WORK_DIR [PORT]}
IMAGE=${2:?}
W=${3:?}
PORT=${4:-2985}
SETTLE=${SETTLE:-180}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOZIMATEST HOST=zimatest
TDEV=nvme0n1 SIZE=32G
SYSTEM0=8d3d53e3-6d49-4c38-8349-aff6859e82fd    # casaos-system0's fixed partition GUID
SYSTEM1=a3ec664e-32ce-4665-95ea-7ae90ce9aa20    # casaos-system1's: the decoy's
# Where p4, p5 and p6 start, in MiB (1 MiB, then 128M, 24M, 6144M, 24M,
# 6144M, sgdisk -a 2048): the old disk's stale ext4 goes there.
STALE_MIB=(6297 6321 12465)
BIG=mybig512                   # bs1.conf's BACKUP_LABEL, as the Thinkpad's (thinkpad.conf)
BIG_GIB=40                     # its XFS partition's size (below; zimaos-restore-qemu.sh's too)
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/zimaos
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "zimaos-bootstrap-qemu: $*" >&2; exit 1; }
harness() { echo "zimaos-bootstrap-qemu: HARNESS: $*" >&2; exit 2; }
# room DIR MIB WHAT [FILE...]: DIR's filesystem has MIB free, or a harness
# stop; the FILEs there (an earlier run's, which this one replaces) count as free.
room() {
    local free old=0
    free=$(df -Pk "$1" | awk 'NR == 2 { print int($4 / 1024) }')
    [[ $free =~ ^[0-9]+$ ]] || harness "can't read df of $1"
    if (($# > 3)); then old=$(du -ck "${@:4}" 2>/dev/null | awk 'END { print int($1 / 1024) }') || true; fi
    ((free + ${old:-0} >= $2)) || harness "$1's filesystem has $free MiB free (+${old:-0} of an earlier run's), and $3 needs $2 MiB (the header's estimate)"
}
# mib FILE: FILE's size in MiB, rounded up.
mib() { echo $(( ($(stat -Lc %s "$1") + 1048575) / 1048576 )); }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $IMAGE ]] || die "no $IMG or $IMAGE"
IMG=$(realpath "$IMG")
D=${DISK_DIR:-$W}
mkdir -p "$D"
D=$(cd "$D" && pwd)
[[ "$IMG$W$D" != *,* ]] || die "a comma in $IMG, $W or $D (QEMU's option syntax)"
# The header's estimate: WORK_DIR's files, and the NVMe disk where it goes.
need_w=$((512 + $(mib "$IMAGE") + 512 + 256)) need_d=3072
old_w=("$W/stick.img" "$W/stick-key.qcow2" "$W/stick.qcow2" "$W/$BIG.raw" "$W/decoy.raw")
if [[ $(stat -c %d "$W") == "$(stat -c %d "$D")" ]]; then
    room "$W" $((need_w + need_d)) "this rehearsal" "${old_w[@]}" "$D/internal.qcow2"
else
    room "$W" "$need_w" "this rehearsal's WORK_DIR" "${old_w[@]}"
    room "$D" "$need_d" "its NVMe disk (DISK_DIR)" "$D/internal.qcow2"
fi
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C zimaos-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@zimaos-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'zimaos-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"

# The stick, with no copy of TEST_IMG: add-ssh-key.sh writes only in
# partition 3 (BACKOTTER), so it runs on a sparse scratch file holding
# TEST_IMG's two GPTs and that partition alone; the partition then goes into
# stick-key.qcow2 (over TEST_IMG, read-only) at its own place, compared
# there.  stick.qcow2, over stick-key.qcow2, takes the boot's writes.
rm -f "$W/stick.img" "$W/stick-key.qcow2" "$W/stick.qcow2" "$W/stick-keys.raw"
read -r p3s p3n < <(sfdisk -J "$IMG" | python3 -I -c '
import json, sys
print(*next((p["start"], p["size"]) for p in json.load(sys.stdin)["partitiontable"]["partitions"] if p["node"].endswith("3")))') ||
    die "$IMG has no partition 3"
bytes=$(stat -Lc %s "$IMG")
truncate -s "$bytes" "$W/stick-keys.raw"
for r in "0 1048576" "$((bytes - 1048576)) 1048576" "$((p3s * 512)) $((p3n * 512))"; do
    read -r off len <<<"$r"
    dd if="$IMG" of="$W/stick-keys.raw" bs=1M iflag=skip_bytes,count_bytes oflag=seek_bytes skip="$off" seek="$off" count="$len" \
        conv=notrunc,sparse status=none || die "can't read $IMG"
done
"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}" --host-key "$K/ssh_host_ed25519_key" "$W/stick-keys.raw" "$K/id_ed25519.pub" >/dev/null
qemu-img create -q -f qcow2 -F raw -b "$IMG" "$W/stick-key.qcow2"
p3="driver=raw,offset=$((p3s * 512)),size=$((p3n * 512))"
qemu-img convert -n --image-opts "$p3,file.driver=file,file.filename=$W/stick-keys.raw" \
    --target-image-opts "$p3,file.driver=qcow2,file.file.filename=$W/stick-key.qcow2" || die "can't write the key into stick-key.qcow2"
qemu-img compare -q --image-opts "$p3,file.driver=file,file.filename=$W/stick-keys.raw" \
    "$p3,file.driver=qcow2,file.file.filename=$W/stick-key.qcow2" || die "stick-key.qcow2's partition 3 isn't the keyed one"
rm -f "$W/stick-keys.raw"
qemu-img create -q -f qcow2 -F qcow2 -b "$W/stick-key.qcow2" "$W/stick.qcow2" 16G
INTERNAL=$D/internal.qcow2
rm -f "$INTERNAL"
qemu-img create -q -f qcow2 "$INTERNAL" "$SIZE"
cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"
# The fake mybig512: GPT, one BIG_GIB XFS partition labelled mybig512 at 1
# MiB, empty until staged over SSH (the rescue boot, below).  Sparse: mkfs
# writes 64 MiB of it (its log; the same at 12 GiB), and the file holds only
# what the guests write.  40 GiB, as the bs1 phase of zimaos-restore-qemu.sh
# needs: bs1-zimaos backup asks for p1-p7 at their full size twice (2 x
# 12568 MiB: p3 and p5 are 6 GiB slots, p5 all zeros here) and p8's in use
# (~2.9 GiB), ~28 GiB free, which a 12 GiB drive hadn't (rehearsal 3,
# 2026-12-13), though what lands is ~4 GiB (holes, zero chunks deduplicated).
rm -f "$W/$BIG.raw" "$W/$BIG.part"
truncate -s "${BIG_GIB}G" "$W/$BIG.part"
mkfs.xfs -q -L "$BIG" "$W/$BIG.part"
truncate -s "$((BIG_GIB * 1024 + 2))M" "$W/$BIG.raw"
sfdisk -q --label gpt "$W/$BIG.raw" <<<"start=2048,size=$((BIG_GIB * 2097152)),type=L"
dd if="$W/$BIG.part" of="$W/$BIG.raw" bs=1M seek=1 conv=notrunc,sparse status=none
rm -f "$W/$BIG.part"
# The decoy: one partition with casaos-system1's fixed GUID, so the
# bootstrap's refusal of a second ZimaOS-GUID disk runs once.
rm -f "$W/decoy.raw"
truncate -s 64M "$W/decoy.raw"
sfdisk -q --label gpt "$W/decoy.raw" <<<"start=2048,type=L,uuid=$SYSTEM1"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=zimaos-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
vm() {      # vm NAME [rescue]: starts QEMU in the background
    # Zeroes written allocate nothing (the header): discard=unmap,detect-zeroes=unmap.
    local z=discard=unmap,detect-zeroes=unmap
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL,$z" -device "nvme,drive=internal,serial=$SERIAL")
    local big=(-drive "if=none,id=big,format=raw,file=$W/$BIG.raw,$z" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512")
    # Secure Boot's firmware with an empty store (off, but supported).
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    case ${2:-} in
    rescue) d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2,$z" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1" "${big[@]}"
                -drive "if=none,id=decoy,format=raw,file=$W/decoy.raw" -device "usb-storage,bus=usb.0,drive=decoy,serial=BKODECOY") ;;
    esac
    rm -f "$W/qmp-$1.sock"
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none \
        -qmp "unix:$W/qmp-$1.sock,server,nowait" \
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
# screendumps stopped.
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
# shot NAME TAG: the screen as WORK_DIR/screen-NAME-TAG.png, through QMP;
# shots NAME SECONDS...: one after each (in the background).
shot() {
    python3 -I - "$W/qmp-$1.sock" "$W/screen-$1-$2.png" <<'PY' >/dev/null 2>&1 || true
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
trap 'vm_kill' EXIT

echo "== rescue: the stick, $SERIAL (made old here), $BIG and the decoy"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/zimaos-bootstrap.sh" "$P/zimaos-bootstrap.sh" 755
put "$IMAGE" "$P/$(basename "$IMAGE")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"

# The old disk, made on the stick (as root, the disk's name as $1).
echo "  making $SERIAL an old disk (old-disk.log)"
on backotter "sudo -n bash -s -- $TDEV ${STALE_MIB[*]}" >"$W/old-disk.log" 2>&1 <<'EOS' || die "couldn't make the old disk (old-disk.log)"
set -euo pipefail
d=/dev/$1; shift
for t in sgdisk cryptsetup mkswap mkfs.ext4 efibootmgr blockdev partx udevadm blkid truncate; do
    command -v $t >/dev/null || { echo "the stick has no $t" >&2; exit 1; }
done
# p1 ESP, p2 swap (not active: the bootstrap refuses a disk with swap on),
# p3 LUKS2 (left open), p4 ext4 at 28 GiB; nothing between 5633 MiB and it.
sgdisk -o -n 1:2048:+512M -t 1:EF00 -c 1:old-esp -n 2:0:+1G -t 2:8200 -c 2:old-swap \
    -n 3:0:+4G -t 3:8309 -c 3:old-luks -n 4:58720256:+1G -t 4:8300 -c 4:old-home "$d" >/dev/null
# The stick has no partprobe: BLKRRPART (nothing on the disk is open yet),
# else partx's per-partition update; then wait for the nodes.
blockdev --rereadpt "$d" 2>/dev/null || partx -u "$d"
udevadm settle
for i in 1 2 3 4; do
    n=0
    until test -b "${d}p$i"; do
        ((++n <= 50)) || { echo "no ${d}p$i after the re-read" >&2; exit 1; }
        sleep 0.2; udevadm settle
    done
done
mkswap "${d}p2" >/dev/null
key=$(mktemp /run/bko-old-key.XXXXXX)
head -c 32 /dev/urandom >"$key"
cryptsetup luksFormat -q --type luks2 --pbkdf pbkdf2 --pbkdf-force-iterations 1000 --key-file "$key" "${d}p3"
cryptsetup open --key-file "$key" "${d}p3" bko-old
rm -f "$key"
mkfs.ext4 -q /dev/mapper/bko-old
mkfs.ext4 -q "${d}p4"
# Stale ext4 where p4, p5 and p6 will start (outside every old partition, so
# the old partitions' wipefs can't remove it; only the zeroing does).
img=$(mktemp /run/bko-old-ext4.XXXXXX)
truncate -s 8M "$img"
mkfs.ext4 -q -F "$img"
for mib in "$@"; do
    dd if="$img" of="$d" bs=1M seek="$mib" conv=notrunc,fsync status=none
    echo "stale at $mib MiB: $(blkid -p -O $((mib * 1048576)) -o value -s TYPE "$d" 2>/dev/null || true)"
done
rm -f "$img"
efibootmgr -q -c -d "$d" -p 1 -L OldOS -l '\EFI\old\grubx64.efi'
efibootmgr -q -c -d "$d" -p 1 -L ZimaOS -l '\EFI\BOOT\BOOTX64.EFI'
lsblk -o NAME,SIZE,TYPE,FSTYPE,PARTLABEL "$d"
efibootmgr
EOS
sed 's/^/    /' "$W/old-disk.log"
check "the old disk: LUKS open, p3 LUKS, p2 swap, p4 ext4" on backotter "test -e /dev/mapper/bko-old && sudo -n sh -c 'test \"\$(blkid -p -o value -s TYPE /dev/${TDEV}p3) \$(blkid -p -o value -s TYPE /dev/${TDEV}p2) \$(blkid -p -o value -s TYPE /dev/${TDEV}p4)\" = \"crypto_LUKS swap ext4\"'"
check "the old disk: NVRAM entries OldOS and ZimaOS" sh -c "grep -qE '^Boot[0-9A-F]{4}\\*? OldOS' '$W/old-disk.log' && grep -qE '^Boot[0-9A-F]{4}\\*? ZimaOS' '$W/old-disk.log'"

# The refusal: the decoy carries casaos-system1's GUID.
decoy=$(on backotter "lsblk -rnpo PKNAME,PARTUUID | awk 'tolower(\$2) == \"$SYSTEM1\" { print \$1 }'" || true)
check "the decoy is attached ($decoy)" test -n "$decoy"
set +e
ON_TIMEOUT=900 on backotter "sudo -n bash -c 'cd / && bash $P/zimaos-bootstrap.sh $SERIAL $P/$(basename "$IMAGE") $KD $HOST'" >"$W/bootstrap-refused.log" 2>&1
rc=$?
set -e
check "with the decoy attached, zimaos-bootstrap.sh refuses (exit $rc)" sh -c "test $rc -ne 0 && grep -q \"already carries ZimaOS's fixed partition GUIDs\" '$W/bootstrap-refused.log'"
check "the refusal left the old disk as it was" on backotter "test -e /dev/mapper/bko-old && sudo -n sh -c 'test \"\$(blkid -p -o value -s TYPE /dev/${TDEV}p3)\" = crypto_LUKS'"
# No partprobe on the stick; the change events make udev re-probe the new
# GUIDs even if partx left the (unchanged) partitions in place.
[[ -z $decoy ]] || on backotter "sudo -n sh -c 'sgdisk -G $decoy >/dev/null && { blockdev --rereadpt $decoy 2>/dev/null || partx -u $decoy; }; udevadm settle; udevadm trigger --action=change $decoy*; udevadm settle'" || true
check "the decoy's GUIDs randomised" on backotter "! lsblk -rno PARTUUID | grep -qix $SYSTEM1"

# The install, detached as on the Thinkpad, waited on through its exit file.
t0=$SECONDS
on backotter "sudo -n bash -c 'cd / && bash $P/zimaos-bootstrap.sh --detach $SERIAL $P/$(basename "$IMAGE") $KD $HOST'" >"$W/bootstrap-start.log" 2>&1 ||
    die "zimaos-bootstrap.sh --detach didn't start (bootstrap-start.log)"
rc=""
while ((SECONDS - t0 < 3600)); do
    rc=$(ON_TIMEOUT=60 on backotter 'sudo -n cat /run/bko-zimaos-run/exit 2>/dev/null' || true)
    [[ -z $rc ]] || break
    sleep 15
done
on backotter 'sudo -n cat /run/bko-zimaos-run/install.log' >"$W/bootstrap.log" 2>&1 || true
echo "  zimaos-bootstrap.sh: exit ${rc:-none} after $((SECONDS - t0)) s (bootstrap.log)"
tail -n 3 "$W/bootstrap.log"
check "zimaos-bootstrap.sh ran to the end" grep -qx BKO-ZIMAOS-INSTALL-OK "$W/bootstrap.log"
check "it exited 0" test "$rc" = 0
check "its log is on the drive ($P/install-*-exit0.log)" on backotter "ls $P/install-*-exit0.log >/dev/null"
check "the old LUKS mapping is closed" on backotter "! test -e /dev/mapper/bko-old"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -q '$TDEV'"
check "nothing of the bootstrap's /run/bko-zimaos is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-zimaos' && ! test -e /run/bko-zimaos"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-zimaos /proc/[0-9]*/mountinfo'"
check "no loop device is left on the image" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|zimaos\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
entry=$(awk '/^Boot[0-9A-F][0-9A-F][0-9A-F][0-9A-F]\*? ZimaOS[[:space:]]/ { print substr($1, 5, 4); exit }' "$W/efibootmgr-rescue.txt")
check "an NVRAM entry ZimaOS for \\EFI\\BOOT\\BOOTX64.EFI" sh -c "grep -E '^Boot[0-9A-F]{4}\*? ZimaOS' '$W/efibootmgr-rescue.txt' | grep -qi 'EFI.BOOT.BOOTX64.EFI'"
check "the ZimaOS entry is first in BootOrder" grep -q "^BootOrder: ${entry:-none}" "$W/efibootmgr-rescue.txt"
check "the old NVRAM entries are gone: no OldOS, one ZimaOS" sh -c "! grep -qE '^Boot[0-9A-F]{4}\*? OldOS' '$W/efibootmgr-rescue.txt' && test \"\$(grep -cE '^Boot[0-9A-F]{4}\*? ZimaOS' '$W/efibootmgr-rescue.txt')\" = 1"
check "p4, p5 and p6 start where the stale ext4 was" on backotter "test \"\$(cat /sys/class/block/${TDEV}p4/start /sys/class/block/${TDEV}p5/start /sys/class/block/${TDEV}p6/start | paste -sd ' ')\" = '$((STALE_MIB[0] * 2048)) $((STALE_MIB[1] * 2048)) $((STALE_MIB[2] * 2048))'"
check "p4, p5 and p6 carry no signature (zeroed)" on backotter "sudo -n sh -c 'for i in 4 5 6; do test -z \"\$(blkid -p -o value -s TYPE /dev/${TDEV}p\$i)\" || exit 1; done'"
check "the disk carries ZimaOS's eight partitions" on backotter "test \"\$(lsblk -rno PARTLABEL /dev/$TDEV | grep -c '^casaos-')\" = 8"
check "the drive unmounts (the image isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

# EFIVARS: sh for the guest, which need not have efibootmgr (ZimaOS 1.8.1
# printed nothing for it). efi_mount mounts efivarfs where the firmware is
# UEFI and it isn't mounted; efi_words NAME prints the global variable NAME's
# 2-byte little-endian words after its 4-byte attributes as upper-case hex,
# one a line (BootCurrent: one; BootOrder: the list). Bytes by od, else by
# bash's read (a NUL reads as empty: 0).
EFIVARS=$(cat <<'EOF'
efi_mount() {
    if [ -d /sys/firmware/efi ] && ! grep -q '^[^ ]* /sys/firmware/efi/efivars efivarfs ' /proc/mounts; then
        mount -t efivarfs efivarfs /sys/firmware/efi/efivars
    fi
}
efi_bytes() {
    od -An -v -tu1 "$1" 2>/dev/null ||
        LC_ALL=C bash -c "while IFS= read -r -d '' -n 1 c; do printf '%d\n' \"'\$c\"; done" <"$1"
}
efi_words() {
    efi_f=/sys/firmware/efi/efivars/$1-8be4df61-93ca-11d2-aa0d-00e098032b8c
    [ -r "$efi_f" ] || { echo "efi_words: no $efi_f" >&2; return 1; }
    efi_i=0 efi_lo=
    for efi_b in $(efi_bytes "$efi_f"); do
        efi_i=$((efi_i + 1))
        [ "$efi_i" -gt 4 ] || continue
        if [ -z "$efi_lo" ]; then efi_lo=$efi_b; else printf '%02X%02X\n' "$efi_b" "$efi_lo"; efi_lo=; fi
    done
}
EOF
)
# STEP0_FACTS: sh for the guest, the facts docs/design/zimaos.md's step 0
# asks for (mounts, tools, the /etc overlay's state, who writes grubenv,
# zimaos-etc-overlay). Facts only: no check reads them.
STEP0_FACTS=$(cat <<'EOF'
echo "## findmnt (all mounts): TARGET SOURCE FSTYPE OPTIONS FSROOT"
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS,FSROOT 2>&1 || true
echo "## lsblk"
lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL,PARTUUID,MOUNTPOINTS 2>&1 || true
echo "## tools"
for t in python3 python3.11 perl findmnt lsblk blkid getfattr setfattr unsquashfs mksquashfs rsync tar xz zstd sha256sum efibootmgr mount.vfat fsck.vfat e2fsck mkfs.ext4 sgdisk sfdisk rauc; do
    printf '%s: %s\n' "$t" "$(command -v "$t" || echo none)"
done
echo "## /mnt/overlay and .etc-state"
ls -la /mnt/overlay /mnt/overlay/.etc-state /mnt/overlay/.etc-state/generations 2>&1 || true
echo "## inode and device of upper_etc, upper_etc/hostname"
stat -c '%i %d %n' /mnt/overlay/upper_etc /mnt/overlay/upper_etc/hostname 2>&1 || true
echo "## .etc-state's regular files"
for f in /mnt/overlay/.etc-state/*; do
    if [ -f "$f" ]; then echo "--- $f"; cat "$f"; fi
done 2>/dev/null | head -40 || true
echo "## who names grubenv"
grep -rl grubenv /usr/lib/systemd/system /etc/systemd/system /usr/bin /usr/sbin /usr/lib/zimaos* 2>/dev/null | head -20 || true
echo "## zimaos-mark-good.service"
systemctl cat zimaos-mark-good.service 2>&1 | head -30 || true
echo "## zimaos-etc-overlay.service"
systemctl cat zimaos-etc-overlay.service 2>&1 | head -30 || true
echo "## zimaos-etc-overlay"
p=$(command -v zimaos-etc-overlay) || p=
if [ -n "$p" ]; then
    echo "path: $p"
    echo "size: $(wc -c <"$p" 2>&1)"
    echo "first 4 bytes:"; head -c 4 "$p" 2>&1 | od -c 2>&1
else
    echo "zimaos-etc-overlay: none"
fi
true
EOF
)
# zimaos_checks NAME: what both ZimaOS boots must show, and their facts in
# WORK_DIR/facts-NAME.txt (stderr kept: a missing tool shows); step 0's facts
# follow there, and zimaos-etc-overlay, when a script, goes once (the first
# boot that has it) to WORK_DIR/facts-NAME-etc-overlay.txt.
zimaos_checks() {
    local n=$1
    on root "$EFIVARS"'
             cat /proc/cmdline; hostname; cat /etc/hostname; grep -E "^(ID|VERSION_ID)=" /etc/os-release
             findmnt -no FSTYPE,OPTIONS /etc; sshd -T | grep -Ei "^(permitrootlogin|persourcemaxstartups|persourcepenalties|maxstartups|passwordauthentication|authorizedkeysfile) "
             systemctl is-enabled sshd.service; systemctl is-active sshd.service
             systemctl --failed --no-legend; systemctl is-system-running
             ls -la /DATA/.ssh; ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub
             grep -a -E "^[A-Z_]+=" /mnt/boot/EFI/BOOT/grubenv; rauc status 2>&1
             systemctl status --no-pager casaos-first-boot.service casaos-installer.service zimaos-mark-good.service | grep -E "^(●|  *(Loaded|Active):)"
             cat /var/log/icewhale/first-boot-hostname.log 2>&1
             echo "efibootmgr: $(command -v efibootmgr || echo none)"
             echo "efivarfs as booted: $(findmnt -no TARGET,OPTIONS -t efivarfs || echo not mounted)"
             efi_mount; echo "BootCurrent (efivarfs):" $(efi_words BootCurrent); echo "BootOrder (efivarfs):" $(efi_words BootOrder)
             if command -v efibootmgr >/dev/null; then efibootmgr | grep -E "^Boot(Current|Order)"; fi
             find /mnt/overlay -maxdepth 2 2>&1 | head -40' >"$W/facts-$n.txt" 2>&1 || true
    on root "$STEP0_FACTS" >>"$W/facts-$n.txt" 2>&1 || true
    if ! compgen -G "$W/facts-*-etc-overlay.txt" >/dev/null; then
        on root 'p=$(command -v zimaos-etc-overlay) && [ "$(head -c 2 "$p")" = "#!" ] && cat "$p"' \
            >"$W/facts-$n-etc-overlay.txt" 2>/dev/null || true
        [ -s "$W/facts-$n-etc-overlay.txt" ] || rm -f "$W/facts-$n-etc-overlay.txt"
    fi
    check "$n: slot A booted (rauc.slot=A, casaos-system0)" on root "grep -qw rauc.slot=A /proc/cmdline && grep -qi 'root=PARTUUID=$SYSTEM0' /proc/cmdline"
    check "$n: ZimaOS 1.8.1" on root "grep -qx ID=zimaos /etc/os-release && grep -qx VERSION_ID=1.8.1 /etc/os-release"
    check "$n: /etc is the overlay" on root "test \"\$(findmnt -no FSTYPE /etc)\" = overlay"
    check "$n: the host name is $HOST" on root "test \"\$(hostname)\" = $HOST && test \"\$(cat /etc/hostname)\" = $HOST"
    check "$n: sshd enabled and active" on root "systemctl is-enabled -q sshd.service && systemctl is-active -q sshd.service"
    check "$n: sshd -T lets root in by key only" on root "sshd -T | grep -qiE '^permitrootlogin (prohibit-password|without-password)\$'"
    check "$n: sshd -T has no per-source limit or penalty" on root "sshd -T | grep -qix 'persourcemaxstartups none' && ! sshd -T | grep -i '^persourcepenalties ' | grep -q ':'"
    check "$n: the fixed host key" on root "cmp -s /etc/ssh/ssh_host_ed25519_key.pub - " <"$K/ssh_host_ed25519_key.pub"
    check "$n: root's key in /DATA/.ssh (700, 600)" on root "test \"\$(stat -c %a /DATA/.ssh) \$(stat -c %a /DATA/.ssh/authorized_keys)\" = '700 600'"
    check "$n: grubenv has a MACHINE_ID" on root "grep -aq '^MACHINE_ID=.' /mnt/boot/EFI/BOOT/grubenv"
    check "$n: the firmware booted the ZimaOS entry (BootCurrent ${entry:-none}, from efivarfs)" on root "$EFIVARS
        efi_mount && test \"\$(efi_words BootCurrent)\" = '${entry:-none}'"
}
# wait_boot NAME: until systemd's startup is done (is-system-running --wait):
# sshd answers before casaos-first-boot.service (a oneshot of
# multi-user.target: the host name, the seed's helper) and the units that
# write grubenv's MACHINE_ID are done, and the checks read what they leave.
wait_boot() {
    ON_TIMEOUT=900 on root 'systemctl is-system-running --wait' >"$W/boot-$1.txt" 2>&1 || true
    echo "  systemd's startup: $(tail -n 1 "$W/boot-$1.txt")"
}
# settle_ssh NAME: SSH again after SETTLE s (ZimaOS's own services have
# started by then; they can turn sshd off), then 12 connections in a row.
settle_ssh() {
    sleep "$SETTLE"
    on root 'systemctl is-enabled sshd.service; systemctl is-active sshd.service; systemctl --failed --no-legend' >"$W/settle-$1.txt" 2>&1 || true
    check "$1: root's SSH still answers after $SETTLE s, sshd still enabled" on root "systemctl is-enabled -q sshd.service"
    local ok=0
    for _ in $(seq 12); do ON_TIMEOUT=30 on root true 2>/dev/null && ok=$((ok + 1)); done
    check "$1: 12 connections in a row from one address ($ok answered)" test "$ok" = 12
}

# The first boot only after a clean bootstrap (a broken install must not
# boot); the second whenever the first answered on SSH, so what only it
# shows (the helper ran once, slot A marked good) is known even when a
# first-boot check failed.
zimaos_booted=
if ((${#fails[@]} == 0)); then
    echo "== zimaos: the disk alone, from NVRAM (its first boot)"
    vm zimaos
    shots zimaos 20 40 60 90 120 180 240 300 420 600
    if wait_ssh root 900; then
        echo "  root's SSH answered"
        zimaos_booted=1
        wait_boot zimaos
        zimaos_checks zimaos
        check "zimaos: casaos-first-boot.service ran the seed's hostname helper" on root "grep -q 'BackShot1: hostname set to $HOST' /var/log/icewhale/first-boot-hostname.log"
        settle_ssh zimaos
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  root's SSH never answered (screen-zimaos-*.png)"
        fails+=(zimaos-boot)
    fi
    vm_kill
fi

if [[ $zimaos_booted ]]; then
    echo "== zimaos-again: the disk alone (not a first boot)"
    vm zimaos-again
    shots zimaos-again 20 60 120 240
    if wait_ssh root 600; then
        echo "  root's SSH answered"
        wait_boot zimaos-again
        zimaos_checks zimaos-again
        check "zimaos-again: the hostname helper ran once (first boot only)" on root "test \"\$(grep -c 'BackShot1: hostname set' /var/log/icewhale/first-boot-hostname.log)\" = 1"
        settle_ssh zimaos-again
        check "zimaos-again: slot A marked good (A_OK=1, A_TRY=0)" on root "grep -aqx A_OK=1 /mnt/boot/EFI/BOOT/grubenv && grep -aqx A_TRY=0 /mnt/boot/EFI/BOOT/grubenv"
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  root's SSH never answered on the second boot (screen-zimaos-again-*.png)"
        fails+=(zimaos-again-boot)
    fi
    vm_kill
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
