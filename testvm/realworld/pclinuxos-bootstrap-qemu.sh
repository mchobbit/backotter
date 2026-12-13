#!/usr/bin/env bash
# Rehearse pclinuxos-bootstrap.sh end to end in QEMU, as the Thinkpad (the
# Lenovo A100) will run it: the rescue stick installs PCLinuxOS onto a blank
# NVMe disk from a fake mybig512, then the disk boots alone from NVRAM, and
# BackShot1's bs1-adopt runs on it.  On a KVM host; it fetches nothing:
#
#   pclinuxos-bootstrap-qemu.sh TEST_IMG INPUTS_DIR WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); INPUTS_DIR holds pclinuxos64-kde-2026.11.iso and the pinned
# openssh-server RPM (on Chopin and Cinqcent
# /bkoscratch/rebuild-inputs/pclinuxos; pclinuxos-bootstrap.sh checks both
# SHA-256s).  Everything is written in WORK_DIR: the stick's copy (a fresh
# key added by stick/add-ssh-key.sh), a 120 GiB sparse NVMe disk (serial
# BKOPCLTEST; over 100 GB, so it gets the installer's separate /home, as the
# A100's does), a fake mybig512 (USB, GPT, one 12 GiB XFS partition labelled
# mybig512), OVMF's variables (no Secure Boot), keys, QMP screendumps
# (screen-*.png: the installed system has no serial console, as a real
# install hasn't).  8 GiB of RAM and 4 CPUs; the network card is an e1000e
# whose MAC isn't QEMU's 52:54:00, so udev's persistent-net generator, which
# skips QEMU's, treats it as a real one, and the display a virtio-vga, which
# PCLinuxOS's hardware detection gives X's modesetting driver, as it does
# the A100's Intel N100 (QEMU's default VGA gets "vesa" and nokmsboot, and X
# then fails unless the kernel's driver is there first).  Then:
#
#   rescue     the stick, the blank disk and the drive.  The drive is staged
#              over SSH as mybig512 is (backshot1/pclinuxos/: the script,
#              install.sh, the ISO and rpms/; backshot1/keys/).  An NVRAM
#              entry (oldos) for a partition the run's wipe takes away must
#              be deleted, its open LVM thin pool released.  Then, as root, the Thinkpad's command line with
#              the rehearsal's serial and host name:
#                pclinuxos-bootstrap.sh --detach BKOPCLTEST ISO KEYS pcltest
#              stopped by TERM while install.sh copies: it must say exit 143
#              with nothing of it left, and keep oldos's partition for the
#              next run.  Then the same once more, waited for by its exit
#              file; a second --detach while it runs must be refused.  Then
#              the teardown: nothing of the disk
#              mounted or open, nothing of it in any process's mount
#              namespace, no loop device left on the ISO or its squashfs,
#              efibootmgr's pclinuxos entry first, the drive unmounts
#   pclinuxos  the disk alone, from NVRAM: the boot's checks (below)
#   again      the disk and the drive: the boot's checks once more, the same
#              network rule as the first boot's, IDLE_MIN minutes (default
#              0) with nobody logged in and SDDM's greeter up (it must not
#              have suspended), BackShot1's scripts staged on the drive;
#              bs1-adopt, then bs1-adopt again (nothing changed)
#   to-stick   the disk, the drive and the stick, from NVRAM: the installed
#              system comes up, bs1-to-stick (by PCLinuxOS's own efibootmgr,
#              0.12) reboots it into the stick, once, and the stick answers
#              with pclinuxos still first in BootOrder
#
# Every boot of the installed disk: SSH as root with the fixed host key,
# os-release ID=pclinuxos, the host name (the kernel's, /etc/hostname and
# /etc/sysconfig/network's), runlevel 5, the boot finished with no service
# down (compare/boot-state.sh's rc.d-chkconfig arm), SDDM up, the network
# card eth0 with a persistent-net rule of its own, / ext4 on nvme0n1p3,
# /home ext4 on p4, /boot/EFI the vfat ESP p1, swap p2, root by key only,
# only fresh SSH host keys, tester's password file, grub.cfg with no other
# disk's system, no EFI/BOOT/BOOTX64.EFI, and the firmware booted
# \EFI\pclinuxos\grubx64.efi.
#
# When it passes, WORK_DIR/guest is a GUEST_DIR for bs1-qemu.py (the
# installed disk, its key and its NVRAM).  DISK_DIR=DIR puts the NVMe disk's
# image in DIR instead of WORK_DIR.  ADD_SSH_KEY=FILE is
# stick/add-ssh-key.sh, where it isn't ../../stick's.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: pclinuxos-bootstrap-qemu.sh TEST_IMG INPUTS_DIR WORK_DIR [PORT]}
INPUTS=${2:?}
W=${3:?}
PORT=${4:-2995}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOPCLTEST HOST=pcltest
TDEV=nvme0n1 SIZE=120G
MAC=1c:83:41:aa:bb:01
ISO=pclinuxos64-kde-2026.11.iso
RPM=openssh-server-9.8p1-2pclos2024.x86_64.rpm
BIG=mybig512                    # bs1.conf's BACKUP_LABEL, as the Thinkpad's
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/pclinuxos
KD=$B/backshot1/keys
die() { echo "pclinuxos-bootstrap-qemu: $*" >&2; exit 1; }
INSTALL_TIMEOUT=${INSTALL_TIMEOUT:-2400}
IDLE_MIN=${IDLE_MIN:-0}
export PATH=$PATH:/usr/sbin:/sbin
fails=()
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG ]] || die "no $IMG"
for f in "$ISO" "$RPM"; do [[ -s $INPUTS/$f ]] || die "no $INPUTS/$f"; done
[[ ! -e $W/keys ]] || die "$W isn't fresh (it has keys/): give each run a WORK_DIR of its own"
K=$W/keys
mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C pclinuxos-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@pclinuxos-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'pclinuxos-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"

