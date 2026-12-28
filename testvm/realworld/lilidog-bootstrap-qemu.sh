#!/usr/bin/env bash
# Rehearse lilidog-bootstrap.sh end to end in QEMU: the rescue system, booted
# from a stick made as the A100's is (a rescue image, and an ext4 partition 4
# holding the ISO and the keys), kexecs Lilidog 26.12.08's own installer, which
# installs over an older system on an NVMe disk; then that disk boots alone,
# from NVRAM, its passphrase typed; then BackShot1's bs1-adopt, and a boot that
# the stick's key opens.  On a KVM host, as an ordinary user, through QEMU's
# user network, which must reach Debian's mirror:
#
#   lilidog-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO Lilidog-Trixie-26.12.08-amd64.hybrid.iso (its sha256 is checked
# by lilidog-bootstrap.sh).  WORK_DIR gets the keys (a fresh disk-passphrase: 24
# lower-case letters and digits, which QEMU's sendkey names as themselves, no
# final newline), OVMF's variables, logs and screendumps.  DISK_DIR=DIR
# (default WORK_DIR) gets the disks: the NVMe one (64 GiB sparse, serial
# BKOLILITEST, about 7 GiB written) and the stick (USB, serial BKOSTICK, about
# 4 GiB).  The firmware is OVMF's Secure Boot build with an empty store, so
# Secure Boot is off but supported, as on the A100.  MEM=MIB is the machine's
# RAM (default 6144; the A100 has 15 GiB).  The boots:
#
#   rescue   the stick (booted), a second network card, found first, with a link
#            but nothing behind it (netcfg's "auto" would take it), and the
#            disk, which gets an older system first:
#            an ESP, a plain LVM volume group with the name the installer will
#            want (lilitest-vg), a LUKS volume, and an NVRAM entry.  A wrong
#            serial and the stick's own refused; LILIDOG_NO_EXEC=1 (the disk
#            unchanged); then the real run and the installer, its syslog on the
#            serial port (LILIDOG_LOG_TTY=ttyS0: console-rescue.log), until it
#            restarts (QEMU -no-reboot: QEMU exits).  Then the stick, read from
#            its file: RESULT, no other file changed, partitions 1 to 3 and the
#            partition table as before
#   lilidog  the disk alone, the passphrase typed on the keyboard until root's
#            SSH answers with the fixed host key; then the checks
#   adopt    the disk and the stick, typed again: bs1-adopt
#   unlock   the disk and the stick, nothing typed
#
# FAIL_TEST=link (the cable out right after the kexec: d-i waits at a dialog,
# and watch.sh gives up after 15 minutes) or FAIL_TEST=mirror (out once the disk
# is being partitioned: the mirror can't be reached) instead: the installer
# must leave RESULT FAILED and the reason on the stick and restart into it.
# FAIL_TEST=power (QEMU killed once late.sh is done, with Lilidog first in
# BootOrder): no RESULT, and the next boot is still the stick's.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: lilidog-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
[[ ${FAIL_TEST:-} =~ ^(mirror|link|power)?$ ]] || { echo "FAIL_TEST is mirror, link or power" >&2; exit 2; }
PORT=${4:-2995}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOLILITEST HOST=lilitest STICK_SERIAL=BKOSTICK LABEL=bs1-lilitest
MAC=52:54:00:12:34:56 MAC2=52:54:00:12:34:57
MEM=${MEM:-6144}
P4_MIB=6000                     # the stick's partition 4
INSTALL_TIMEOUT=${INSTALL_TIMEOUT:-5400}
B=/mnt/bs1-backup               # where the rescue has the stick's partition 4, as backshot1's $DRIVE
BS1=$B/backshot1
P=$BS1/bootstrap/lilidog        # as backshot1 bootstrap puts it
KD=$BS1/keys
# (bs1-adopt's, as backshot1 stage puts them there.)
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi hold xcheck zimaos"
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "lilidog-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }

