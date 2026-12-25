#!/usr/bin/env bash
# Rehearse antix-bootstrap.sh end to end in QEMU, under SeaBIOS (legacy BIOS,
# as the A100 boots antiX by CSM): the rescue stick installs antiX 26.1 onto
# a blank NVMe disk the way antiX's minstall does a custom root and swap
# layout on a BIOS machine, from the ISO on a fake mybig512; then that disk
# boots GRUB from its MBR, with the stick still plugged in but after the disk
# in the boot order (as `backshot1 reboot` leaves the A100: no BootNext under
# BIOS, the firmware's own order); then BackShot1's bs1-adopt, twice; then the
# stick again, picked first (as a person picks it at F12), finds the disk's
# MBR as antiX left it.  On a KVM host, through QEMU's user network (no
# archive is needed):
#
#   antix-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written; its hybrid MBR and BIOS El Torito boot it under SeaBIOS, as
# stick/boot-test.py's bios mode does); ISO antiX-26.1_x64-full.iso (in
# /bkoscratch/rebuild-inputs/antix26/ on Chopin; its sha256 is checked by
# antix-bootstrap.sh).  Everything is written in WORK_DIR: the stick's copy
# (with a fresh key added by stick/add-ssh-key.sh), a 40 GiB NVMe disk
# (serial BKOANXTEST), a fake mybig512 (USB, GPT, one 12 GiB XFS partition
# labelled mybig512, as the Thinkpad's), keys, console logs.  The drive is
# staged over SSH as mybig512 is: the ISO and the script in backshot1/antix/,
# the keys in backshot1/keys/.  The firmware is QEMU's SeaBIOS (no OVMF, no
# variable store), told to keep PCI BARs below 4 GiB (opt/org.seabios/pci64
# =no: else it can't boot the NVMe at all), its log in seabios-NAME.log; each
# boot checks it listed the NVMe as a boot disk.  8 GiB of RAM, as the
# Thinkpad has.  Three boots:
#
#   rescue   the stick (boot index 1), the blank disk and the drive:
#            antix-bootstrap.sh; then the teardown: nothing of the disk or
#            /run/bko-antix still mounted, in any process's mount namespace,
#            no loop device left on the ISO or its squashfs; the disk's
#            table is dos with p1 bootable; and the drive unmounts
#   antix    the disk (boot index 1), the drive and the stick (boot index 2):
#            GRUB from the MBR, until root's SSH answers with the fixed host
#            key; then: booted by BIOS (no /sys/firmware/efi), PID 1 runit,
#            os-release Debian 13 and /etc/antix-version 26.1, the modern
#            kernel; the installer's layout: dos table, p1 bootable ext4
#            rootantiX26 at 1 MiB mounted noatime,lazytime, tune2fs -c0 -C0
#            -i1m's check interval, p2 swap swapantiX (3 GiB, type 83) in use,
#            makeFstab's three lines, crypttab empty; GRUB's boot.img in the
#            MBR and core.img in the gap, grub-pc/install_devices naming this
#            disk, GRUB_CMDLINE_LINUX_DEFAULT "quiet selinux=0", no other
#            disk's system in grub.cfg, the os-prober drop-in gone; ssh and
#            avahi-daemon running under runit; the user tester (uid 1000, in
#            sudo), no demo, root locked; the host name and its 127.0.1.1
#            line.  Then BackShot1's scripts staged on the drive as `backshot1
#            stage` does (bs1.conf: anxtest, BKOANXTEST, mybig512); bs1-adopt
#            (sshd -T lets root in by key); bs1-adopt again (nothing changed)
#   rescue2  the stick picked first again (boot index 1) with the installed
#            disk: it boots under SeaBIOS, and reads the disk's MBR (its
#            first 440 bytes and table) as the antix boot read it
#
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR instead: a
# cool disk, as cmp-run.sh's "!" does, where a small host's RAM disk can't
# hold the install.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it
# isn't ../../stick's (a rebuild's fixed copy of testvm/ has no stick/
# beside it).
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: antix-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-3022}
HERE=$(cd "$(dirname "$0")" && pwd)
SERIAL=BKOANXTEST HOST=anxtest
TDEV=nvme0n1 SIZE=40G           # the target disk
SIZE_SECTORS=83886080           # SIZE in 512-byte sectors, as SeaBIOS's log gives it
SWAP_SECTORS=6291456            # antix-bootstrap.sh's SWAP_MIB, 3072 MiB
KV=6.6.139-antix.1-amd64-smp    # antiX's "Modern" kernel, update-grub's first entry
BIG=mybig512                    # bs1.conf's BACKUP_LABEL, as the A100's was
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/antix
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "antix-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt needs none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi hold xcheck zimaos"

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"           # $W exists: no -p
ssh-keygen -q -t ed25519 -N '' -C antix-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@antix-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'antix-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"