cp "$IMG" "$W/stick.img"
"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}" --host-key "$K/ssh_host_ed25519_key" "$W/stick.img" "$K/id_ed25519.pub" >/dev/null
qemu-img create -q -f qcow2 -F raw -b "$W/stick.img" "$W/stick.qcow2" 16G
D=${DISK_DIR:-$W}
mkdir -p "$D"
INTERNAL=$(cd "$D" && pwd)/internal.qcow2
qemu-img create -q -f qcow2 "$INTERNAL" "$SIZE"
cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"
# The fake mybig512: GPT, one 12 GiB XFS partition labelled mybig512 at 1
# MiB (made apart and copied in: mkfs.xfs has no offset), empty until staged.
truncate -s 12G "$W/$BIG.part"
mkfs.xfs -q -L "$BIG" "$W/$BIG.part"
truncate -s 12290M "$W/$BIG.raw"
sfdisk -q --label gpt "$W/$BIG.raw" <<<"start=2048,size=25165824,type=L"
dd if="$W/$BIG.part" of="$W/$BIG.raw" bs=1M seek=1 conv=notrunc,sparse status=none
rm -f "${W:?}/${BIG:?}.part"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=pclinuxos-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=pclinuxos-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
on() { local who=$1; shift; ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
vm() {      # vm NAME [rescue|drive|both]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL,discard=unmap" -device "nvme,drive=internal,serial=$SERIAL")
    case ${2:-} in
    rescue) d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1"
                -drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512") ;;
    both) d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick"
              -drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512") ;;
    drive) d+=(-drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512") ;;
    esac
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none -vga virtio -monitor none -machine q35 \
        -qmp "unix:$W/qmp-$1.sock,server,nowait" \
        -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd" \
        -drive "if=pflash,format=raw,unit=1,file=$W/vars.fd" \
        -device qemu-xhci,id=usb -device virtio-rng-pci "${d[@]}" \
        -netdev "user,id=n,hostfwd=tcp:127.0.0.1:$PORT-:22" -device "e1000e,netdev=n,mac=$MAC" \
        -serial "file:$W/console-$1.log" </dev/null >"$W/qemu-$1.log" 2>&1 &
    qemu_pid=$!
}
wait_ssh() {     # wait_ssh USER SECONDS
    local end=$((SECONDS + $2))
    while ((SECONDS < end)); do
        kill -0 "$qemu_pid" 2>/dev/null || return 1
        timeout 30 ssh "${OPTS[@]}" "$1@127.0.0.1" true 2>/dev/null && return 0
        sleep 5
    done
    return 1
}
vm_off() {      # vm_off USER CMD: CMD powers it off; then waits, and kills only this QEMU
    on "$1" "$2" >/dev/null 2>&1 || true
    for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || return 0; sleep 1; done
    kill "$qemu_pid" 2>/dev/null; sleep 3; kill -9 "$qemu_pid" 2>/dev/null || true
}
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
shots() { local n=$1 t0=$SECONDS t; shift; ( for t in "$@"; do sleep $((t0 + t - SECONDS > 0 ? t0 + t - SECONDS : 0)); shot "$n" "${t}s"; done ) & }
trap '[[ -z $qemu_pid ]] || kill "$qemu_pid" 2>/dev/null || true' EXIT

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P/rpms && install -d -m 700 $KD'"
# The drive staged as mybig512 is (backshot1/README.md, "PCLinuxOS: mkinitrd
# and grub2, from the stick").
t0=$SECONDS
put "$HERE/pclinuxos-bootstrap.sh" "$P/pclinuxos-bootstrap.sh" 755
put "$HERE/../pclinuxos/install.sh" "$P/install.sh" 755
put "$INPUTS/$ISO" "$P/$ISO" 644
put "$INPUTS/$RPM" "$P/rpms/$RPM" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sync'
echo "  staged in $((SECONDS - t0)) s"
# The machine's earlier system, as the Thinkpad has one: an NVRAM entry
# (oldos) for a partition of the disk, and an open LVM thin pool with LUKS on
# one of its LVs.
put /dev/stdin /run/bko-seed-oldos.sh 755 <<'SH'
#!/bin/bash
set -euo pipefail
d=/dev/nvme0n1
sfdisk -q "$d" <<<'label: gpt
size=64MiB, type=uefi
size=4GiB, type=lvm'
udevadm settle
for _ in $(seq 10); do [ -b "${d}p2" ] && break; sleep 1; done
efibootmgr -q -c -d "$d" -p 1 -L oldos -l '\EFI\old\x.efi'
# Vanilla OS's, all of it active.
pvcreate -q "${d}p2"
vgcreate -q vos-root "${d}p2"
lvcreate -q -L 2G -T vos-root/root
for l in root-a root-b var; do lvcreate -q -V 1G -T vos-root/root -n "$l"; done
printf x | cryptsetup -q luksFormat --pbkdf pbkdf2 --pbkdf-force-iterations 1000 /dev/vos-root/var -
printf x | cryptsetup open --key-file - /dev/vos-root/var luks-var
lsblk -nlo NAME,TYPE "$d"
SH
on backotter "sudo -n bash /run/bko-seed-oldos.sh && sudo -n efibootmgr | grep -q oldos" >"$W/seed-oldos.txt" 2>&1 || die "couldn't seed the oldos NVRAM entry: $(cat "$W/seed-oldos.txt")"
# Nothing left of a run whose exit file is there: its mounts, its processes'
# mount namespaces, its loop devices, the disk's swap.
gone() {
    check "$1: nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -q $TDEV"
    check "$1: no process's mount namespace still holds the target or install.sh's live root" on backotter "sudo -n sh -c '! grep -qsE \"$TDEV|bko-pclos|bko-pclinuxos\" /proc/[0-9]*/mountinfo'"
    check "$1: no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -iE \"pclinuxos|livecd\")\"'"
    check "$1: nothing of the disk is left open (swap)" on backotter "! grep -q $TDEV /proc/swaps"
}
# A first run, stopped while install.sh copies the system (on the guest, so
# that it is looked at as soon as the exit file is there).
put /dev/stdin /run/bko-stopped.sh 755 <<SH
#!/bin/bash
cd / && bash $P/pclinuxos-bootstrap.sh --detach $SERIAL $P/$ISO $KD $HOST || exit 1
for i in \$(seq 300); do pgrep -x rsync >/dev/null && break; sleep 1; done
sleep 5
pgrep -x rsync >/dev/null && echo copying
t=\$SECONDS
kill "\$(cat /run/bko-pclinuxos/pid)"
for i in \$(seq 600); do [ -e /run/bko-pclinuxos/exit ] && break; sleep 0.2; done
echo "exit \$(cat /run/bko-pclinuxos/exit) after \$((SECONDS - t)) s"
pgrep -ax rsync; pgrep -af '[i]nstall.sh --firmware'; losetup -nO BACK-FILE | grep -iE 'pclinuxos|livecd'
echo "lock \$(flock -n /run/bko-pclinuxos/lock echo free)"
echo "ledger \$(wc -l <$P/old-partuuids)"
cat /run/bko-pclinuxos/install.log
SH
on backotter "sudo -n bash /run/bko-stopped.sh" >"$W/stopped.txt" 2>&1 || true
sed '/^== /,$d; s/^/  stopped: /' "$W/stopped.txt"
check "a run stopped by TERM while it copies says exit 143" sh -c "grep -qx copying '$W/stopped.txt' && grep -qE '^exit 143 after ' '$W/stopped.txt'"
check "by then install.sh is gone, with the ISO's loop device, and the lock is free" \
    sh -c "! sed '/^== /,\$d' '$W/stopped.txt' | grep -qE '^([0-9]+ |/)' && grep -qx 'lock free' '$W/stopped.txt'"
