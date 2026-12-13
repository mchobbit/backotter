#!/usr/bin/env bash
# Rehearse puppy-bootstrap.sh end to end in QEMU: the rescue stick installs
# Puppy Linux TrixiePup64 Wayland 2606 onto a blank NVMe disk as FrugalPup
# leaves a frugal install (ESP + ext4, the save folder made ahead, PUPMODE
# 12), from the ISO on a fake mybig512, with BackShot1's SSH in the save
# layer; then that disk boots shim by the NVRAM entry, nothing typed.  On a
# KVM host with a route to the Debian archive (Puppy's apt-get, for
# openssh-server, avahi-daemon and fdisk), through QEMU's user network:
#
#   puppy-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO TrixiePup64-Wayland-2606-261203.iso (its SHA512 is checked
# by puppy-bootstrap.sh).  Everything is written in WORK_DIR: the stick's
# copy (with a fresh key added by stick/add-ssh-key.sh), a 32 GiB NVMe disk
# (serial BKOPUPTEST), a fake mybig512 (USB, GPT, one 12 GiB XFS partition
# labelled mybig512, as the Thinkpad's), OVMF's variables, keys, logs.  The
# drive is staged over SSH as mybig512 is: the ISO and the script in
# backshot1/puppy/, the keys in backshot1/keys/.  The firmware is OVMF's
# Secure Boot build with an empty store, so Secure Boot is off but
# supported, as on the laptop.  8 GiB of RAM.  Four boots:
#
#   rescue   the stick, the blank disk and the drive: puppy-bootstrap.sh;
#            then the teardown: nothing of the disk or /run/bko-puppy still
#            mounted, in any process's mount namespace, no loop device left
#            on the ISO or the sfs copies, the NVRAM entry "Puppy Linux -
#            Grub2" for \EFI\Puppy\bootx64.efi, and the drive unmounts
#   puppy    the disk alone, from NVRAM, nothing typed, until root's SSH
#            answers with the fixed host key; then: the firmware booted
#            \EFI\Puppy\bootx64.efi; Puppy 2606 (DISTRO_SPECS); PUPMODE 12
#            with the save folder trixiepup64w/dpupt64wsave on the ext4 by
#            UUID; / an overlay whose upper is that folder's upper; the host
#            name; sshd and avahi-daemon running, tcp 22 and udp 5353 open
#            with rc.firewall's INPUT policy still DROP; no first-boot
#            wizard; sshd -T root by key only; hosts.allow lets sshd in,
#            hosts.deny still ALL: ALL (TCP wrappers); sfdisk, lsblk,
#            findmnt and blkid from util-linux; a marker written to /root;
#            powered off by Puppy's own poweroff
#   puppy-drive  the disk and the drive, from NVRAM: the marker kept
#            (PUPMODE 12 wrote it through), PUPMODE 12 again; the drive
#            mounts (Puppy's kernel reads its XFS) and BackShot1's scripts
#            are staged on it as `backshot1 stage` does; Puppy's python3
#            runs (bs1-manifest needs it) and each staged script parses in
#            what its first line names: python3 (ast.parse, no .pyc
#            written) for python3 scripts and *.py, `sh -n` for #!/bin/sh
#            (`bash -n` for bs1-adopt, which re-execs itself in bash),
#            `bash -n` for #!/bin/bash and the sourced bash files, any
#            other #! fails (nothing of BackShot1 runs: bko-holt and
#            BackShot1 don't know Puppy yet, docs/design/puppy.md)
#   puppy-fallback  the disk alone with a fresh variable store (no NVRAM
#            entry): the firmware's removable path \EFI\BOOT\BOOTX64.EFI
#            on the disk boots it, SSH answers, the marker is there
#
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR instead.
# ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it isn't ../../stick's.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: puppy-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-2998}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOPUPTEST HOST=puptest
TDEV=nvme0n1 SIZE=32G           # the target disk
PSUB=/trixiepup64w
BIG=mybig512                   # bs1.conf's BACKUP_LABEL, as the Thinkpad's (thinkpad.conf)
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/puppy
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "puppy-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi"

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -p -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C puppy-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@puppy-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'puppy-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"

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
rm -f "$W/$BIG.raw" "$W/$BIG.part"
truncate -s 12G "$W/$BIG.part"
mkfs.xfs -q -L "$BIG" "$W/$BIG.part"
truncate -s 12290M "$W/$BIG.raw"
sfdisk -q --label gpt "$W/$BIG.raw" <<<"start=2048,size=25165824,type=L"
dd if="$W/$BIG.part" of="$W/$BIG.raw" bs=1M seek=1 conv=notrunc,sparse status=none
rm -f "$W/$BIG.part"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=puppy-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=puppy-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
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
# shot NAME TAG: the screen as WORK_DIR/screen-NAME-TAG.png, through QMP;
# shots NAME SECONDS...: one after each (in the background).  Puppy's
# kernel line has no serial console.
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
# The drive staged as mybig512 is (docs/design/puppy.md, "Real run"): the
# script and the ISO in backshot1/puppy/, the keys in backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/puppy-bootstrap.sh" "$P/puppy-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/puppy-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  puppy-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
tail -n 3 "$W/bootstrap.log"
check "puppy-bootstrap.sh ran to the end" grep -qx BKO-PUPPY-INSTALL-OK "$W/bootstrap.log"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -q '$TDEV'"
check "nothing of the bootstrap's /run/bko-puppy is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-puppy' && ! test -e /run/bko-puppy"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-puppy /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or the sfs copies" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-puppy|\\.sfs\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "the NVRAM entry \"Puppy Linux - Grub2\" for \\EFI\\Puppy\\bootx64.efi" sh -c "grep -F 'Puppy Linux - Grub2' '$W/efibootmgr-rescue.txt' | grep -qi 'EFI.Puppy.bootx64.efi'"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
# PARSE_BS1 (run on Puppy in $BS1): each staged script parsed by the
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
# booted NAME: a Puppy boot's checks (facts in WORK_DIR/NAME-facts.txt).
booted() {
    local n=$1
    on root '. /etc/rc.d/PUPSTATE; echo "PUPMODE=$PUPMODE"; echo "PUPSAVE=$PUPSAVE"; echo "PDEV1=$PDEV1"; cat /etc/DISTRO_SPECS;
             cat /etc/os-release; hostname; cat /proc/cmdline; grep " / " /proc/mounts; efibootmgr -v | grep -Ev "^ +(dp|data):"' >"$W/$n-facts.txt" 2>&1 || true
    check "PUPMODE 12, the save folder $PSUB/dpupt64wsave" sh -c "grep -qx PUPMODE=12 '$W/$n-facts.txt' && grep -qE '^PUPSAVE=[^,]+,ext4,$PSUB/dpupt64wsave\$' '$W/$n-facts.txt'"
    check "/ is the overlay with the save folder's upper" on root "grep -E '^[^ ]+ / overlay ' /proc/mounts | grep -q 'upperdir=[^,]*dpupt64wsave/upper\\|upperdir=/pup_rw'"
    check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
}
# bootcur NAME WANT: the firmware's BootCurrent entry names WANT (a regex).
bootcur() {
    local cur
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, $2" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$1-facts.txt' | grep -qiE '$2'"
}

