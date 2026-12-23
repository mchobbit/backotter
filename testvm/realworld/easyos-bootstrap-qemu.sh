#!/usr/bin/env bash
# Rehearse easyos-bootstrap.sh end to end in QEMU: the rescue stick puts
# EasyOS 7.5.3 onto a blank NVMe disk as its author installs it (the drive
# image dd'd to the whole disk), the first boot's answers and BackShot1's
# SSH written offline into the working partition, from the image on a fake
# mybig512; then that disk boots Limine from the firmware's removable path,
# nothing typed.  On a KVM host; nothing is downloaded (QEMU's user network
# serves the guest's DHCP):
#
#   easyos-bootstrap-qemu.sh TEST_IMG IMG WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); IMG easy-7.5.3-amd64.img (its size and SHA-256 are checked by
# easyos-bootstrap.sh).  Everything is written in WORK_DIR: the stick's copy
# (with a fresh key added by stick/add-ssh-key.sh), a 32 GiB NVMe disk
# (serial BKOEASYTEST), a fake mybig512 (USB, GPT, one 12 GiB XFS partition
# labelled mybig512, as the A100's), OVMF's variables, keys, logs,
# screenshots.  The drive is staged over SSH as mybig512 is: the image and
# the script in backshot1/easyos/, the keys in backshot1/keys/.  The firmware
# is OVMF's Secure Boot build with an empty store, so Secure Boot is off but
# supported, as on the laptop (Limine is unsigned).  8 GiB of RAM.  Four
# boots:
#
#   rescue   the stick, the blank disk and the drive: easyos-bootstrap.sh;
#            then the teardown: nothing of the disk or /run/bko-easyos still
#            mounted, in any process's mount namespace, no loop device left
#            on the image or easy.sfs, no NVRAM entry made, and the drive
#            unmounts
#   easyos   the disk alone (the variable store the rescue left), nothing
#            typed, until root's SSH answers with the fixed host key; then:
#            the firmware booted the disk's removable path (its own option
#            for the NVMe disk, no file path but \EFI\BOOT\BOOTX64.EFI);
#            EasyOS 7.5.3 (DISTRO_SPECS); / an overlay whose upper is
#            easyos/.session/session1 on the ext4 named by wkg_uuid=, no
#            zram (PUPSTATE EOS_TOP_LEVEL_ZRAM 0, nothing mounted from
#            /dev/zram*); p2 grown by the first boot to the disk's end and
#            its ext4 with it; the host name; sshd running, sshd -T root by
#            key only with the fixed ed25519 key alone; TCP wrappers let
#            sshd in, hosts.deny still ALL: ALL; NetworkManager running; no
#            firewall rule in front of tcp 22; no fscrypt policy on
#            releases, files, .session or containers; nothing asked: one
#            keymap.* file (04 asked no keyboard: the rescue's profile was
#            the boot's), CONFIG as written, .qlang en, root's shadow line
#            still "*" (05 asked no password), no menu choice left pending
#            (MENU_LEFT: no .rollback.flg, .fsckme.flg only rc.sysinit's
#            running flag, no root/bootcnt.txt), and SSH answered under
#            PROMPT_LIMIT s after power-on (every timed prompt of the
#            initrd waits 240 or 300 s, an untimed one for ever; the
#            menu's 15 s fits); a
#            marker written to /root; EasyOS's own poweroff then ends the
#            machine by itself (nothing asked at shutdown)
#   easyos-drive  the disk and the drive: the marker kept, in
#            .session/session1 itself; nothing asked again (still one
#            keymap.* file, with the drive's USB disk present); the drive
#            mounts (EasyOS's kernel reads its XFS) and BackShot1's scripts
#            are staged on it as `backshot1 stage` does; EasyOS's python3
#            runs and each staged script parses in what its first line
#            names, as puppy-bootstrap-qemu.sh does it; then, the drive
#            unmounted, the backshot1 driver's own DRIVE line (its
#            `modprobe -q xfs` and BusyBox's `mount -t xfs LABEL=`) mounts it again
#            (nothing else of BackShot1 runs here: bs1-qemu.py's cycle is
#            the next rehearsal, docs/design/easyos.md)
#   easyos-fallback  the disk alone with a fresh variable store: EasyOS
#            needs no NVRAM entry (Limine on the removable path, nothing
#            registered), so this is the laptop after a firmware reset; SSH
#            answers and the marker is there
#
# EasyOS's kernel line has no serial console (limine.conf is the image's),
# so the boot's screen is kept as WORK_DIR/screen-NAME-*.png and the
# nothing-asked checks read what each prompt would have left behind, and
# time the boot: PROMPT_LIMIT=SECONDS (default 240) bounds power-on to SSH
# answering (wait_ssh's polling only lengthens it).  The initrd's timed
# prompts: ask-language's dialog --timeout 240, the keyboard's, root's
# password's and the fscrypt password's read -t 300 (inc/00functions); its
# untimed ones (03's wantencrypt, the menu once a key stops its timer) never
# end; the menu's read -t 15 is the one wait a normal boot has.
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR instead.
# ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it isn't ../../stick's.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
TEST_IMG=${1:?usage: easyos-bootstrap-qemu.sh TEST_IMG IMG WORK_DIR [PORT]}
EIMG=${2:?}
W=${3:?}
PORT=${4:-3023}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOEASYTEST HOST=easytest
TDEV=nvme0n1 SIZE=32G           # the target disk
WKG_UUID=0be90b8b-f199-4087-a35e-8c30e52b6bf4
E=/mnt/${TDEV}p2/easyos         # the working folder, as EasyOS has it mounted
LIMIT=${PROMPT_LIMIT:-240}
BIG=mybig512                   # bs1.conf's BACKUP_LABEL, as the A100's was
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/easyos
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "easyos-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi hold xcheck zimaos"

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $TEST_IMG && -s $EIMG ]] || die "no $TEST_IMG or $EIMG"
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C easyos-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@easyos-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'easyos-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"