check "its log says so, and isn't a success's" \
    sh -c "grep -q 'FAILED (exit 143)' '$W/stopped.txt' && ! grep -q BKO-PCLINUXOS-INSTALL-OK '$W/stopped.txt'"
check "the earlier system's thin pool and LUKS were open, and released" \
    sh -c "grep -qE 'tpool +lvm' '$W/seed-oldos.txt' && grep -qE 'luks-var +crypt' '$W/seed-oldos.txt' && grep -q ' erasing /dev/$TDEV' '$W/stopped.txt'"
check "it kept the old partitions' GUIDs for the next run" grep -qx 'ledger 2' "$W/stopped.txt"
check "its log is kept on the drive" on backotter "sudo -n sh -c 'ls $P/install-*-exit143.log >/dev/null'"
gone stopped
t0=$SECONDS
on backotter "sudo -n bash -c 'cd / && bash $P/pclinuxos-bootstrap.sh --detach $SERIAL $P/$ISO $KD $HOST'" >"$W/detach.txt" 2>&1 || true
cat "$W/detach.txt"
check "--detach returns at once, naming the run's pid" grep -qE '^detached: pid [0-9]+,' "$W/detach.txt"
on backotter "sudo -n bash $P/pclinuxos-bootstrap.sh --detach $SERIAL $P/$ISO $KD $HOST" >"$W/detach-2.txt" 2>&1 || true
check "a second --detach is refused while the first runs: $(tr '\n' ' ' <"$W/detach-2.txt")" grep -q 'already running as pid' "$W/detach-2.txt"
rc=
while ((SECONDS - t0 < INSTALL_TIMEOUT)); do
    sleep 15
    kill -0 "$qemu_pid" 2>/dev/null || break
    rc=$(timeout 60 ssh "${OPTS[@]}" backotter@127.0.0.1 'cat /run/bko-pclinuxos/exit 2>/dev/null' 2>/dev/null || true)
    [[ -z $rc ]] || break
    # The log so far, for whoever watches WORK_DIR.
    timeout 60 ssh "${OPTS[@]}" backotter@127.0.0.1 'sudo -n cat /run/bko-pclinuxos/install.log' >"$W/bootstrap.log" 2>/dev/null || true