mkdir -p "$W"
W=$(cd "$W" && pwd)
D=${DISK_DIR:-$W}
mkdir -p "$D"
D=$(cd "$D" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
for t in qemu-system-x86_64 qemu-img sgdisk mkfs.ext4 debugfs e2fsck ssh-keygen openssl python3; do command -v $t >/dev/null || die "no $t"; done
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C lilidog-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@lilidog-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'lilidog-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
PASS=$K/disk-passphrase
(umask 077; openssl rand -base64 64 | tr -dc 'a-z0-9' | head -c 24 >"$PASS")
[[ $(wc -c <"$PASS") -eq 24 ]] || die "a short passphrase came out of openssl; run again"

# The stick: the rescue image (its key added), GPT's backup header moved to the
# new end, partition 4 after the image's own, the image's hybrid MBR put back.
STICK=$D/stick.raw INTERNAL=$D/internal.qcow2
rm -f "$STICK" "$INTERNAL" "$D/p4.img"
cp --sparse=always "$IMG" "$STICK"
"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}" --host-key "$K/ssh_host_ed25519_key" "$STICK" "$K/id_ed25519.pub" >/dev/null
P4_START_MIB=$(($(stat -c %s "$IMG") / 1048576 + 8))
P4_OFFSET=$((P4_START_MIB * 1048576))
truncate -s $((P4_START_MIB + P4_MIB + 8))M "$STICK"
dd if="$STICK" of="$W/sector0" bs=512 count=1 status=none
sgdisk -e -a 2048 -n "4:$((P4_START_MIB * 2048)):+${P4_MIB}M" -t 4:8300 -c 4:bko-backups "$STICK" >/dev/null
dd if="$W/sector0" of="$STICK" bs=512 count=1 conv=notrunc status=none
truncate -s ${P4_MIB}M "$D/p4.img"
mkfs.ext4 -q -L "$LABEL" "$D/p4.img"
dd if="$D/p4.img" of="$STICK" bs=1M seek="$P4_START_MIB" conv=notrunc,sparse status=none
rm -f "$D/p4.img"
qemu-img create -q -f qcow2 "$INTERNAL" 64G
cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"
# stick_sum: the stick but for partition 4: the partition table and 1 to 3.
stick_sum() { { head -c "$P4_OFFSET" "$STICK"; tail -c 1048576 "$STICK"; } | sha256sum | cut -d' ' -f1; }

SSH_ID=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
        -o HostKeyAlias=lilidog-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes)
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${SSH_ID[@]}" -p "$PORT" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the rescue at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
vm() {      # vm NAME [rescue|stick]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "nvme,drive=internal,serial=$SERIAL")
    local stick=(-drive "if=none,id=stick,format=raw,file=$STICK" -device) net=user,id=n
    case ${2:-} in
    rescue) d+=("${stick[@]}" "usb-storage,bus=usb.0,drive=stick,serial=$STICK_SERIAL,removable=on,bootindex=1" -no-reboot
        -netdev "hubport,id=dead,hubid=1" -device "e1000e,netdev=dead,mac=$MAC2,addr=0x10") ;;
    stick) d+=("${stick[@]}" "usb-storage,bus=usb.0,drive=stick,serial=$STICK_SERIAL,removable=on") ;;
    esac
    rm -f "$W/monitor-$1.sock" "$W/qmp-$1.sock"
    # shellcheck disable=SC2054  # QEMU's own commas
    # (-nodefaults: no CD drive, as on the testbed.)
    qemu-system-x86_64 -nodefaults -vga std -enable-kvm -cpu host -smp 4 -m "$MEM" -display none \
        -monitor "unix:$W/monitor-$1.sock,server,nowait" -qmp "unix:$W/qmp-$1.sock,server,nowait" \
        -machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on \
        -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd" \
        -drive "if=pflash,format=raw,unit=1,file=$W/vars.fd" \
        -device qemu-xhci,id=usb -device virtio-rng-pci "${d[@]}" \
        -netdev "$net,hostfwd=tcp:127.0.0.1:$PORT-:22" -device "e1000e,netdev=n,mac=$MAC,addr=0x11" \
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
vm_kill() {     # this QEMU surely gone (TERM, then KILL) and reaped
    [[ -n $qemu_pid ]] || return 0
    if kill -0 "$qemu_pid" 2>/dev/null; then
        kill "$qemu_pid" 2>/dev/null || true
        for _ in $(seq 10); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
        kill -9 "$qemu_pid" 2>/dev/null || true
    fi
    wait "$qemu_pid" 2>/dev/null || true
    qemu_pid=
}
# typer NAME DELAY...: the passphrase and Enter typed after each DELAY s (the
# initramfs asks on the screen); typer_stop ends it.
typer_pid=
typer() {
    python3 "$HERE/../omarchy/type-luks-passphrase.py" "$W/monitor-$1.sock" "$PASS" "${@:2}" >"$W/typer-$1.log" 2>&1 &
    typer_pid=$!
}
typer_stop() { [[ -z $typer_pid ]] || kill "$typer_pid" 2>/dev/null || true; typer_pid=; }
# shot NAME TAG: the screen as WORK_DIR/screen-NAME-TAG.png, through QMP.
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
cmd("screendump", filename=sys.argv[2], format="png")
PY
}
trap 'typer_stop; vm_kill' EXIT
# no_leak DIR...: the passphrase (on ssh's stdin, never a command line) in
# no file under the installed system's DIRs.
no_leak() {
    local out
    out=$(on root "grep -rlaF -f /dev/stdin $* 2>/dev/null" <"$PASS" || true)
    [[ -z $out ]] || echo "        in: $out"
    [[ -z $out ]]
}
# p4_get PATH FILE: PATH of the stick's partition 4, read from the stick's file.
p4_get() { rm -f "$2"; debugfs -R "dump $1 $2" "$STICK?offset=$P4_OFFSET" >/dev/null 2>&1; [[ -e $2 ]]; }
P4_SUMS="cd $B && find . -path ./lost+found -prune -o -type f -print | sort | xargs -d '\\n' sha256sum"