cp "$IMG" "$W/stick.img"
"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}" --host-key "$K/ssh_host_ed25519_key" "$W/stick.img" "$K/id_ed25519.pub" >/dev/null
qemu-img create -q -f qcow2 -F raw -b "$W/stick.img" "$W/stick.qcow2" 16G
D=${DISK_DIR:-$W}
mkdir -p "$D"
INTERNAL=$(cd "$D" && pwd)/internal.qcow2
rm -f "$INTERNAL"
qemu-img create -q -f qcow2 "$INTERNAL" "$SIZE"
# The fake mybig512: GPT, one 12 GiB XFS partition labelled mybig512 at 1
# MiB (made apart and copied in: mkfs.xfs has no offset), empty until staged
# over SSH (the rescue boot, below).
rm -f "$W/$BIG.raw" "$W/$BIG.part"
truncate -s 12G "$W/$BIG.part"
mkfs.xfs -q -L "$BIG" "$W/$BIG.part"
truncate -s 12290M "$W/$BIG.raw"
sfdisk -q --label gpt "$W/$BIG.raw" <<<"start=2048,size=25165824,type=L"
dd if="$W/$BIG.part" of="$W/$BIG.raw" bs=1M seek=1 conv=notrunc,sparse status=none
rm -f "$W/$BIG.part"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=antix-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=antix-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
vm() {      # vm NAME rescue|antix: starts QEMU in the background
    local d=() big=(-drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512")
    local stick=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2")
    # SeaBIOS boots by bootindex: the stick first (F12's pick), or the disk
    # first with the stick after it (the A100's boot order: NVMe, then USB).
    case $2 in
    rescue) d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "nvme,drive=internal,serial=$SERIAL,bootindex=2"
               "${stick[@]}" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1" "${big[@]}") ;;
    antix) d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "nvme,drive=internal,serial=$SERIAL,bootindex=1"
              "${stick[@]}" -device "usb-storage,bus=usb.0,drive=stick,bootindex=2" "${big[@]}") ;;
    esac
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$PORT" 2>/dev/null ||
        die "127.0.0.1:$PORT is taken (another session's VM?): give another PORT"
    # No pflash: QEMU's own SeaBIOS.  opt/org.seabios/pci64=no: with RAM
    # above 4 GiB (8 GiB on q35) SeaBIOS 1.17 moves every 64-bit BAR above
    # 4 GiB, the NVMe's BAR0 too, and its NVMe driver can't reach it ("Can
    # not map memory bar over 4Gig"): the disk is then no boot device at all
    # and the stick boots whatever its bootindex.  With pci64=no the BARs
    # stay below 4 GiB (they fit), as a CSM has them, and bootindex decides.
    # SeaBIOS's own log of each boot: seabios-NAME.log (bios_disk, below).
    qemu-system-x86_64 -enable-kvm -machine q35 -cpu host -smp 4 -m 8192 -display none \
        -fw_cfg name=opt/org.seabios/pci64,string=no \
        -chardev "file,id=seabios,path=$W/seabios-$1.log" -device isa-debugcon,iobase=0x402,chardev=seabios \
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
# vm_kill: this QEMU surely gone (TERM, then KILL) and reaped; only then is
# qemu_pid cleared (a boot that never answers must not leave QEMU holding
# the port and the disks' locks).
vm_kill() {
    [[ -n $qemu_pid ]] || return 0
    if kill -0 "$qemu_pid" 2>/dev/null; then
        kill "$qemu_pid" 2>/dev/null || true
        for _ in $(seq 10); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
        kill -9 "$qemu_pid" 2>/dev/null || true
    fi
    wait "$qemu_pid" 2>/dev/null || true
    qemu_pid=
}
trap vm_kill EXIT
# bios_disk NAME: SeaBIOS's log of boot NAME lists the NVMe disk as a hard
# disk (its "drive ... s=SECTORS" line), so that the boot order, not the
# disk's absence, picked what booted.
bios_disk() { grep -aqE "^drive 0x[0-9a-f]+: .* s=$SIZE_SECTORS\b" "$W/seabios-$1.log"; }
# MBR: the disk's first 440 bytes (boot code) and its table, as sha256s.
MBR='dd if=/dev/nvme0n1 bs=440 count=1 status=none | sha256sum | cut -c1-64; sfdisk -d /dev/nvme0n1 | grep -vE "^(device|unit|sector-size):"'