done
on backotter 'sudo -n cat /run/bko-pclinuxos/install.log' >"$W/bootstrap.log" 2>&1 || true
echo "  pclinuxos-bootstrap.sh: exit ${rc:-none} after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^== .* install.sh took' "$W/bootstrap.log" || true
tail -n 4 "$W/bootstrap.log"
check "pclinuxos-bootstrap.sh exited 0" test "${rc:-x}" = 0
check "pclinuxos-bootstrap.sh ran to the end" grep -qx BKO-PCLINUXOS-INSTALL-OK "$W/bootstrap.log"
gone finished
check "the list of old partitions is gone" on backotter "sudo -n test ! -e $P/old-partuuids"
check "the log is whole (the refused second run truncated nothing)" sh -c "head -n 1 '$W/bootstrap.log' | grep -qE '^== [0-9:]+ stick: kernel '"
check "the log is kept on the drive" on backotter "sudo -n sh -c 'ls $P/install-*-exit0.log >/dev/null'"
check "the earlier system's entry, oldos, was deleted" grep -qE '^deleting Boot[0-9A-F]{4} ' "$W/bootstrap.log"
check "nvme and nvme-core are there for every kernel" sh -c "grep -qE ': nvme is ' '$W/bootstrap.log' && grep -qE ': nvme-core is ' '$W/bootstrap.log'"
check "GRUB's prefix is by partition number, (,gpt3)" grep -qE '^GRUB.s prefix: \(,gpt3\)/' "$W/bootstrap.log"
check "the ESP has EFI/pclinuxos/grubx64.efi and no EFI/BOOT/BOOTX64.EFI" \
    sh -c "grep -qx 'ESP: EFI/pclinuxos/grubx64.efi' '$W/bootstrap.log' && ! grep -qi '^ESP: EFI/BOOT/BOOTX64.EFI' '$W/bootstrap.log'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "an NVRAM entry pclinuxos for \\EFI\\pclinuxos\\grubx64.efi, first in BootOrder" sh -c "
    n=\$(sed -n 's/^Boot\\([0-9A-F]\\{4\\}\\)\\* pclinuxos\\b.*/\\1/p' '$W/efibootmgr-rescue.txt' | head -n 1)
    test -n \"\$n\" && grep -E \"^Boot\$n\" '$W/efibootmgr-rescue.txt' | grep -qi 'EFI.pclinuxos.grubx64.efi' &&
    grep -qE \"^BootOrder: \$n\" '$W/efibootmgr-rescue.txt'"