echo "== rescue: the stick (booted) and a disk with an older system (this script's pid: $$)"
vm rescue rescue
wait_ssh backotter 400 || die "the rescue never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue system"
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$LABEL $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the stick's partition 4 on the rescue"
t0=$SECONDS
put "$HERE/lilidog-bootstrap.sh" "$P/lilidog-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
on backotter "sudo -n bash -s" >"$W/older.log" 2>&1 <<SH || die "the older system couldn't be put on the disk (older.log)"
set -euo pipefail
d=\$(lsblk -dnrpo NAME,SERIAL | awk '\$2 == "$SERIAL" { print \$1 }')
sgdisk -n 1:0:+300M -t 1:EF00 -n 2:0:+20G -t 2:8E00 -n 3:0:+10G -t 3:8309 \$d
udevadm settle
mkfs.vfat -F 32 \${d}p1
pvcreate -ff -y \${d}p2; vgcreate $HOST-vg \${d}p2; lvcreate -y -n root -L 10G $HOST-vg; lvcreate -y -n swap_1 -L 1G $HOST-vg
mkfs.ext4 -q /dev/$HOST-vg/root; mkswap /dev/$HOST-vg/swap_1
mkdir -p /run/older; mount /dev/$HOST-vg/root /run/older; mkdir -p /run/older/etc /run/older/boot; echo 'NAME=Older' >/run/older/etc/os-release
umount /run/older; vgchange -an $HOST-vg
head -c 32 /dev/urandom | cryptsetup luksFormat -q --pbkdf pbkdf2 --key-file - \${d}p3
od -An -tx1 /sys/firmware/efi/efivars/BootCurrent-8be4df61-93ca-11d2-aa0d-00e098032b8c || true
efibootmgr -c -d \$d -p 1 -L Older -l '\\EFI\\older\\grubx64.efi'
sync
SH
head_sum="sudo -n sh -c 'd=\$(lsblk -dnrpo NAME,SERIAL | grep \" $SERIAL\$\" | cut -d\" \" -f1); test -n \"\$d\" && head -c 400M \$d | sha256sum'"
before=$(on backotter "$head_sum")
ENVS="cd / && LILIDOG_LOG_TTY=ttyS0"
ARGS="$P/$(basename "$ISO") $KD $HOST"
set +e
out=$(on backotter "sudo -n bash -c '$ENVS bash $P/lilidog-bootstrap.sh NOSUCHSERIAL $ARGS'" 2>&1)
check "a serial no disk has is refused: $(tail -n 1 <<<"$out")" grep -q 'not exactly one disk has serial NOSUCHSERIAL' <<<"$out"
out=$(on backotter "sudo -n bash -c '$ENVS bash $P/lilidog-bootstrap.sh $STICK_SERIAL $ARGS'" 2>&1)
check "the stick's own serial is refused: $(tail -n 1 <<<"$out")" grep -q 'is a USB disk' <<<"$out"
ON_TIMEOUT=1800 on backotter "sudo -n bash -c '$ENVS LILIDOG_NO_EXEC=1 bash $P/lilidog-bootstrap.sh $SERIAL $ARGS'" >"$W/bootstrap-dry.log" 2>&1
set -e
check "LILIDOG_NO_EXEC=1 loads the installer and unloads it" grep -qx BKO-LILIDOG-KEXEC-DRY "$W/bootstrap-dry.log"
check "the disk is unchanged after it, nothing loaded, /run/bko-lilidog gone" \
    on backotter "! test -e /run/bko-lilidog && test \"\$(cat /sys/kernel/kexec_loaded)\" = 0 && test '$before' = \"\$($head_sum)\""