cp "$TEST_IMG" "$W/stick.img"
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
rm -f "$W/$BIG.raw" "$W/$BIG.part"
truncate -s 12G "$W/$BIG.part"
mkfs.xfs -q -L "$BIG" "$W/$BIG.part"
truncate -s 12290M "$W/$BIG.raw"
sfdisk -q --label gpt "$W/$BIG.raw" <<<"start=2048,size=25165824,type=L"
dd if="$W/$BIG.part" of="$W/$BIG.raw" bs=1M seek=1 conv=notrunc,sparse status=none
rm -f "$W/$BIG.part"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=easyos-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=easyos-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
vm() {      # vm NAME [rescue|drive] [VARS]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "nvme,drive=internal,serial=$SERIAL")
    local big=(-drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512")
    # Secure Boot's firmware with an empty store (off, but supported).
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    case ${2:-} in
    rescue) d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1" "${big[@]}") ;;
    drive) d+=("${big[@]}") ;;
    esac
    rm -f "$W/qmp-$1.sock"
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none \
        -qmp "unix:$W/qmp-$1.sock,server,nowait" \
        "${fw[@]}" -drive "if=pflash,format=raw,unit=1,file=${3:-$W/vars.fd}" \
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
# vm_off USER CMD: CMD powers it off; then waits up to 120 s, and kills only
# this QEMU.  off_by_itself says whether it had ended on its own.
off_by_itself=no
vm_off() {
    off_by_itself=no
    ON_TIMEOUT=60 on "$1" "$2" >/dev/null 2>&1 || true
    for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || { off_by_itself=yes; break; }; sleep 1; done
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
trap 'vm_kill' EXIT

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
on backotter 'sudo -n efibootmgr' >"$W/efibootmgr-before.txt" 2>&1 || true
# The drive staged as mybig512 is (docs/design/easyos.md): the script and
# the image in backshot1/easyos/, the keys in backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount -t xfs LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/easyos-bootstrap.sh" "$P/easyos-bootstrap.sh" 755
put "$EIMG" "$P/$(basename "$EIMG")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/easyos-bootstrap.sh $SERIAL $P/$(basename "$EIMG") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  easyos-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^image: |keyboard hardware profile' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "easyos-bootstrap.sh ran to the end" grep -qx BKO-EASYOS-INSTALL-OK "$W/bootstrap.log"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -q '$TDEV'"
check "nothing of the bootstrap's /run/bko-easyos is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-easyos' && ! test -e /run/bko-easyos"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-easyos /proc/[0-9]*/mountinfo'"
check "no loop device is left on the image or easy.sfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-easyos|easy\\.sfs|easy-7\")\"'"
on backotter 'sudo -n efibootmgr' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "no NVRAM entry made (EasyOS registers none)" cmp -s "$W/efibootmgr-before.txt" "$W/efibootmgr-rescue.txt"
check "the drive unmounts (the image isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
# MOUNT_BIG (run on EasyOS): the drive at $B.  EasyOS's mount is a script
# over BusyBox's, which, given no -t, tries only the types already in
# /proc/filesystems, and xfs is a module (xfs.ko, loaded by nothing before
# this): so the module first, the device by util-linux's blkid (a full
# probe, no cache; no /dev/disk/by-label needed), then mount -t xfs.  Its
# errors stay on stderr; a failure prints what it saw.
MOUNT_BIG="mkdir -p $B; modprobe xfs; dev=; for i in \$(seq 15); do
    dev=\$(blkid -c /dev/null -o device -t LABEL=$BIG | head -n 1)
    [ -n \"\$dev\" ] && mount -t xfs \"\$dev\" $B && break; sleep 2; done
    mountpoint -q $B || { echo \"MOUNT_BIG: LABEL=$BIG is '\$dev'; xfs in /proc/filesystems: \$(grep -cw xfs /proc/filesystems)\" >&2; blkid >&2; false; }"
# PARSE_BS1 (run on EasyOS in $BS1): each staged script parsed by the
# interpreter its first line names, without running it; names each failure.
PARSE_BS1=$(cat <<'SH'
bad=0
for f in bs1-* *.py; do
    h=$(head -n 1 "$f") || { echo "  unreadable: $f"; bad=1; continue; }
    case $f:$h in
    (*.py:* | *:'#!/usr/bin/env python3' | *:'#!/usr/bin/python3')
        how=python3; python3 -c 'import ast,sys; ast.parse(open(sys.argv[1], "rb").read(), sys.argv[1])' "$f" ;;
    (*:'#!/bin/sh')
        # bs1-adopt starts in sh and re-execs itself in bash before its
        # bash-only part: bash parses that whole file, sh the rest.
        if grep -q 'exec bash "$0"' "$f"; then how='bash, after its sh start'; bash -n "$f"
        else how=sh; sh -n "$f"; fi ;;
    (*:'#!/bin/bash' | *:'#!/usr/bin/env bash' | *:'# '*)
        how=bash; bash -n "$f" ;;
    (*)
        how="nothing parses it: $h"; false ;;
    esac || { echo "  does not parse: $f ($how)"; bad=1; }
done
exit $bad
SH
)
# MENU_LEFT (run on EasyOS, sh -s E DEV): what a choice in the initrd's
# menu (inc/00functions menu_delay_func) leaves for later; prints each, and
# fails if any.  RBSAVED, RBPRISTINE, RBPREVVER: E/.rollback.flg (init's
# /sbin/rollback removes it the same boot). FSCHECK: E/.fsckme.flg
# "DEV,ext4,REQUEST" (/sbin/fscheck removes it the same boot); this file is
# also EasyOS's running flag, "DEV,ext4," from rc.sysinit at every boot
# (rc.shutdown removes it, or appends MAXIMAL to ask for a check), so only
# that exact text is fine. NOX: .session/session1/root/bootcnt.txt (root's
# .profile moves it to /tmp at login). E/.easyos-bootcnt is 06hardware-
# setup's boot counter, not a menu choice.
MENU_LEFT=$(cat <<'SH'
e=$1 dev=$2 bad=0
if test -e "$e/.rollback.flg"; then echo ".rollback.flg: $(cat "$e/.rollback.flg")"; bad=1; fi
if test -e "$e/.fsckme.flg" && test "$(cat "$e/.fsckme.flg")" != "$dev,ext4,"; then
    echo ".fsckme.flg: $(cat "$e/.fsckme.flg")"; bad=1
fi
if test -e "$e/.session/session1/root/bootcnt.txt"; then echo ".session/session1/root/bootcnt.txt"; bad=1; fi
exit $bad
SH
)
# booted NAME UP: an EasyOS boot's checks (facts in WORK_DIR/NAME-facts.txt);
# UP is the seconds from power-on to SSH answering.
booted() {
    local n=$1 up=$2
    on root 'mountpoint -q /sys/firmware/efi/efivars || mount -t efivarfs -o ro efivarfs /sys/firmware/efi/efivars;
             cat /etc/DISTRO_SPECS /etc/rc.d/PUPSTATE; hostname; cat /proc/cmdline; grep -E " / |zram" /proc/mounts;
             efibootmgr -v | grep -Ev "^ +(dp|data):"; ls -la '"$E"' '"$E"'/sfs/settings/initrd' >"$W/$n-facts.txt" 2>&1 || true
    check "EasyOS 7.5.3 (DISTRO_SPECS)" grep -qxE "DISTRO_VERSION=['\"]?7\\.5\\.3['\"]?" "$W/$n-facts.txt"
    check "/ is the overlay with upper easyos/.session/session1; wkg_uuid= is $TDEV's p2" \
        on root "grep -E '^[^ ]+ / overlay ' /proc/mounts | grep -q 'upperdir=[^,]*/easyos/\\.session/session1,' &&
                 grep -qw 'wkg_uuid=$WKG_UUID' /proc/cmdline && test \"\$(blkid -s UUID -o value /dev/${TDEV}p2)\" = $WKG_UUID &&
                 grep -q \"^WKG_UUID='$WKG_UUID'\" /etc/rc.d/PUPSTATE && mountpoint -q /mnt/${TDEV}p2"
    check "no zram top layer: EOS_TOP_LEVEL_ZRAM 0, nothing mounted from /dev/zram*" \
        on root "grep -qx \"EOS_TOP_LEVEL_ZRAM='0'\" /etc/rc.d/PUPSTATE && ! grep -q '^/dev/zram' /proc/mounts && test \"\$(cat $E/.zramtl.flg)\" = 0"
    check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
    check "sshd is running" on root 'pidof sshd >/dev/null'
    on root 'sshd -T' >"$W/$n-sshd.txt" 2>&1 || true
    check "sshd -T: root by key only, no passwords, the fixed ed25519 key alone" \
        sh -c "grep -qixE 'permitrootlogin (prohibit-password|without-password)' '$W/$n-sshd.txt' && grep -qix 'passwordauthentication no' '$W/$n-sshd.txt' &&
               test \"\$(grep -ic '^hostkey ' '$W/$n-sshd.txt')\" = 1 && grep -qix 'hostkey /etc/ssh/ssh_host_ed25519_key' '$W/$n-sshd.txt'"
    check "no fscrypt policy on releases, files, .session or containers" \
        on root "for d in releases files .session containers; do ! fscryptctl get_policy $E/\$d >/dev/null 2>&1 || exit 1; done"
    check "nothing asked: one keymap.* file and CONFIG as written (us, no password, its profile), .qlang en, root's shadow line *" \
        on root "cd $E/sfs/settings/initrd && test \"\$(ls -1 keymap.* | wc -l)\" = 1 && test \"\$(cat keymap.*)\" = us &&
                 grep -qx \"KEYMAP='us'\" CONFIG && grep -qx \"ALLOW_ASK_PW=''\" CONFIG &&
                 grep -qx \"KB_HW_PROFILE='\$(ls -1 keymap.* | sed 's/^keymap\\.//')'\" CONFIG &&
                 test \"\$(cat $E/.qlang)\" = en && grep -q '^root:\\*:' $E/.session/session1/etc/shadow && grep -q '^root:\\*:' /etc/shadow"
    check "no menu choice left pending (no .rollback.flg; .fsckme.flg only \"${TDEV}p2,ext4,\"; no root/bootcnt.txt)" \
        on root "sh -s $E ${TDEV}p2" <<<"$MENU_LEFT"
    check "SSH answered ${up}s after power-on (< ${LIMIT}s: no prompt of the initrd waited)" test "$up" -lt "$LIMIT"
}
# removable NAME: the firmware booted the disk's own option, its removable path.
removable() {
    local cur
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, the NVMe disk's removable path (no file path but \\EFI\\BOOT\\BOOTX64.EFI)" \
        sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$1-facts.txt' | grep -qiE 'nvme|$SERIAL' &&
               ! grep -E '^Boot$cur' '$W/$1-facts.txt' | grep -i 'File(' | grep -vqi 'EFI.BOOT.BOOTX64.EFI'"
}

if ((${#fails[@]} == 0)); then
    echo "== easyos: the disk alone, nothing typed (the first boot)"
    t0=$SECONDS
    vm easyos
    shots easyos 10 20 30 60 120 240
    if wait_ssh root 900; then
        up=$((SECONDS - t0))
        shots_stop
        echo "  ok    root's SSH, with the fixed host key, $up s after power-on"
        booted easyos "$up"
        removable easyos
        check "p2 grown to the disk's end by the first boot, its ext4 with it" \
            on root "s=\$(cat /sys/block/$TDEV/size); st=\$(cat /sys/block/$TDEV/${TDEV}p2/start); z=\$(cat /sys/block/$TDEV/${TDEV}p2/size);
                     test \$((st + z)) -ge \$((s - 2048)) && test \$(df -P -k /mnt/${TDEV}p2 | awk 'NR == 2 { print \$2 }') -ge \$((z / 2 * 9 / 10))"
        check "TCP wrappers: hosts.allow has \"sshd: ALL\" and EasyOS's \"ALL: LOCAL\", hosts.deny is still ALL: ALL" \
            on root 'grep -qx "sshd: ALL" /etc/hosts.allow && grep -qx "ALL: LOCAL" /etc/hosts.allow &&
                     test "$(grep -Ev "^[[:space:]]*(#|\$)" /etc/hosts.deny)" = "ALL: ALL"'
        check "NetworkManager is running (wired DHCP with no GUI)" on root 'pidof NetworkManager >/dev/null'
        on root 'iptables -S 2>&1; ip6tables -S 2>&1; nft list ruleset 2>&1' >"$W/easyos-firewall.txt" || true
        check "no firewall in front of tcp 22 (no DROP or REJECT rule or policy)" sh -c "! grep -qiE 'drop|reject' '$W/easyos-firewall.txt'"
        check "the session layer holds the start script, the host key and the hostname; the image's /etc/init.d/sshd still off" \
            on root "s=$E/.session/session1; test -x \$s/etc/init.d/sshd-backshot1 && test -s \$s/etc/ssh/ssh_host_ed25519_key &&
                     grep -qx $HOST \$s/etc/hostname && test ! -x /etc/init.d/sshd"
        on root 'pidof Xorg X Xwayland >/dev/null && echo "X: running" || echo "X: not running"; cat /proc/uptime' >>"$W/easyos-facts.txt" 2>&1 || true
        grep -E '^X: ' "$W/easyos-facts.txt" | sed 's/^/        /' || true
        on root 'date -u +%s >/root/bko-persist && sync' || true
        vm_off root 'poweroff'
        check "EasyOS's poweroff ended the machine by itself (nothing asked at shutdown)" test "$off_by_itself" = yes
    else
        echo "  FAIL  the installed disk never answered on SSH (screen-easyos-*.png)"
        fails+=(easyos-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)); then
    echo "== easyos-drive: the disk and $BIG: the session kept; BackShot1's scripts staged"
    t0=$SECONDS
    vm easyos-drive drive
    shots easyos-drive 10 20 30 60 120
    if wait_ssh root 600; then
        up=$((SECONDS - t0))
        shots_stop
        echo "  ok    root's SSH, $up s after power-on"
        booted easyos-drive "$up"
        removable easyos-drive
        check "the marker written before poweroff is in /root, and in .session/session1 itself" \
            on root "test -s /root/bko-persist && test -s $E/.session/session1/root/bko-persist"
        check "the drive mounts (EasyOS's kernel reads XFS)" on root "$MOUNT_BIG && mkdir -p $BS1/bin $BS1/runs"
        printf 'SOURCE_HOST=%s\nINTERNAL_SERIAL=%s\nBACKUP_LABEL=%s\n' "$HOST" "$SERIAL" "$BIG" >"$W/bs1.conf"
        names=()
        for x in $BS1_SCRIPTS; do names+=("$HERE/backshot1/bs1-$x"); done
        check "BackShot1's scripts staged on the drive" timeout --foreground 600 scp "${SCP_OPTS[@]}" "${names[@]}" "$HERE/../ostree_paths.py" "$W/bs1.conf" "root@127.0.0.1:$BS1/"
        check "EasyOS's python3 runs (bs1-manifest needs it)" on root "python3 -c 'import sys; print(sys.version_info[:2])'"
        check "each staged script parses in EasyOS's bash, sh or python3" on root "cd $BS1 && $PARSE_BS1"
        on root "umount $B" || true
        # The driver's DRIVE line, as `backshot1` builds it for this label.
        # shellcheck disable=SC2034 # the DRIVE line eval reads it
        drive_line=$(BACKUP_LABEL=$BIG BACKUP_FSTYPE=xfs; eval "$(grep -m 1 '^DRIVE=' "$HERE/backshot1/backshot1")"; echo "$DRIVE")
        check "the backshot1 driver's DRIVE line mounts the drive (modprobe -q xfs, BusyBox's mount -t xfs LABEL=)" \
            on root "$drive_line; mountpoint -q \$d && test -s \$d/backshot1/bs1-common && umount \$d && rmdir \$d"
        vm_off root 'poweroff'
    else
        echo "  FAIL  the disk never answered on SSH again (screen-easyos-drive-*.png)"
        fails+=(easyos-drive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)); then
    echo "== easyos-fallback: the disk alone, a fresh variable store (EasyOS needs no NVRAM entry)"
    cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars-fallback.fd"
    t0=$SECONDS
    vm easyos-fallback "" "$W/vars-fallback.fd"
    shots easyos-fallback 10 20 30 60
    if wait_ssh root 600; then
        shots_stop
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, from a fresh variable store"
        on root 'mountpoint -q /sys/firmware/efi/efivars || mount -t efivarfs -o ro efivarfs /sys/firmware/efi/efivars;
                 efibootmgr -v | grep -Ev "^ +(dp|data):"' >"$W/easyos-fallback-facts.txt" 2>&1 || true
        removable easyos-fallback
        check "the marker is still in /root" on root 'test -s /root/bko-persist'
        vm_off root 'poweroff'
    else
        echo "  FAIL  the disk never answered on SSH from a fresh variable store (screen-easyos-fallback-*.png)"
        fails+=(easyos-fallback-boot)
    fi
    vm_kill
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