check "no oldos entry in NVRAM" sh -c "! grep -q oldos '$W/efibootmgr-rescue.txt'"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
on backotter "sudo -n systemctl poweroff" >/dev/null 2>&1 || true
for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
kill "$qemu_pid" 2>/dev/null || true
qemu_pid=

# booted NAME: the checks of every boot of the installed disk (facts in
# WORK_DIR/NAME-facts.txt).
NET_RULE=/etc/udev/rules.d/70-persistent-net.rules
booted() {
    local n=$1 cur
    on root 'sh -s' <"$HERE/../compare/boot-state.sh" >"$W/$n-state.txt" 2>&1 || true
    on root 'cat /etc/os-release; runlevel; uname -r; efibootmgr -v | grep -Ev "^ +(dp|data):"; findmnt -R /; lsblk -o NAME,TYPE,SIZE,FSTYPE,PARTTYPE; cat /proc/swaps /etc/fstab;
             ls -la /boot /boot/EFI/EFI; cat /proc/cmdline; ip -br addr; cat /etc/udev/rules.d/70-persistent-net.rules; ls -la --time-style=full-iso /etc/ssh;
             find /var/run -type d -printf "var-run %m %U:%G %P\n" | sort -k 4;
             grep -E "^[[:space:]]*(menuentry|submenu|linux) " /boot/grub2/grub.cfg; ps ax -o pid,args | grep -iE "sddm|consolekit|console-kit|upower|powerdevil" | grep -v grep' >"$W/$n-facts.txt" 2>&1 || true
    check "the boot finished, no service down: $(grep -E '^(init|state|failed) ' "$W/$n-state.txt" | paste -sd ' ' -)" \
        sh -c "grep -qx 'init rc.d-chkconfig' '$W/$n-state.txt' && grep -qx 'state running' '$W/$n-state.txt' && ! grep -q '^failed ' '$W/$n-state.txt'"
    check "os-release says ID=pclinuxos" grep -qx 'ID=pclinuxos' "$W/$n-facts.txt"
    check "the host name is $HOST: the kernel's, /etc/hostname, /etc/sysconfig/network" \
        on root "test \"\$(cat /proc/sys/kernel/hostname)\" = $HOST && test \"\$(cat /etc/hostname)\" = $HOST && grep -qx HOSTNAME=$HOST /etc/sysconfig/network"
    check "runlevel 5" on root 'test "$(runlevel)" = "N 5"'
    check "SDDM runs, and its greeter" on root 'for i in $(seq 30); do pgrep -f [s]ddm-greeter >/dev/null && pgrep -x sddm >/dev/null && exit 0; sleep 2; done; exit 1'
    check "eth0 is the card, with a persistent-net rule of its own" on root "grep -q 'ATTR{address}==\"$MAC\".*NAME=\"eth0\"' $NET_RULE && test \"\$(cat /sys/class/net/eth0/address)\" = $MAC"
    check "/ is ext4 on ${TDEV}p3, /home ext4 on p4, /boot/EFI the vfat ESP p1, swap p2" \
        on root "test \"\$(findmnt -no SOURCE,FSTYPE / | tr -s ' ')\" = '/dev/${TDEV}p3 ext4' && test \"\$(findmnt -no SOURCE,FSTYPE /home | tr -s ' ')\" = '/dev/${TDEV}p4 ext4' &&
                 test \"\$(findmnt -no SOURCE,FSTYPE /boot/EFI | tr -s ' ')\" = '/dev/${TDEV}p1 vfat' && grep -q ^/dev/${TDEV}p2 /proc/swaps &&
                 test \"\$(lsblk -no PARTTYPE /dev/${TDEV}p1)\" = c12a7328-f81f-11d2-ba4b-00a0c93ec93b"
    check "root by key only: sshd -T, and no password in shadow" \
        on root 'sshd -T 2>/dev/null | grep -qiE "^permitrootlogin (without-password|prohibit-password)$" && grep -q "^root:[*]:" /etc/shadow'
    check "no SSH host key is the image's (all made for this install)" on root 'test -z "$(find /etc/ssh -name "ssh_host_*" ! -newermt 2026-06-01)"'
    check "the user tester, its password in /root/tester-password (600)" on root 'id tester >/dev/null && test "$(stat -c "%a %s" /root/tester-password)" = "600 21"'
    check "grub.cfg boots a kernel and lists no other disk's system" \
        on root 'grep -q "^[[:space:]]*linux[[:space:]]" /boot/grub2/grub.cfg && ! grep -qE "^[[:space:]]*(menuentry|submenu) .*(\(on /dev/|BackOtter|osprober)" /boot/grub2/grub.cfg &&
                 ! grep -q "root=/dev/sd" /boot/grub2/grub.cfg && test ! -e /etc/default/grub.d/zz-bko-build-no-os-prober.cfg'
    check "no EFI/BOOT/BOOTX64.EFI on the ESP" on root '! ls /boot/EFI/EFI/BOOT/ 2>/dev/null | grep -qix bootx64.efi'
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'")
    check "the firmware booted Boot$cur, \\EFI\\pclinuxos\\grubx64.efi" sh -c "grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qi 'EFI.pclinuxos.grubx64.efi'"
}

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/hostname /etc/hosts /etc/sysconfig/network /etc/nsswitch.conf /etc/inittab /etc/ssh/ssh_host_ed25519_key /root/.ssh/authorized_keys; find /etc/rc.d/rc?.d -type l | sort'

