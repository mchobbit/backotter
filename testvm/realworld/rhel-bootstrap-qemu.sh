#!/usr/bin/env bash
# Rehearse rhel-bootstrap.sh end to end in QEMU: the rescue system stages the
# DVD's installer on a blank NVMe disk, from the ISO on a fake mybig512; the
# firmware boots it once (BootNext) and Anaconda installs Red Hat Enterprise
# Linux 10.3 by kickstart (its automatic layout with "Encrypt my data",
# offline from the DVD) and reboots; that disk then boots shim by the NVRAM
# entry Anaconda made, its passphrase typed on the keyboard; then BackShot1's
# bs1-adopt, whose family S (bs1-luks: dracut with systemd, crypttab's key
# field on the drive) makes it unlock from that drive.  On a KVM host
# (no network needed: the install is offline):
#
#   rhel-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO rhel-10.3-x86_64-dvd.iso (its sha256 is checked by
# rhel-bootstrap.sh).  Everything is written in WORK_DIR: a 128 GiB NVMe disk
# (serial BKORHELTEST, sparse: Anaconda's layout wants 50 GiB free for
# /home), a fake mybig512 (serial BKOMYBIG512, 32 GiB sparse: the rescue
# image, a fresh key added by stick/add-ssh-key.sh, as partitions 1-3 and an
# XFS partition 4 labelled mybig512 at 16 GiB, as the Thinkpad's drive is
# since 2026-12-06 and as alma-bootstrap-qemu.sh makes it, so its disk reads
# as ISO 9660 as a whole and the bootstrap's udev rule is needed), OVMF's
# variables, keys, console logs, Anaconda's log (its virtio port) and
# screendumps.  The rescue boots from that drive, as on the Thinkpad.  The
# drive is staged over SSH as mybig512 is: the ISO and the script in
# backshot1/rhel/, the keys in backshot1/keys/ with a fresh disk-passphrase
# (24 lower-case letters and digits, which QEMU's sendkey names as
# themselves; no final newline, as BackShot1 keeps it).  The
# firmware is OVMF's Secure Boot build with an empty store, so Secure Boot is
# off but supported, as on the Thinkpad.  8 GiB of RAM, as the Thinkpad has.
# QEMU runs with -no-reboot: a reboot ends it, and the next boot is started
# with the next boot's disks.  Five boots:
#
#   rescue     the drive (booted) and the blank disk: the drive's serial
#              and a serial no disk has refused (the disk still blank); then
#              rhel-bootstrap.sh (BKO-RHEL-STAGE-OK, the udev rule for the
#              drive's hybrid disk); then nothing of the disk or
#              /run/bko-rhel still mounted, in any process's mount
#              namespace, no loop device left on the ISO, BootNext the
#              BKO-RHEL-INSTALL entry on the disk's partition 1 and not in
#              BootOrder, the drive unmounts; then `systemctl reboot`
#   anaconda   the disk and the drive, nothing typed: the firmware's
#              BootNext, the DVD's shim and GRUB, Anaconda, the kickstart;
#              its reboot ends QEMU (screendumps every 5 min, Anaconda's
#              log in anaconda.log through its virtio port)
#   rhel       the disk and the drive, from NVRAM, the passphrase typed blind
#              (omarchy/type-luks-passphrase.py: systemd-cryptsetup asks
#              behind Plymouth) until root's SSH answers with the fixed host
#              key; then /root/bko-rhel-install.log ends BKO-RHEL-INSTALL-OK,
#              the boot finished with no failed unit, the firmware booted
#              \EFI\redhat\shimx64.efi, no BKO-RHEL-INSTALL entry left, and
#              the layout: GPT, the ESP vfat at /boot/efi, /boot XFS, a LUKS2
#              partition holding LVM with / and /home XFS and swap in use;
#              crypttab's one line luks-<UUID> UUID=<UUID> none; BLS entries
#              with rd.luks.uuid; SELinux enforcing; graphical.target; sshd
#              and avahi enabled, firewalld letting ssh and mdns in; the user
#              tester (wheel), its password in /root/tester-password (600)
#              and in no file of /etc, /boot or /var/log; no SELinux denial
#              this boot (ausearch); the passphrase in no file of /etc,
#              /root (anaconda-ks.cfg too), /boot or /var/log.
#              Then BackShot1's scripts staged on the drive as `backshot1
#              stage` does (bs1.conf: rheltest, BKORHELTEST, mybig512);
#              bs1-adopt (sshd -T lets root in by key; the record family S,
#              dracut, luks-<UUID>:<UUID>:S, the key on mybig512's XFS;
#              crypttab's line the drive's key and keyfile-timeout=30s; the
#              remade initramfs has that crypttab); bs1-adopt again (nothing
#              changed or remade); the passphrase in neither log
#   rhel-drive    the disk and the drive, nothing typed: it answers, and
#                 bs1-verify --unlock says UNLOCK=drive
#   rhel-nodrive  the disk alone: the passphrase typed after
#                 keyfile-timeout's 30 s, bs1-verify --unlock (from a copy
#                 in /run) says it was typed; the passphrase in no file of
#                 /etc, /root, /var/log or /boot
#
# The drive and nodrive boots check again that the boot finished with no
# failed unit, / on LVM on /dev/mapper/luks-<UUID>, and the firmware booted
# \EFI\redhat\shimx64.efi.  Keys typed after the volume opened land in GDM's
# password field (a failed login, logged without the text).
#
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR instead: a
# cool disk, as cmp-run.sh's "!" does (the drive stays in WORK_DIR).  ADD_SSH_KEY=FILE is
# stick/add-ssh-key.sh, where it isn't ../../stick's.  INSTALL_TIMEOUT (s,
# default 5400) bounds the anaconda boot.  PORT (default 2998) must be free
# at each boot.  WORK_DIR is made mode 700 (the fake drive holds the keys);
# a pass deletes the two disk images.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
umask 077     # the fake drive holds the keys and the passphrase
IMG=${1:?usage: rhel-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-2998}                  # alma, mocaccino and mageia use 2993; vm() checks it is free
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKORHELTEST HOST=rheltest
TDEV=nvme0n1 SIZE=128G           # the target disk
INSTALL_TIMEOUT=${INSTALL_TIMEOUT:-5400}
BIG=mybig512 BIG_SERIAL=BKOMYBIG512 BIG_GIB=16   # bs1.conf's BACKUP_LABEL, as the Thinkpad's (thinkpad.conf)
B=/mnt/bs1-backup               # where the rescue has it, as backshot1's $DRIVE
P=$B/backshot1/rhel
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "rhel-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi"
# The record's fields as the rehearsal prints them (REC_FIELDS, run on the
# guest after sourcing /etc/backshot1/luks-unlock), and what bs1-adopt must
# have written for UUID (want_record): family S, dracut, the key on the
# drive's XFS.
REC_FIELDS='echo "family=$family generator=$generator volumes=$volumes label=$label path=$path fstype=$fstype"'
want_record() { echo "family=S generator=dracut volumes=luks-$1:$1:S label=$BIG path=/backshot1/keys/disk-passphrase fstype=xfs"; }
# want_crypttab_re UUID: crypttab's line after bs1-adopt, as an extended
# regex: Anaconda's "luks-UUID UUID=UUID none OPTIONS" with the drive's key
# in the key field and keyfile-timeout=30s last of its options,
# tab-separated as bs1-luks's lk_tab_edit writes it.
want_crypttab_re() { printf '^luks-%s\tUUID=%s\t/backshot1/keys/disk-passphrase:LABEL=%s\t([^\t]*,)?keyfile-timeout=30s$' "$1" "$1" "$BIG"; }