((${#fails[@]} == 0)) || { tail -n 5 "$W/bootstrap-dry.log"; echo "FAILED: ${fails[*]}"; exit 1; }
on backotter "sudo -n sh -c \"$P4_SUMS\"" >"$W/p4-before.txt"
on backotter 'sync'
sum=$(stick_sum)

t0=$SECONDS
set +e
ON_TIMEOUT=1800 on backotter "sudo -n bash -c '$ENVS bash $P/lilidog-bootstrap.sh $SERIAL $ARGS'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  lilidog-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
check "lilidog-bootstrap.sh hands over to the installer" grep -qx BKO-LILIDOG-KEXEC "$W/bootstrap.log"
if [[ ${FAIL_TEST:-} == power ]]; then
    until grep -q 'bko-lilidog: late.sh is done' "$W/console-rescue.log" || ! kill -0 "$qemu_pid" 2>/dev/null; do sleep 0.5; done
    check "late.sh was done, the installer still running, when the power went" kill -0 "$qemu_pid"
    kill -9 "$qemu_pid" 2>/dev/null || true
elif [[ -n ${FAIL_TEST:-} ]]; then
    sleep 5
    if [[ $FAIL_TEST == mirror ]]; then
        until grep -q 'bko-lilidog: the disk is' "$W/console-rescue.log" || ! kill -0 "$qemu_pid" 2>/dev/null; do sleep 2; done
    fi
    python3 -c 'import socket, sys, time
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); time.sleep(1); s.sendall(b"set_link n off\n"); time.sleep(1)' "$W/monitor-rescue.sock"
fi
echo "  the installer: up to $INSTALL_TIMEOUT s until it restarts (console-rescue.log)"
t0=$SECONDS next=$((SECONDS + 60)) done=no
while ((SECONDS - t0 < INSTALL_TIMEOUT)); do
    if ! kill -0 "$qemu_pid" 2>/dev/null; then done=yes; break; fi
    if ((SECONDS >= next)); then shot rescue "$((SECONDS - t0))s"; next=$((SECONDS + 60)); fi
    sleep 5
done
[[ $done == yes ]] || { shot rescue timeout; vm_kill; }
qemu_pid=
check "the installer restarted within $INSTALL_TIMEOUT s (took $((SECONDS - t0)) s)" test "$done" = yes
check "the passphrase is in none of the rescue's and the installer's logs" \
    sh -c "! grep -qaF -f '$PASS' '$W/bootstrap-dry.log' '$W/bootstrap.log' '$W/console-rescue.log'"

# The stick, from its file.
out=$(debugfs -R "ls -p ${P#"$B"}" "$STICK?offset=$P4_OFFSET" 2>/dev/null | grep -oE 'install-[0-9]{8}-[0-9]{6}' | sort -u || true)
echo "  the stick's install directory: ${out:-none}"
for f in RESULT reason syslog partman partitions not-copied; do p4_get "${P#"$B"}/$out/$f" "$W/stick-$f" || true; done
want=BKO-LILIDOG-INSTALL-OK
case ${FAIL_TEST:-} in link | mirror) want=FAILED ;; power) want= ;; esac
check "RESULT on the stick is ${want:-not there} ($(cat "$W/stick-reason" 2>/dev/null))" test "$(cat "$W/stick-RESULT" 2>/dev/null)" = "$want"
check "the passphrase is in none of the stick's logs" sh -c "! grep -qaF -f '$PASS' '$W'/stick-*"
check "the stick's partition table and partitions 1 to 3 are as before" test "$(stick_sum)" = "$sum"
check "BootNext was the stick's from the start" grep -qE 'bko-lilidog: BootNext is the stick.s Boot[0-9a-f]{4}' "$W/console-rescue.log"
if [[ ${FAIL_TEST:-} != link ]]; then
    check "the first network card had a link and nothing behind it; the installer took the rescue's ($MAC)" \
        sh -c "grep -q 'found link on interface enp0s16, making it the default' '$W/console-rescue.log' && grep -q 'Found interface enp0s17 with link-layer address $MAC' '$W/console-rescue.log' &&
               grep -q 'Want link on enp0s17' '$W/console-rescue.log' && ! grep -q 'Want link on enp0s16' '$W/console-rescue.log'"