if ((${#fails[@]} == 0)); then
    echo "== pclinuxos: the disk alone, from NVRAM"
    t0=$SECONDS
    vm pclinuxos
    shots pclinuxos 15 30 60
    if wait_ssh root 300; then
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        booted pclinuxos
        on root "sha256sum <$NET_RULE" >"$W/net-rule.1" || true
        vm_off root poweroff
    else
        echo "  FAIL  the installed disk never answered on SSH (screen-pclinuxos-*.png)"
        fails+=(pclinuxos-boot)
        kill "$qemu_pid" 2>/dev/null || true
    fi
    qemu_pid=
fi

if ((${#fails[@]} == 0)); then
    echo "== again: the disk and $BIG, from NVRAM"
    t0=$SECONDS
    vm again drive
    shots again 30 60
    if wait_ssh root 300; then
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        booted again
        on root "sha256sum <$NET_RULE" >"$W/net-rule.2" || true
        check "the network rule is the first boot's" cmp -s "$W/net-rule.1" "$W/net-rule.2"
        if ((IDLE_MIN > 0)); then
            echo "  idle for $IDLE_MIN min, the greeter up"
            boot=$(on root 'cat /proc/sys/kernel/random/boot_id')
            sleep $((IDLE_MIN * 60))
            on root 'cat /proc/sys/kernel/random/boot_id; cut -d" " -f1 /proc/uptime; dmesg | grep -iE "PM: suspend|entering sleep|s2idle|hibernation: hibernation entry"; ps ax -o args | grep -iE "[p]owerdevil|[u]powerd"' >"$W/idle.txt" 2>&1 || true
            check "idle for $IDLE_MIN min: answering, the same boot, no suspend in the kernel's log" \
                sh -c "grep -qx '$boot' '$W/idle.txt' && ! grep -qiE 'suspend|entering sleep|s2idle|hibernation' '$W/idle.txt'"
            shot again idle
        fi
        # BackShot1 staged on the drive, as `backshot1 stage` does on
        # mybig512 (the keys are there already), then bs1-adopt twice.
        names=()
        on root "$MOUNT_BIG && mkdir -p $BS1/bin $BS1/runs" >/dev/null
        printf 'SOURCE_HOST=%s\nINTERNAL_SERIAL=%s\nBACKUP_LABEL=%s\n' "$HOST" "$SERIAL" "$BIG" >"$W/bs1.conf"
        for x in common backup restore verify manifest ostree abroot adopt luks unlock-key list efi to-stick; do names+=("$HERE/backshot1/bs1-$x"); done
        scp "${SCP_OPTS[@]}" "${names[@]}" "$HERE/../ostree_paths.py" "$W/bs1.conf" "root@127.0.0.1:$BS1/"
        on root "chmod 755 $BS1/bs1-*; chmod 600 $BS1/keys/*; mount | grep ' $B '" || true
        on root "$ADOPT_FILES" >"$W/adopt-files-0.txt" || true
        set +e
        on root "sh $BS1/bs1-adopt" >"$W/adopt.log" 2>&1
        rc=$?
        set -e
        echo "  bs1-adopt: exit $rc (adopt.log)"
        check "bs1-adopt passes" test "$rc" = 0
        check "bs1-adopt says PCLinuxOS, under sysv" grep -qx '== pclinuxos, under sysv' "$W/adopt.log"
        on root "$ADOPT_FILES" >"$W/adopt-files.txt" || true
        diff "$W/adopt-files-0.txt" "$W/adopt-files.txt" | sed 's/^/  adopt: /' || true
        check "it changed no init link" sh -c "grep -q '^/etc/rc.d/' '$W/adopt-files.txt' && test \"\$(grep '^/etc/rc.d/' '$W/adopt-files-0.txt')\" = \"\$(grep '^/etc/rc.d/' '$W/adopt-files.txt')\""
        check "avahi-daemon and sshd run" on root 'pgrep -x avahi-daemon >/dev/null && pgrep -x sshd >/dev/null'
        set +e
        on root "sh $BS1/bs1-adopt" >"$W/adopt-2.log" 2>&1
        rc=$?
        set -e
        on root "$ADOPT_FILES" >"$W/adopt-files-2.txt" || true
        check "a second bs1-adopt changes nothing" sh -c "test $rc = 0 && cmp -s '$W/adopt-files.txt' '$W/adopt-files-2.txt'"
        check "the fixed host key still answers" on root true
        on root "umount $B" || true
        vm_off root poweroff
    else
        echo "  FAIL  the installed disk never answered on SSH again (screen-again-*.png)"
        fails+=(again-boot)
        kill "$qemu_pid" 2>/dev/null || true
    fi
    qemu_pid=
fi
if ((${#fails[@]} == 0)); then
    echo "== to-stick: the disk, $BIG and the stick, from NVRAM"
    vm to-stick both
    if wait_ssh root 300; then
        on root "$MOUNT_BIG" >/dev/null || true
        set +e
        on root "bash $BS1/bs1-to-stick" >"$W/to-stick.log" 2>&1
        rc=$?
        set -e
        tail -n 5 "$W/to-stick.log" | sed 's/^/  /'
        check "bs1-to-stick passes" test "$rc" = 0
        sleep 10
        if wait_ssh backotter 400 && on backotter 'test -f /cdrom/.disk/backotter.json'; then
            echo "  ok    the stick answers, $SECONDS s into the rehearsal"
            on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-stick.txt" 2>&1 || true
            check "the stick's entry was used once: no BootNext left, pclinuxos first in BootOrder" sh -c "
                n=\$(sed -n 's/^Boot\\([0-9A-F]\\{4\\}\\)\\* pclinuxos\\b.*/\\1/p' '$W/efibootmgr-stick.txt' | head -n 1)
                ! grep -q '^BootNext' '$W/efibootmgr-stick.txt' && test -n \"\$n\" && grep -qE \"^BootOrder: \$n\" '$W/efibootmgr-stick.txt'"
            vm_off backotter 'sudo -n systemctl poweroff'
        else
            echo "  FAIL  the stick never answered (console-to-stick.log)"
            fails+=(to-stick)
            kill "$qemu_pid" 2>/dev/null || true
        fi
    else
        echo "  FAIL  the installed disk never answered on SSH with the stick there"
        fails+=(to-stick-boot)
        kill "$qemu_pid" 2>/dev/null || true
    fi
    qemu_pid=
fi
wait 2>/dev/null || true
if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
# A GUEST_DIR for bs1-qemu.py: the disk, its key, and the NVRAM its install
# wrote (which bs1-qemu.py takes with --no-secure-boot in vm-run-options).
mkdir -p "$W/guest"
ln -sfn "$INTERNAL" "$W/guest/pclinuxos-nvme.qcow2"
cp "$K/id_ed25519" "$W/guest/id_ed25519"
cp "$W/vars.fd" "$W/guest/uefi-vars.fd"
echo "--uefi --no-secure-boot" >"$W/guest/vm-run-options"
echo PASS