mkdir -p "$W"
chmod 700 "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
for t in qemu-system-x86_64 qemu-img sgdisk mkfs.xfs ssh-keygen openssl python3; do command -v $t >/dev/null || die "no $t"; done
K=$W/keys
rm -rf "$K"; mkdir -p -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C rhel-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@rhel-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'rhel-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
PASS=$K/disk-passphrase
(umask 077; openssl rand -base64 64 | tr -dc 'a-z0-9' | head -c 24 >"$PASS")
[[ $(wc -c <"$PASS") -eq 24 ]] || die "a short passphrase came out of openssl; run again"

D=${DISK_DIR:-$W}
mkdir -p "$D"
INTERNAL=$(cd "$D" && pwd)/internal.qcow2
rm -f "$INTERNAL"
qemu-img create -q -f qcow2 "$INTERNAL" "$SIZE"
cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"
# The fake mybig512, as alma-bootstrap-qemu.sh makes it: the rescue image
# (its key added) at the start, then, as docs/design/rescue-disk.md R4 made
# the real one, GPT's backup header moved to the end, partition 4 from 16 GiB
# (bko-backups) and new GUIDs in one sgdisk call, the image's hybrid MBR put
# back, and an XFS labelled mybig512 in partition 4 (made apart and copied
# in: mkfs.xfs has no offset).  Room for the 10.91 GB ISO.
BIGRAW=$W/$BIG.raw
rm -f "$BIGRAW" "$W/$BIG.part" "$W/sector0"
cp --sparse=always "$IMG" "$BIGRAW"
"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}" --host-key "$K/ssh_host_ed25519_key" "$BIGRAW" "$K/id_ed25519.pub" >/dev/null
(( $(stat -c %s "$BIGRAW") < BIG_GIB * 1073741824 )) || die "$IMG is bigger than $BIG_GIB GiB"
truncate -s $((BIG_GIB * 2))G "$BIGRAW"
dd if="$BIGRAW" of="$W/sector0" bs=512 count=1 status=none
sgdisk -e -a 2048 -n 4:$((BIG_GIB * 2097152)):0 -t 4:8300 -c 4:bko-backups -G "$BIGRAW" >/dev/null
dd if="$W/sector0" of="$BIGRAW" bs=512 count=1 conv=notrunc status=none
truncate -s $((BIG_GIB * 1024 - 1))M "$W/$BIG.part"
mkfs.xfs -q -L "$BIG" "$W/$BIG.part"
dd if="$W/$BIG.part" of="$BIGRAW" bs=1M seek=$((BIG_GIB * 1024)) conv=notrunc,sparse status=none
rm -f "$W/$BIG.part"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=rhel-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=rhel-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the rescue at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
vm() {      # vm NAME [rescue|anaconda|drive]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "nvme,drive=internal,serial=$SERIAL")
    local big=(-drive "if=none,id=big,format=raw,file=$BIGRAW" -device "usb-storage,bus=usb.0,drive=big,serial=$BIG_SERIAL")
    local more=()
    # Secure Boot's firmware with an empty store (off, but supported, as on
    # the Thinkpad).
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    case ${2:-} in
    # The rescue boots from the drive, as on the Thinkpad.
    rescue) d+=(-drive "if=none,id=big,format=raw,file=$BIGRAW" -device "usb-storage,bus=usb.0,drive=big,serial=$BIG_SERIAL,bootindex=1") ;;
    # Anaconda writes its log to this port when it's there.
    anaconda) d+=("${big[@]}")
              more=(-device virtio-serial-pci -chardev "file,id=alog,path=$W/anaconda.log"
                    -device "virtserialport,chardev=alog,name=org.fedoraproject.anaconda.log.0") ;;
    drive) d+=("${big[@]}") ;;
    esac
    # The monitor, for the keyboard (type-luks-passphrase.py), and QMP, for
    # screendumps.
    rm -f "$W/monitor-$1.sock" "$W/qmp-$1.sock"
    # SO_REUSEADDR: the last boot's TIME_WAIT sockets on the port (its ssh
    # sessions through the forward) are no conflict, as they are none to
    # QEMU's forward; a listening socket (another VM's forward) still is.
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$PORT" 2>/dev/null ||
        die "127.0.0.1:$PORT is taken (another session's VM?): give another PORT"
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none -no-reboot \
        -monitor "unix:$W/monitor-$1.sock,server,nowait" -qmp "unix:$W/qmp-$1.sock,server,nowait" \
        "${fw[@]}" -drive "if=pflash,format=raw,unit=1,file=$W/vars.fd" \
        -device qemu-xhci,id=usb -device virtio-rng-pci "${d[@]}" "${more[@]}" \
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
# wait_exit SECONDS: this QEMU ended by itself within SECONDS (-no-reboot).
wait_exit() {
    local end=$((SECONDS + $1))
    while ((SECONDS < end)); do
        kill -0 "$qemu_pid" 2>/dev/null || { wait "$qemu_pid" 2>/dev/null || true; return 0; }
        sleep 5
    done
    return 1
}
vm_off() {      # vm_off USER CMD: CMD powers it off; then waits, and kills only this QEMU
    ON_TIMEOUT=60 on "$1" "$2" >/dev/null 2>&1 || true
    for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
    vm_kill
}
# mine PID: PID is still a child of this script (not a reused PID): the
# only PIDs it signals.
mine() { [[ -n $1 && $(ps -o ppid= -p "$1" 2>/dev/null | tr -d ' ') == "$$" ]]; }
# vm_kill: this QEMU surely gone (TERM, then KILL) and reaped, its
# screendumps stopped; only then is qemu_pid cleared.
vm_kill() {
    shots_stop
    [[ -n $qemu_pid ]] || return 0
    if mine "$qemu_pid"; then
        kill "$qemu_pid" 2>/dev/null || true
        for _ in $(seq 10); do mine "$qemu_pid" || break; sleep 1; done
        ! mine "$qemu_pid" || kill -9 "$qemu_pid" 2>/dev/null || true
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
typer_stop() { ! mine "$typer_pid" || kill "$typer_pid" 2>/dev/null || true; typer_pid=; }
# shot NAME TAG: the screen as WORK_DIR/screen-NAME-TAG.png, through QMP;
# shots NAME SECONDS...: one after each (in the background).  Plymouth and
# Anaconda's screen say nothing on the serial port.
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
shots_stop() { ! mine "$shots_pid" || kill "$shots_pid" 2>/dev/null || true; shots_pid=; }
# no_leak DIR...: the passphrase (sent on ssh's stdin, never a command
# line) in no file under the installed system's DIRs.
no_leak() {
    local out
    out=$(on root "grep -rlaF -f /dev/stdin $* 2>/dev/null" <"$PASS" || true)
    [[ -z $out ]] || echo "        in: $out"
    [[ -z $out ]]
}
# no_leak_pw DIR...: tester's password (read on the guest) in no file under DIRs.
no_leak_pw() {
    local out
    out=$(on root "test -s /root/tester-password && grep -rlaF -f /root/tester-password $* 2>/dev/null" || true)
    [[ -z $out ]] || echo "        in: $out"
    [[ -z $out ]]
}
trap 'typer_stop; vm_kill' EXIT

echo "== rescue: $BIG (booted) and a blank $SERIAL"
vm rescue rescue
wait_ssh backotter 400 || die "the rescue never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue system"
# The drive staged as mybig512 is (docs/design/rhel.md, "Real run"): the
# script and the ISO in backshot1/rhel/, the keys in backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the rescue"
t0=$SECONDS
put "$HERE/rhel-bootstrap.sh" "$P/rhel-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
check "the drive's disk reads as ISO 9660 as a whole (as mybig512's)" \
    on backotter "test \"\$(sudo -n blkid -p -s TYPE -o value \$(lsblk -dnrpo NAME,SERIAL | awk '\$2 == \"$BIG_SERIAL\" { print \$1 }'))\" = iso9660"
# The serials it must refuse, before anything is written: the drive's own
# (USB), and one no disk has.
for s in "$BIG_SERIAL:is a USB disk" "BKONOSUCHDISK:not exactly one disk has serial"; do
    on backotter "sudo -n bash $P/rhel-bootstrap.sh ${s%%:*} $P/$(basename "$ISO") $KD $HOST" >"$W/refused-${s%%:*}.log" 2>&1 || true
    check "serial ${s%%:*} refused: ${s#*:}" grep -q "${s#*:}" "$W/refused-${s%%:*}.log"
done
check "the disk is still blank" on backotter "test -z \"\$(sudo -n blkid -p /dev/$TDEV)\" && ! sudo -n efibootmgr | grep -q BKO-RHEL-INSTALL"
t0=$SECONDS
set +e
ON_TIMEOUT=3600 on backotter "sudo -n bash -c 'cd / && bash $P/rhel-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  rhel-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
tail -n 3 "$W/bootstrap.log"
check "rhel-bootstrap.sh ran to the end" grep -qx BKO-RHEL-STAGE-OK "$W/bootstrap.log"
check "it gave the installer the udev rule for the drive's hybrid disk ($BIG_SERIAL)" grep -q "a udev rule for serial $BIG_SERIAL" "$W/bootstrap.log"
# The install image's root and "install" (UID 0) have empty passwords and
# its sshd takes them: the installer's sshd stays off, here too.
check "the installer's command line has no inst.sshd" \
    sh -c "grep -q \"^the installer's command line: \" '$W/bootstrap.log' && ! grep \"^the installer's command line: \" '$W/bootstrap.log' | grep -qE '(^| )inst\.sshd(=| |\$)'"
check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV'"
check "nothing of the bootstrap's /run/bko-rhel is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-rhel' && ! test -e /run/bko-rhel"
check "no process's mount namespace still holds it" on backotter "sudo -n sh -c '! grep -qs /run/bko-rhel /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|rhel-10\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
next=$(sed -n 's/^BootNext: //p' "$W/efibootmgr-rescue.txt")
check "BootNext is the BKO-RHEL-INSTALL entry, \\EFI\\BOOT\\BOOTX64.EFI on the disk" \
    sh -c "test -n '$next' && grep -E '^Boot$next' '$W/efibootmgr-rescue.txt' | grep 'BKO-RHEL-INSTALL' | grep -qi 'EFI.BOOT.BOOTX64.EFI'"
check "the BKO-RHEL-INSTALL entry is not in BootOrder" sh -c "! sed -n 's/^BootOrder: //p' '$W/efibootmgr-rescue.txt' | tr , '\\n' | grep -qix '$next'"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
if ((${#fails[@]} == 0)); then
    # -no-reboot: the reboot ends QEMU, BootNext saved in vars.fd.  A
    # shutdown that hangs is cut off: the NVRAM is written already.
    ON_TIMEOUT=60 on backotter 'sudo -n systemctl reboot' >/dev/null 2>&1 || true
    wait_exit 180 || echo "  note  the rescue didn't reboot within 180 s; stopped"
fi
vm_kill

if ((${#fails[@]} == 0)); then
    echo "== anaconda: the disk and $BIG, the firmware's BootNext, the kickstart (at most $INSTALL_TIMEOUT s)"
    t0=$SECONDS
    vm anaconda anaconda
    shots anaconda 30 60 120 $(seq 300 300 "$INSTALL_TIMEOUT")
    if wait_exit "$INSTALL_TIMEOUT"; then
        echo "  ok    Anaconda rebooted (QEMU ended) after $((SECONDS - t0)) s"
    else
        echo "  FAIL  Anaconda didn't finish within $INSTALL_TIMEOUT s (screen-anaconda-*.png, anaconda.log)"
        shot anaconda timeout
        fails+=(anaconda)
    fi
    vm_kill
fi

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/systemd/sleep.conf.d/* /root/.ssh/authorized_keys 2>&1'
LUKS_FILES='sha256sum /etc/crypttab /etc/dracut.conf.d/* /boot/initramfs-*.img /etc/backshot1/luks-unlock /etc/backshot1/orig/* /usr/local/lib/backshot1/* 2>&1'
uuid=
# luks_part: the root's LUKS partition, as the rehearsal reads it on the guest.
LUKS_PART='lsblk -snrpo NAME,TYPE "$(findmnt -no SOURCE /)" | awk '"'"'$2 == "part" { print $1; exit }'"'"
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
    check "Anaconda's crypttab kept for --luks-off" on root "grep -v '^#' /etc/backshot1/orig/%etc%crypttab | grep -qE '^luks-$uuid +UUID=$uuid +none( |\$)'"
    on root 'lsinitrd -f etc/crypttab "/boot/initramfs-$(uname -r).img"' >"$W/initramfs-crypttab.txt" 2>&1 || true
    check "the remade initramfs has that crypttab" grep -qE "^luks-$uuid[[:space:]]+(UUID=|/dev/disk/by-uuid/)$uuid[[:space:]]+/backshot1/keys/disk-passphrase:LABEL=$BIG" "$W/initramfs-crypttab.txt"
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
    check "/ is LVM on /dev/mapper/luks-$uuid" on root "lsblk -snrpo NAME,TYPE \"\$(findmnt -no SOURCE /)\" | grep -qx '/dev/mapper/luks-$uuid crypt'"
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, \\EFI\\redhat\\shimx64.efi" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qi 'EFI.redhat.shimx64.efi'"
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    echo "== rhel: the disk and $BIG, from NVRAM, the passphrase typed"
    vm rhel drive
    typer rhel 30 45 60 80 100 130 160 200 240
    shots rhel 20 45 90
    if wait_ssh root 600; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        on root 'cat /root/bko-rhel-install.log' >"$W/bko-rhel-install.log" 2>&1 || true
        check "/root/bko-rhel-install.log ends BKO-RHEL-INSTALL-OK (the kickstart's checks)" sh -c "tail -n 1 '$W/bko-rhel-install.log' | grep -qx BKO-RHEL-INSTALL-OK"
        ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/state.txt" 2>&1 || true
        on root 'systemctl --failed --no-legend --plain' >"$W/failed.txt" 2>&1 || true
        on root 'cat /etc/os-release; hostname; efibootmgr -v | grep -Ev "^ +(dp|data):"; systemctl is-enabled sshd.service avahi-daemon.service;
                 findmnt -R /; lsblk -o NAME,SIZE,TYPE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE; swapon --show; cat /etc/fstab /etc/crypttab; ls -la /boot;
                 find /boot/efi -type f | sort; grep -h "^options" /boot/loader/entries/*.conf; cat /proc/cmdline; getenforce; mokutil --sb-state;
                 firewall-cmd --list-services; systemctl get-default; id tester; ls /root/anaconda-ks.cfg /root/original-ks.cfg' >"$W/rhel-facts.txt" 2>&1 || true
        check "the boot finished: $(cat "$W/state.txt")" grep -qxE 'running|degraded' "$W/state.txt"
        check "no unit failed: $(tr '\n' ' ' <"$W/failed.txt")" test ! -s "$W/failed.txt"
        check "os-release says Red Hat Enterprise Linux 10.3" sh -c "grep -qx 'ID=\"rhel\"' '$W/rhel-facts.txt' && grep -qx 'VERSION_ID=\"10.3\"' '$W/rhel-facts.txt'"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "sshd and avahi are enabled; firewalld lets ssh and mdns in" \
            on root 'systemctl is-enabled -q sshd.service && systemctl is-enabled -q avahi-daemon.service &&
                     s=" $(firewall-cmd --list-services) "; case $s in *" ssh "*) ;; *) exit 1 ;; esac; case $s in *" mdns "*) ;; *) exit 1 ;; esac'
        check "/ and /home are XFS on LVM on LUKS2 (GPT partition 3), swap an LVM volume in use" \
            on root 'for m in / /home; do test "$(findmnt -no FSTYPE $m)" = xfs || exit 1
                         test "$(lsblk -snrpo TYPE "$(findmnt -no SOURCE $m)" | paste -sd " " -)" = "lvm crypt part disk" || exit 1; done
                     p=$(lsblk -snrpo NAME,TYPE "$(findmnt -no SOURCE /)" | awk '"'"'$2 == "part" { print $1; exit }'"'"');
                     test "$(cryptsetup luksDump "$p" | sed -n "s/^Version:\s*//p")" = 2 &&
                     swapon --show=NAME,TYPE --noheadings --raw | grep -q " partition$" &&
                     test "$(lsblk -snrpo TYPE "$(swapon --show=NAME --noheadings --raw | head -n 1)" | paste -sd " " -)" = "lvm crypt part disk"'
        check "/boot is XFS, /boot/efi vfat, plain partitions of the disk; GPT" \
            on root 'test "$(findmnt -no FSTYPE /boot)" = xfs && test "$(findmnt -no FSTYPE /boot/efi)" = vfat &&
                     test "$(lsblk -snrpo TYPE "$(findmnt -no SOURCE /boot)" | paste -sd " " -)" = "part disk" &&
                     test "$(lsblk -snrpo TYPE "$(findmnt -no SOURCE /boot/efi)" | paste -sd " " -)" = "part disk" &&
                     test "$(lsblk -dno PTTYPE /dev/nvme0n1)" = gpt'
        check "crypttab: luks-<UUID> UUID=<UUID> none, its only line" \
            on root 'test "$(grep -cv "^\s*\(#\|$\)" /etc/crypttab)" = 1 && grep -v "^#" /etc/crypttab | grep -qE "^luks-([0-9a-f-]{36}) +UUID=\1 +none( |$)"'
        check "BLS entries with rd.luks.uuid; the ESP's EFI/redhat shim and GRUB" \
            on root 'ls /boot/loader/entries/*.conf >/dev/null && grep -q "rd.luks.uuid=luks-" /proc/cmdline &&
                     for f in shimx64.efi grubx64.efi grub.cfg; do test -s /boot/efi/EFI/redhat/$f || exit 1; done'
        check "SELinux enforcing; graphical.target; GNOME installed" \
            on root 'test "$(getenforce)" = Enforcing && test "$(systemctl get-default)" = graphical.target && rpm -q gnome-shell >/dev/null'
        check "no BKO-RHEL-INSTALL entry left in NVRAM" on root '! efibootmgr | grep -q BKO-RHEL-INSTALL'
        check "the user tester (wheel), its password in /root/tester-password (600); root locked" \
            on root 'id -nG tester | tr " " "\n" | grep -qx wheel && test "$(stat -c %a /root/tester-password)" = 600 &&
                     passwd -S root | grep -qE "^root (L|LK) "'
        check "no Red Hat registration: no consumer certificate" on root 'test -z "$(ls -A /etc/pki/consumer 2>/dev/null)"'
        check "the passphrase is in no file of /etc, /root, /boot or /var/log" no_leak /etc /root /boot /var/log
        on root 'ausearch -m AVC,USER_AVC -ts boot -i 2>/dev/null; command -v ausearch >/dev/null || echo "no ausearch"' >"$W/rhel-avc.txt" 2>&1 || true
        check "no SELinux denial this boot (ausearch; rhel-avc.txt)" test ! -s "$W/rhel-avc.txt"
        check "tester's password is in no file of /etc, /boot or /var/log" no_leak_pw /etc /boot /var/log
        on root 'grep -rlaF -f /root/tester-password /root' >"$W/rhel-tester-pw-in-root.txt" 2>&1 || true
        cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
        check "the firmware booted Boot$cur, \\EFI\\redhat\\shimx64.efi" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/rhel-facts.txt' | grep -qi 'EFI.redhat.shimx64.efi'"
        echo "== rhel: BackShot1's bs1-adopt, twice"
        adopt rhel
        on root "umount $B" || true
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        echo "  FAIL  the installed disk never answered on SSH (screen-rhel-*.png, typer-rhel.log)"
        fails+=(rhel-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)); then
    echo "== rhel-drive: the disk and $BIG, nothing typed"
    t0=$SECONDS
    vm rhel-drive drive
    shots rhel-drive 20 35 50 80 120
    if wait_ssh root 300; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, nothing typed"
        booted rhel-drive
        on root "$MOUNT_BIG && bash $BS1/bs1-verify --unlock" >"$W/unlock-drive.txt" 2>&1 || true
        cat "$W/unlock-drive.txt"
        check "bs1-verify --unlock: UNLOCK=drive, luks-<UUID> drive" sh -c "grep -qx UNLOCK=drive '$W/unlock-drive.txt' && grep -qx '  luks-$uuid drive' '$W/unlock-drive.txt'"
        on root "umount $B" || true
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the disk never answered on SSH with $BIG and nothing typed (screen-rhel-drive-*.png)"
        fails+=(rhel-drive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)); then
    echo "== rhel-nodrive: the disk alone, the passphrase typed after keyfile-timeout's 30 s"
    t0=$SECONDS
    vm rhel-nodrive
    typer rhel-nodrive 60 75 90 110 140 170 210 250
    shots rhel-nodrive 20 45 70 100
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed"
        booted rhel-nodrive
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
        echo "  FAIL  the disk alone never answered on SSH with the passphrase typed (screen-rhel-nodrive-*.png, typer-rhel-nodrive.log)"
        fails+=(rhel-nodrive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
# A pass deletes the bulk (and the copies of the keys on the fake drive).
rm -f "$BIGRAW" "$INTERNAL"
echo PASS