fi
if [[ -z ${FAIL_TEST:-} ]]; then
    check "BootNext was deleted after RESULT" grep -q 'bko-lilidog: BootNext is deleted' "$W/console-rescue.log"
else
    # The stick isn't first in BootOrder here (no bootindex): only BootNext
    # starts it.  After "power" the disk would start by itself.
    vm back stick
    check "the next boot is the stick's (BootNext)" wait_ssh backotter 300
    on backotter 'sudo -n efibootmgr -v' >"$W/back-efi.txt" 2>&1 || true
    if [[ $FAIL_TEST == power ]]; then
        check "Lilidog's entry was first in BootOrder, and wasn't the one booted" \
            sh -c "c=\$(sed -n 's/^BootCurrent: //p' '$W/back-efi.txt'); o=\$(sed -n 's/^BootOrder: \([^,]*\).*/\1/p' '$W/back-efi.txt')
                   test -n \"\$c\" && test \"\$c\" != \"\$o\" && grep \"^Boot\$o\" '$W/back-efi.txt' | grep -qi 'EFI.lilidog.grubx64.efi'"
    fi
    vm_off backotter 'sudo -n systemctl poweroff'
    if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
    echo PASS
    exit 0
fi

# booted NAME: a boot's own checks.
booted() {
    ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/$1-state.txt" 2>&1 || true
    on root 'systemctl --failed --no-legend --plain' >"$W/$1-failed.txt" 2>&1 || true
    check "the boot finished: $(cat "$W/$1-state.txt")" grep -qxE 'running|degraded' "$W/$1-state.txt"
    check "no unit failed: $(tr '\n' ' ' <"$W/$1-failed.txt")" test ! -s "$W/$1-failed.txt"
}