echo "== rescue: the stick (SeaBIOS boots it first), a blank $SERIAL and $BIG"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH under SeaBIOS (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
check "the stick booted by BIOS (SeaBIOS)" on backotter 'test ! -d /sys/firmware/efi'
check "SeaBIOS had the NVMe disk as a boot disk too (seabios-rescue.log)" bios_disk rescue
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/antix-bootstrap.sh" "$P/antix-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/antix-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  antix-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^copied ' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "antix-bootstrap.sh ran to the end" grep -qx BKO-ANTIX-INSTALL-OK "$W/bootstrap.log"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -q '$TDEV'"
check "nothing of the bootstrap's /run/bko-antix is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-antix' && ! test -e /run/bko-antix"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-antix /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-antix|linuxfs\")\"'"
on backotter "sudo -n sfdisk -d /dev/$TDEV" >"$W/sfdisk-rescue.txt" 2>&1 || true
check "the disk's table is dos, p1 bootable" sh -c "grep -qx 'label: dos' '$W/sfdisk-rescue.txt' && grep -qE '^/dev/${TDEV}p1 : start= *2048, .*type=83, bootable$' '$W/sfdisk-rescue.txt'"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/elogind/sleep.conf.d/* /root/.ssh/authorized_keys 2>&1; ls -l /etc/service/ 2>&1'
# adopt: BackShot1 staged on the drive, as `backshot1 stage` does on
# mybig512 (the keys are there already, from the rescue boot), then
# bs1-adopt twice.
adopt() {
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
    grep -E '^bs1-adopt: ' "$W/adopt.log" | tail -n 12 || true
    check "bs1-adopt passes" test "$rc" = 0
    on root 'sshd -T | grep -i "^permitrootlogin"' >"$W/antix-sshd.txt" 2>&1 || true
    check "sshd -T: permitrootlogin prohibit-password/without-password (root by key only)" grep -qxE 'permitrootlogin (prohibit-password|without-password)' "$W/antix-sshd.txt"
    check "ssh and avahi-daemon still run under runit" on root 'sv status ssh | grep -q "^run: " && sv status avahi-daemon | grep -q "^run: "'
    on root "$ADOPT_FILES" >"$W/adopt-files.txt" || true
    set +e
    on root "sh $BS1/bs1-adopt" >"$W/adopt-2.log" 2>&1
    rc=$?
    set -e
    on root "$ADOPT_FILES" >"$W/adopt-files-2.txt" || true
    check "a second bs1-adopt passes and changes nothing" sh -c "test $rc = 0 && cmp -s '$W/adopt-files.txt' '$W/adopt-files-2.txt'"
}

if ((${#fails[@]} == 0)); then
    echo "== antix: the disk first, the stick after it, and $BIG"
    t0=$SECONDS
    vm antix antix
    if wait_ssh root 400; then
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        check "SeaBIOS had the NVMe disk as a boot disk (seabios-antix.log)" bios_disk antix
        on root 'cat /usr/lib/os-release /etc/antix-version; hostname; uname -r; cat /proc/1/comm /proc/cmdline; ls /sys/firmware;
                 findmnt -R /; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTTYPE,UUID; sfdisk -d /dev/nvme0n1; swapon --show; cat /etc/fstab /etc/crypttab;
                 tune2fs -l "$(findmnt -no SOURCE /)" | grep -E "^(Maximum mount count|Check interval|Filesystem features):";
                 ls -la /boot /boot/grub; grep -E "^[[:space:]]*GRUB_" /etc/default/grub; ls -la /etc/default/grub.d; grep -E "^\s*(menuentry|submenu) " /boot/grub/grub.cfg;
                 debconf-show grub-pc; sv status /etc/service/*; id tester; grep -E "^(root|tester):" /etc/shadow | cut -c1-12; grep -E "^127\.0\.1\.1" /etc/hosts;
                 cat /etc/machine-id' >"$W/antix-facts.txt" 2>&1 || true
        check "booted by BIOS (no /sys/firmware/efi)" on root 'test ! -d /sys/firmware/efi'
        check "PID 1 is runit" test "$(on root cat /proc/1/comm)" = runit
        check "os-release says Debian 13; /etc/antix-version says antiX-26.1" \
            on root 'grep -qx "ID=debian" /usr/lib/os-release && grep -qx "VERSION_ID=\"13\"" /usr/lib/os-release && grep -q "^antiX-26.1_x64-full " /etc/antix-version'
        check "the running kernel is $KV, GRUB's first entry" test "$(on root uname -r)" = "$KV"
        check "hostname is $HOST, /etc/hosts' 127.0.1.1 line $HOST.example.dom $HOST" \
            on root "test \"\$(cat /proc/sys/kernel/hostname)\" = $HOST && grep -qxE '127\\.0\\.1\\.1 +$HOST\\.example\\.dom $HOST' /etc/hosts"
        on root 'sfdisk -d /dev/nvme0n1' >"$W/sfdisk-antix.txt" 2>&1 || true
        check "dos table: p1 at 1 MiB, bootable, type 83; p2 $SWAP_SECTORS sectors right after it, type 83; nothing else" \
            sh -c "grep -qx 'label: dos' '$W/sfdisk-antix.txt' &&
                   p1=\$(grep -E '^/dev/nvme0n1p1 : start= *2048, size= *[0-9]+, type=83, bootable\$' '$W/sfdisk-antix.txt') &&
                   s1=\$(echo \"\$p1\" | sed -E 's/.*size= *([0-9]+).*/\\1/') &&
                   grep -qE \"^/dev/nvme0n1p2 : start= *\$((2048 + s1)), size= *$SWAP_SECTORS, type=83\$\" '$W/sfdisk-antix.txt' &&
                   test \"\$(grep -c '^/dev/nvme0n1p' '$W/sfdisk-antix.txt')\" = 2"
        check "/ is ext4 rootantiX26 on nvme0n1p1, mounted noatime,lazytime" \
            on root 'test "$(findmnt -no SOURCE,FSTYPE /)" = "/dev/nvme0n1p1 ext4" && test "$(lsblk -no LABEL /dev/nvme0n1p1)" = rootantiX26 &&
                     findmnt -no OPTIONS / | tr , "\n" | grep -qx noatime && findmnt -no OPTIONS / | tr , "\n" | grep -qx lazytime'
        check "tune2fs -c0 -C0 -i1m: no mount count limit, a one-month check interval" \
            on root 't=$(tune2fs -l /dev/nvme0n1p1); echo "$t" | grep -qE "^Maximum mount count: +-1$" && echo "$t" | grep -qE "^Check interval: +2592000 "'
        check "the swap in use is nvme0n1p2, labelled swapantiX" \
            on root 'test "$(swapon --show=NAME,TYPE --noheadings --raw)" = "/dev/nvme0n1p2 partition" && test "$(lsblk -no LABEL /dev/nvme0n1p2)" = swapantiX'
        check "fstab is makeFstab's: its header, / and swap by UUID; crypttab is empty" \
            on root 'r=$(blkid -s UUID -o value /dev/nvme0n1p1); s=$(blkid -s UUID -o value /dev/nvme0n1p2);
                     o=$(if [ "$(lsblk -dbno DISC-GRAN /dev/nvme0n1p2 | tr -d " ")" != 0 ]; then echo discard=once; else echo defaults; fi);
                     printf "# Pluggable devices are handled by uDev, they are not in fstab\nUUID=%s / ext4 noatime,lazytime 1 1\nUUID=%s swap swap %s 0 0\n" "$r" "$s" "$o" | cmp -s - /etc/fstab &&
                     test -f /etc/crypttab && test ! -s /etc/crypttab'
        check "GRUB's boot.img in the MBR, core.img in the gap after it, /boot/grub/i386-pc" \
            on root 'dd if=/dev/nvme0n1 bs=440 count=1 status=none | grep -qa GRUB &&
                     test "$(dd if=/dev/nvme0n1 bs=512 skip=1 count=2047 status=none | tr -d "\000" | wc -c)" -gt 0 &&
                     test -s /boot/grub/i386-pc/core.img && test ! -d /boot/efi/EFI'
        check "grub-pc/install_devices names this disk" \
            on root 'd=$(debconf-show grub-pc | sed -n "s/^[* ] grub-pc\/install_devices: //p"); test -n "$d" && test "$(readlink -f "$d")" = /dev/nvme0n1'
        # 00_header indents its default line ("   set default=..."), and the
        # init-diversity block indents GRUB_DEFAULT=saved under its "if".
        check "GRUB_CMDLINE_LINUX_DEFAULT is \"quiet selinux=0\" (and this boot's); init-diversity's saved default, grubenv naming this boot's entry" \
            on root 'grep -qx "GRUB_CMDLINE_LINUX_DEFAULT=\"quiet selinux=0\"" /etc/default/grub && grep -qw selinux=0 /proc/cmdline &&
                     grep -qxE "[[:space:]]+GRUB_DEFAULT=saved" /etc/default/grub && test -e /usr/lib/init-diversity &&
                     grep -qxE "[[:space:]]*set default=\"\\\$\{saved_entry\}\"" /boot/grub/grub.cfg &&
                     grep -qax "saved_entry=gnulinux-$(uname -r)-advanced-$(findmnt -no UUID /)" /boot/grub/grubenv'
        check "grub.cfg lists no other disk's system; the build's os-prober drop-in is gone" \
            on root '! grep -q "^menuentry .*(on /dev/" /boot/grub/grub.cfg && test ! -e /etc/default/grub.d/zz-bko-build-no-os-prober.cfg'
        check "an initrd for each kernel" on root 'for k in /boot/vmlinuz-*; do test -s "/boot/initrd.img-${k#/boot/vmlinuz-}" || exit 1; done'
        check "ssh and avahi-daemon run under runit (/etc/service)" \
            on root 'sv status ssh | grep -q "^run: " && sv status avahi-daemon | grep -q "^run: "'
        check "the user tester (uid 1000, sudo), /home/tester 700; no demo; root locked; /root/tester-password 600" \
            on root 'test "$(id -u tester)" = 1000 && id -nG tester | tr " " "\n" | grep -qx sudo && ! id demo 2>/dev/null &&
                     test "$(stat -c %a:%U /home/tester)" = 700:tester && test ! -e /home/demo && grep -q "^root:!" /etc/shadow &&
                     test "$(stat -c %a /root/tester-password)" = 600'
        check "a machine-id of its own" on root 'grep -qxE "[0-9a-f]{32}" /etc/machine-id'
        echo "== antix: BackShot1's bs1-adopt, twice"
        adopt
        on root "$MBR" >"$W/mbr-antix.txt" 2>&1 || true
        on root "umount $B" || true
        vm_off root 'poweroff'
    else
        echo "  FAIL  the installed disk never answered on SSH (console-antix.log, seabios-antix.log)"
        fails+=(antix-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)); then
    echo "== rescue2: the stick picked first again, the installed disk beside it"
    vm rescue2 rescue
    if wait_ssh backotter 400; then
        on backotter "sudo -n sh -c '$MBR'" >"$W/mbr-rescue2.txt" 2>&1 || true
        check "SeaBIOS had the NVMe disk as a boot disk too (seabios-rescue2.log)" bios_disk rescue2
        check "the stick boots under SeaBIOS ahead of the disk, and reads the disk's MBR as antiX did" \
            sh -c "test -s '$W/mbr-antix.txt' && cmp -s '$W/mbr-antix.txt' '$W/mbr-rescue2.txt'"
        vm_off backotter 'sudo -n systemctl poweroff'
    else
        echo "  FAIL  the stick never answered on SSH with the installed disk beside it (console-rescue2.log)"
        fails+=(rescue2-boot)
    fi
    vm_kill
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