if ((${#fails[@]} == 0)); then
    echo "== puppy: the disk alone, from NVRAM, nothing typed"
    t0=$SECONDS
    vm puppy
    shots puppy 15 30 60 120
    if wait_ssh root 600; then
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        booted puppy
        check "Puppy $(basename "$ISO"): DISTRO_FILE_PREFIX dpupt64w, DISTRO_VERSION 2606" \
            sh -c "grep -qxE \"DISTRO_FILE_PREFIX=['\\\"]?dpupt64w['\\\"]?\" '$W/puppy-facts.txt' && grep -qxE \"DISTRO_VERSION=['\\\"]?2606['\\\"]?\" '$W/puppy-facts.txt'"
        bootcur puppy 'Puppy Linux - Grub2.*EFI.Puppy.bootx64.efi'
        check "pdrv is the ext4's UUID, psubdir $PSUB, pmedia=atahd" sh -c "grep -qE 'pmedia=atahd pdrv=[0-9a-f-]{36} psubdir=$PSUB pfix=fsck,fsckp' '$W/puppy-facts.txt'"
        check "sshd and avahi-daemon are running" on root 'pidof sshd >/dev/null && pidof avahi-daemon >/dev/null'
        check "tcp 22 and udp 5353 open in front of rc.firewall, whose INPUT policy is still DROP" \
            on root 'iptables -S INPUT | grep -qx -- "-P INPUT DROP" && iptables -C INPUT -p tcp --dport 22 -j ACCEPT &&
                     iptables -C INPUT -p udp --dport 5353 -j ACCEPT && ip6tables -C INPUT -p tcp --dport 22 -j ACCEPT'
        on root 'sshd -T' >"$W/puppy-sshd.txt" 2>&1 || true
        check "sshd -T: root by key only, no passwords" sh -c "grep -qixE 'permitrootlogin (prohibit-password|without-password)' '$W/puppy-sshd.txt' && grep -qix 'passwordauthentication no' '$W/puppy-sshd.txt'"
        check "TCP wrappers: hosts.allow has \"sshd: ALL\" and Puppy's \"ALL: LOCAL\", hosts.deny is still ALL: ALL" \
            on root 'grep -qx "sshd: ALL" /etc/hosts.allow && grep -qx "ALL: LOCAL" /etc/hosts.allow &&
                     test "$(grep -Ev "^[[:space:]]*(#|\$)" /etc/hosts.deny)" = "ALL: ALL"'
        check "no first-boot wizard (delayedrun's flag), Debian's ssh and avahi scripts not executable" \
            on root 'test -f /var/local/delayedrun_firstboot_flag && test ! -x /etc/init.d/ssh && test ! -x /etc/init.d/avahi-daemon && test -x /etc/init.d/rc.firewall-backshot1'
        check "sfdisk, lsblk, findmnt and blkid are util-linux's" \
            on root 'for t in sfdisk lsblk findmnt blkid; do $t --version 2>&1 | grep -q util-linux || exit 1; done'
        check "openssh-server, avahi-daemon and fdisk are installed and held" \
            on root 'for p in openssh-server avahi-daemon fdisk; do dpkg-query -W -f "\${db:Status-Abbrev}" $p | grep -q "^hi" || exit 1; done'
        check "the save folder holds the start script, the host key and the hostname" \
            on root ". /etc/rc.d/PUPSTATE; s=\$(ls -d /initrd/mnt/dev_save$PSUB/dpupt64wsave 2>/dev/null || ls -d /mnt/home$PSUB/dpupt64wsave); test -d \"\$s\" &&
                     test -x \"\$s/upper/etc/init.d/rc.firewall-backshot1\" && test -s \"\$s/upper/etc/ssh/ssh_host_ed25519_key\" && grep -qx $HOST \"\$s/upper/etc/hostname\""
        on root 'date -u +%s >/root/bko-persist && sync' || true
        vm_off root 'poweroff'
    else
        echo "  FAIL  the installed disk never answered on SSH (screen-puppy-*.png)"
        fails+=(puppy-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)); then
    echo "== puppy-drive: the disk and $BIG, from NVRAM: the save layer kept; BackShot1's scripts staged"
    t0=$SECONDS
    vm puppy-drive drive
    shots puppy-drive 15 30 60
    if wait_ssh root 600; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on"
        booted puppy-drive
        bootcur puppy-drive 'EFI.Puppy.bootx64.efi'
        check "the marker written before poweroff is still in /root" on root 'test -s /root/bko-persist'
        check "the drive mounts (Puppy's kernel reads XFS)" on root "$MOUNT_BIG && mkdir -p $BS1/bin $BS1/runs"
        printf 'SOURCE_HOST=%s\nINTERNAL_SERIAL=%s\nBACKUP_LABEL=%s\n' "$HOST" "$SERIAL" "$BIG" >"$W/bs1.conf"
        names=()
        for x in $BS1_SCRIPTS; do names+=("$HERE/backshot1/bs1-$x"); done
        check "BackShot1's scripts staged on the drive" timeout --foreground 600 scp "${SCP_OPTS[@]}" "${names[@]}" "$HERE/../ostree_paths.py" "$W/bs1.conf" "root@127.0.0.1:$BS1/"
        check "Puppy's python3 runs (bs1-manifest needs it)" on root "python3 -c 'import sys; print(sys.version_info[:2])'"
        check "each staged script parses in Puppy's bash, sh or python3" on root "cd $BS1 && $PARSE_BS1"
        on root "umount $B" || true
        vm_off root 'poweroff'
    else
        echo "  FAIL  the disk never answered on SSH again (screen-puppy-drive-*.png)"
        fails+=(puppy-drive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)); then
    echo "== puppy-fallback: the disk alone, an empty variable store: \\EFI\\BOOT\\BOOTX64.EFI"
    cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars-fallback.fd"
    t0=$SECONDS
    vm puppy-fallback "" "$W/vars-fallback.fd"
    shots puppy-fallback 15 30 60
    if wait_ssh root 600; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, from the removable path"
        booted puppy-fallback
        check "no \"Puppy Linux\" NVRAM entry: the firmware's own for the disk booted it" sh -c "! grep -q 'Puppy Linux' '$W/puppy-fallback-facts.txt'"
        check "the marker is still in /root" on root 'test -s /root/bko-persist'
        vm_off root 'poweroff'
    else
        echo "  FAIL  the disk never answered on SSH from the removable path (screen-puppy-fallback-*.png)"
        fails+=(puppy-fallback-boot)
    fi
    vm_kill
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