if ((${#fails[@]} == 0)); then
    echo "== lilidog: the disk alone, from NVRAM, the passphrase typed"
    t0=$SECONDS
    vm lilidog
    typer lilidog 25 40 55 75 100 130 160 200 240
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        booted lilidog
        on root 'cat /etc/os-release /proc/cmdline; hostname; efibootmgr -v; findmnt -R /; lsblk -o NAME,SIZE,TYPE,FSTYPE,FSVER,LABEL,PARTLABEL,MOUNTPOINTS
                 cat /etc/fstab /etc/crypttab /etc/hosts /etc/apt/sources.list /etc/network/interfaces; swapon --show; vgs; lvs; find /boot/efi -type f | sort
                 grep "^[^#]" /etc/default/grub; grep -E "^\s*(menuentry|submenu|linux) " /boot/grub/grub.cfg; grep -v "^#" /etc/initramfs-tools/modules
                 ip -br address; id tester; passwd -S root; passwd -S tester; ls -la /root /var/log/installer; timedatectl | head -n 5
                 dpkg-query -W "linux-image*" "grub*" "shim*" "openssh-server" avahi-daemon "live-*"' >"$W/lilidog-facts.txt" 2>&1 || true
        F=$W/lilidog-facts.txt
        check "os-release: Lilidog 13" sh -c "grep -qxE 'ID=\"?Lilidog\"?' '$F' && grep -qxE 'VERSION_ID=\"?13\"?' '$F'"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "the layout: p1 vfat /boot/efi, p2 ext4 /boot, p3 LUKS2, VG $HOST-vg with root (ext4, /) and swap_1 in use" \
            on root "v=$HOST-vg; "'p=/dev/nvme0n1p; test "$(findmnt -no SOURCE,FSTYPE /boot/efi | tr -s " ")" = "${p}1 vfat" &&
                     test "$(findmnt -no SOURCE,FSTYPE /boot | tr -s " ")" = "${p}2 ext4" && test "$(lsblk -nro NAME /dev/nvme0n1 | grep -cE "^nvme0n1p[0-9]+$")" = 3 &&
                     cryptsetup luksDump ${p}3 | grep -qE "^Version:[[:space:]]+2$" && test "$(lsblk -nro TYPE ${p}3 | head -n 2 | xargs)" = "part crypt" &&
                     test "$(lvs --noheadings -o vg_name,lv_name | tr -s " " | sort | xargs)" = "$v root $v swap_1" && test "$(findmnt -no FSTYPE /)" = ext4 &&
                     test "$(readlink -f "$(findmnt -no SOURCE /)")" = "$(readlink -f /dev/$v/root)" &&
                     test "$(readlink -f "$(swapon --show=NAME --noheadings)")" = "$(readlink -f /dev/$v/swap_1)"'
        check "crypttab: one line, nvme0n1p3_crypt by UUID, no key file" \
            on root 'test "$(grep -v "^#" /etc/crypttab | awk "NF { print \$1, \$2, \$3 }")" = "nvme0n1p3_crypt UUID=$(cryptsetup luksUUID /dev/nvme0n1p3) none"'
        check "fstab has four lines, none for the stick or a CD" \
            on root '! grep -v "^#" /etc/fstab | grep -E "/dev/sd|/dev/loop|cdrom|/media" && test "$(grep -cE "^[^#]" /etc/fstab)" = 4'
        check "grub.cfg starts this system alone" sh -c "grep -E '^[[:space:]]*(menuentry|submenu) ' '$F' >'$W/menu.txt'; ! grep -vE \"'(Advanced options for )?Lilidog GNU/Linux|'UEFI Firmware Settings'\" '$W/menu.txt' && ! grep -q osprober '$W/menu.txt' && test -s '$W/menu.txt'"
        check "the command line ends in \"quiet\", nothing of the installer's or the rehearsal's" \
            on root 'grep -qE "^BOOT_IMAGE=[^ ]+ root=/dev/mapper/[^ ]+ ro +quiet *$" /proc/cmdline'
        check "the ESP: EFI/lilidog/grubx64.efi and EFI/BOOT/BOOTX64.EFI, nothing older" \
            on root 'test "$(cd /boot/efi && find . -type f -iname "*.efi" | sort | xargs)" = "./EFI/BOOT/BOOTX64.EFI ./EFI/lilidog/grubx64.efi"'
        check "the firmware booted the first entry of BootOrder, \\EFI\\lilidog\\grubx64.efi" \
            on root 'c=$(efibootmgr | sed -n "s/^BootCurrent: //p"); test -n "$c" && efibootmgr | grep -qE "^BootOrder: $c(,|$)" && efibootmgr -v | grep "^Boot$c" | grep -qi "EFI.lilidog.grubx64.efi"'
        check "sshd (root by key only) and avahi-daemon run and are enabled" \
            on root 'systemctl is-active -q ssh.service avahi-daemon.service && systemctl is-enabled -q ssh.service avahi-daemon.service &&
                     sshd -T | grep -qixE "permitrootlogin (prohibit-password|without-password)"'
        check "root is locked; tester in sudo, with the password in /root/tester-password (600)" \
            on root 'passwd -S root | grep -q "^root L" && id -nG tester | tr " " "\n" | grep -qx sudo && passwd -S tester | grep -q "^tester P" && test "$(stat -c %a /root/tester-password)" = 600 &&
                     python3 -W ignore -c "
import ctypes, ctypes.util
c = ctypes.CDLL(ctypes.util.find_library(\"crypt\") or \"libcrypt.so.1\"); c.crypt.restype = ctypes.c_char_p
h = [l.split(\":\")[1] for l in open(\"/etc/shadow\") if l.startswith(\"tester:\")][0].encode()
raise SystemExit(c.crypt(open(\"/root/tester-password\", \"rb\").read().strip(), h) != h)"'
        check "apt has Debian's mirrors and no enabled CD" on root 'grep -q "^deb http://deb.debian.org/debian trixie main" /etc/apt/sources.list && ! grep -rq "^deb cdrom" /etc/apt/'
        check "nothing of the installer's scripts is left" on root '! test -e /bko && ! ls -d /target /root/bko* 2>/dev/null'
        check "the passphrase is in no file of the root and boot file systems" no_leak --exclude-dir=proc --exclude-dir=sys --exclude-dir=dev --exclude-dir=run /
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        shot lilidog noanswer
        check "the installed disk answers on SSH (screen-lilidog-noanswer.png)" false
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)); then
    echo "== adopt: the disk and the stick, the passphrase typed; bs1-adopt"
    t0=$SECONDS
    vm adopt stick
    typer adopt 25 40 55 75 100 130 160 200 240
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH $((SECONDS - t0)) s after power-on"
        check "the stick mounts on the installed system" on root "mkdir -p $B && mount -t ext4 LABEL=$LABEL $B && mkdir -p $BS1/bin $BS1/runs"
        on root "sh -c \"$P4_SUMS\"" >"$W/p4-after.txt" || true
        check "partition 4's files are as before, but for the new install-* directory" \
            sh -c "grep -v '/install-[0-9]*-[0-9]*/' '$W/p4-after.txt' | cmp -s - '$W/p4-before.txt'"
        printf 'SOURCE_HOST=%s\nINTERNAL_SERIAL=%s\nBACKUP_LABEL=%s\nBACKUP_FSTYPE=ext4\n' "$HOST" "$SERIAL" "$LABEL" >"$W/bs1.conf"
        names=()
        for x in $BS1_SCRIPTS; do names+=("$HERE/backshot1/bs1-$x"); done
        check "BackShot1's scripts staged on it" timeout --foreground 600 scp "${SSH_ID[@]}" -P "$PORT" "${names[@]}" "$HERE/../ostree_paths.py" "$W/bs1.conf" "root@127.0.0.1:$BS1/"
        set +e
        on root "chmod 755 $BS1/bs1-*; sh $BS1/bs1-adopt" >"$W/adopt.log" 2>&1
        rc=$?
        set -e
        grep -E '^luks: |^bs1-adopt: ' "$W/adopt.log" | tail -n 8 || true
        check "bs1-adopt passes (exit $rc; adopt.log)" test "$rc" = 0
        check "the passphrase isn't in its log" sh -c "! grep -qaF -f '$PASS' '$W/adopt.log'"
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        shot adopt noanswer
        check "the system answers with the stick in (screen-adopt-noanswer.png)" false
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)); then
    echo "== unlock: the disk and the stick, nothing typed"
    t0=$SECONDS
    vm unlock stick
    if wait_ssh root 300; then
        echo "  ok    root's SSH $((SECONDS - t0)) s after power-on: the stick's key opened the disk"
        booted unlock
        vm_off root 'systemctl poweroff'
    else
        shot unlock noanswer
        check "the stick's key opens the disk (screen-unlock-noanswer.png)" false
    fi
    vm_kill
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
