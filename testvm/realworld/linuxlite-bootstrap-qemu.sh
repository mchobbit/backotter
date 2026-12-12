#!/usr/bin/env bash
# Rehearse linuxlite-bootstrap.sh end to end in QEMU: the rescue stick installs
# Linux Lite 8.2 onto a blank NVMe disk the way its Calamares does "Erase
# disk" with "Encrypt system", from the ISO on a fake mybig512; then that disk
# boots three times, each time attended: GRUB asks for the passphrase (/boot
# is inside the LUKS1 root) on OVMF's console, which QEMU's serial carries,
# answered there by testvm/console-boot.py; then initramfs-tools' cryptroot
# asks for it twice behind Plymouth (the root, then the swap it resumes
# from), typed blind on the keyboard (omarchy/type-luks-passphrase.py) once
# GRUB's console says a key slot opened.  BackShot1's bs1-adopt records
# family A (attended), so no boot unlocks from the drive.  On a KVM host
# (the install downloads nothing; QEMU's user network only carries SSH):
#
#   linuxlite-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO linux-lite-8.2-64bit.iso (in
# /bkoscratch/rebuild-inputs/linuxlite82/ on Czerny; its sha256 is checked by
# linuxlite-bootstrap.sh).  Everything is written in WORK_DIR: the stick's
# copy (with a fresh key added by stick/add-ssh-key.sh), a 40 GiB NVMe disk
# (serial BKOLLTEST), a fake mybig512 (USB, GPT, one 12 GiB XFS partition
# labelled mybig512, as the Thinkpad's), OVMF's variables, keys, console
# logs, screendumps.  The drive is staged over SSH as mybig512 is: the ISO
# and the script in backshot1/linuxlite/, the keys in backshot1/keys/ with a
# fresh disk-passphrase (24 lower-case letters and digits, which QEMU's
# sendkey names as themselves and GRUB's serial terminal takes as typed; no
# final newline, as BackShot1 keeps it).  The firmware is OVMF's Secure Boot
# build with an empty store, so Secure Boot is off but supported, as on the
# Thinkpad (Linux Lite's kernel is unsigned: it needs Secure Boot off).
# 8 GiB of RAM, as the Thinkpad has.  Four boots:
#
#   rescue   the stick, the blank disk and the drive: linuxlite-bootstrap.sh;
#            then the teardown: nothing of the disk or /run/bko-linuxlite
#            still mounted, in any process's mount namespace, no LUKS
#            mapping left open, no loop device left on the ISO or its
#            squashfs, the stick's own swap back on as it was, no NVRAM
#            entry for \EFI\Linux_Lite (the installer's grub-install sees no
#            efivarfs and makes none), and the drive unmounts
#   linuxlite  the disk and the drive, from the firmware's own NVMe entry
#            (EFI/BOOT/BOOTX64.EFI, Ubuntu's signed GRUB, prefix
#            /EFI/ubuntu), the passphrase typed at GRUB and twice more,
#            until root's SSH answers with the fixed host key; then the boot
#            finished with no failed unit, and the installer's layout: p1
#            the ESP (vfat, 512 MiB at 2 MiB) at /boot/efi, p2 LUKS1 (GPT
#            name rootfs, two key slots: the passphrase and
#            /crypto_keyfile.bin) holding ext4 rootfs at /, p3 LUKS1 holding
#            the swap (label swap) in use, to the disk's end less 67
#            sectors; fstab and crypttab as the fstab module writes them;
#            openswap.conf; the initramfs with cryptroot's crypttab naming
#            both volumes and the key file; GRUB's command line (quiet,
#            cryptdevice=, root=, splash, resume=) and
#            GRUB_ENABLE_CRYPTODISK=y; EFI/Linux_Lite's GRUB and its
#            grub.cfg copied to EFI/ubuntu, EFI/BOOT/BOOTX64.EFI GRUB; the
#            keyboard files (vconsole.conf still the image's link, no
#            KEYMAP=); the locale (LANG en_US, LC_* fr_FR); LightDM (xfce, no autologin) enabled, the
#            graphical target, NetworkManager; no installer package; the
#            mirror's ubuntu.sources immutable; the user tester; ssh.socket
#            and avahi enabled; the os-prober drop-in gone.  Then
#            BackShot1's scripts staged on the drive as `backshot1 stage`
#            does (bs1.conf: lltest, BKOLLTEST, mybig512); bs1-adopt (sshd -T
#            lets root in by key; the record family A, initramfs-tools, no
#            volumes, GRUB's reason; crypttab as the installer wrote it);
#            bs1-adopt again (nothing changed); the passphrase in neither log
#   linuxlite-drive    the disk and the drive, typed again (family A: the
#                      drive opens nothing): bs1-verify --unlock says
#                      UNLOCK=attended, both volumes typed
#   linuxlite-nodrive  the disk alone, typed: bs1-verify --unlock (from a
#                      copy in /run) says UNLOCK=attended; the passphrase in
#                      no file of /etc, /root, /var/log or /boot
#
# The later boots each check again that the boot finished with no failed
# unit, / on /dev/mapper/luks-<UUID>, GRUB asked on the console, and the
# firmware booted its NVMe entry.  Keys typed after the volumes opened land
# in LightDM's greeter (a failed login, logged without the text).
#
# The caller runs it under a reservation (docs/design/linuxlite.md,
# "Rehearsal"): it cannot tell.  DISK_DIR=DIR (the run's own) puts the NVMe
# disk's image in DIR instead: a cool disk, where a small host's RAM disk
# can't hold the install.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it
# isn't ../../stick's.  PORT defaults to 2986, which no other bootstrap
# rehearsal uses; vm() stops if it is taken.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: linuxlite-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-2986}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOLLTEST HOST=lltest
TDEV=nvme0n1 SIZE=40G           # the target disk
BIG=mybig512                   # bs1.conf's BACKUP_LABEL, as the Thinkpad's (thinkpad.conf)
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/linuxlite
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "linuxlite-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi"
# The record's fields as the rehearsal prints them (REC_FIELDS, run on the
# guest after sourcing /etc/backshot1/luks-unlock), and what bs1-adopt must
# have written (want_family_a, a pattern): family A, initramfs-tools, no
# volume set up, GRUB's reason (bs1-luks's lk_grub_luks) first.
REC_FIELDS='echo "family=$family generator=$generator volumes=$volumes own=$own reason=$reason"'
want_family_a() { echo '^family=A generator=initramfs-tools volumes= own= reason=GRUB asks for the passphrase of luks-[0-9a-f-]{36} before Linux: /boot is inside LUKS'; }

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -p -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C linuxlite-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@linuxlite-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'linuxlite-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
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
      -o HostKeyAlias=linuxlite-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=linuxlite-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).  --foreground: ssh may
# read a terminal on stdin.
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
vm() {      # vm NAME [rescue|drive|-] [typed]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "nvme,drive=internal,serial=$SERIAL")
    local big=(-drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512")
    # Secure Boot's firmware with an empty store (off, but supported, as on
    # the Thinkpad).
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    # The installed disk boots from the firmware's own NVMe entry (its
    # EFI/BOOT/BOOTX64.EFI: grub-install made no NVRAM entry), first, so no
    # network boot is tried before it.
    [[ ${2:-} == rescue ]] || d[3]+=,bootindex=1
    case ${2:-} in
    rescue) d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1" "${big[@]}") ;;
    drive) d+=("${big[@]}") ;;
    esac
    # typed: the installed disk, GRUB's prompt on the serial console, where
    # console-boot.py types the passphrase and logs the console.
    local serial=(-serial "file:$W/console-$1.log") wrap=()
    if [[ ${3:-} == typed ]]; then
        serial=(-serial stdio)
        wrap=(python3 "$HERE/../console-boot.py" "$W/console-$1.log" "$PASS" --)
    fi
    # The monitor, for the keyboard (type-luks-passphrase.py), and QMP, for
    # screendumps.
    rm -f "$W/monitor-$1.sock" "$W/qmp-$1.sock"
    # The port free, so another session's VM on this host is never reached.
    # SO_REUSEADDR: the last boot's TIME_WAIT sockets on the port (its ssh
    # sessions through the forward) are no conflict, as they are none to
    # QEMU's forward; a listening socket (another VM's forward) still is.
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$PORT" 2>/dev/null ||
        die "127.0.0.1:$PORT is taken (another session's VM?): give another PORT"
    ${wrap[@]+"${wrap[@]}"} qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none \
        -monitor "unix:$W/monitor-$1.sock,server,nowait" -qmp "unix:$W/qmp-$1.sock,server,nowait" \
        "${fw[@]}" -drive "if=pflash,format=raw,unit=1,file=$W/vars.fd" \
        -device qemu-xhci,id=usb -device virtio-rng-pci "${d[@]}" \
        -netdev "user,id=n,hostfwd=tcp:127.0.0.1:$PORT-:22" -device virtio-net-pci,netdev=n \
        "${serial[@]}" </dev/null >"$W/qemu-$1.log" 2>&1 &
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
# vm_kill: this QEMU (or console-boot.py, which passes TERM on to it) surely
# gone and reaped, the typer and the screendumps stopped; only then is
# qemu_pid cleared (a boot that never answers must not leave QEMU holding the
# port and the disks' locks).
vm_kill() {
    typer_stop
    shots_stop
    [[ -n $qemu_pid ]] || return 0
    if kill -0 "$qemu_pid" 2>/dev/null; then
        kill "$qemu_pid" 2>/dev/null || true
        for _ in $(seq 70); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
        kill -9 "$qemu_pid" 2>/dev/null || true
    fi
    wait "$qemu_pid" 2>/dev/null || true
    qemu_pid=
}
# typer_after_grub NAME DELAY...: once GRUB's console says a key slot opened
# (or after 300 s: GRUB's PBKDF2 over LUKS1 is slow), the passphrase and
# Enter typed on the keyboard after each DELAY s, for cryptroot's two prompts
# behind Plymouth (the root's, then the swap's); typer_stop ends it.  The
# delays are spaced: a passphrase typed while cryptsetup still checks the
# last one is lost or lands in the next prompt.
typer_pid=
typer_after_grub() {
    local n=$1; shift
    ( end=$((SECONDS + 300))
      until grep -qaE 'Slot [0-9]+ opened' "$W/console-$n.log" 2>/dev/null || ((SECONDS >= end)); do sleep 2; done
      exec python3 "$HERE/../omarchy/type-luks-passphrase.py" "$W/monitor-$n.sock" "$PASS" "$@" ) >"$W/typer-$n.log" 2>&1 &
    typer_pid=$!
}
typer_stop() { [[ -z $typer_pid ]] || kill "$typer_pid" 2>/dev/null || true; typer_pid=; }
TYPE_DELAYS=(15 30 45 60 80 100 125 150 180 220)
# shot NAME TAG: the screen as WORK_DIR/screen-NAME-TAG.png, through QMP;
# shots NAME SECONDS...: one after each (in the background).  Linux Lite's
# kernel and Plymouth say nothing on the serial port (no console=ttyS0).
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
# no_leak DIR...: the passphrase (sent on ssh's stdin, never a command
# line) in no file under the installed system's DIRs.
no_leak() {
    local out
    out=$(on root "grep -rlaF -f /dev/stdin $* 2>/dev/null" <"$PASS" || true)
    [[ -z $out ]] || echo "        in: $out"
    [[ -z $out ]]
}
# unpass: the passphrase out of the console logs (console-boot.py doesn't
# echo it, but a stray echo would put it there), read from its file, never
# put on a command line.  leaked_console NAME, before it: whether it was.
leaked_console() { grep -qaF -f "$PASS" "$W/console-$1.log" 2>/dev/null; }
unpass() {
    python3 -I -c 'import sys
p = open(sys.argv[1], "rb").read()
for f in sys.argv[2:]:
    try:
        b = open(f, "rb").read()
    except OSError:
        continue
    if p and p in b:
        open(f, "wb").write(b.replace(p, b"<disk-passphrase>"))' "$PASS" "$W"/console-*.log 2>/dev/null || true
}
trap 'vm_kill' EXIT

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
# The stick's own swap (zram0) and its priority (a negative one is the
# kernel's own count, given anew on swapon): linuxlite-bootstrap.sh turns it
# off while it installs and back on after.
swaps() { on backotter 'tail -n +2 /proc/swaps | awk "{ print \$1, (\$5 < 0 ? \"auto\" : \$5) }"'; }
swaps_back() { test "$(swaps 2>&1)" = "$(cat "$W/swaps-before.txt")"; }
swaps >"$W/swaps-before.txt" 2>&1 || true
# The drive staged as mybig512 is (backshot1/README.md; docs/design/linuxlite.md,
# "Real run"): the script and the ISO in backshot1/linuxlite/, the keys in
# backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/linuxlite-bootstrap.sh" "$P/linuxlite-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/linuxlite-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  linuxlite-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^copy took|^sfdisk: |^kernel: ' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "linuxlite-bootstrap.sh ran to the end" grep -qx BKO-LINUXLITE-INSTALL-OK "$W/bootstrap.log"
check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|/dev/mapper/luks-'"
check "no LUKS mapping is left open, no swap of the target on" on backotter "! ls /dev/mapper | grep -q '^luks-' && ! grep -qE '^/dev/(dm-|mapper/luks-|$TDEV)' /proc/swaps"
check "the stick's own swap is back as it was: $(tr '\n' ' ' <"$W/swaps-before.txt")" swaps_back
check "nothing of the bootstrap's /run/bko-linuxlite is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-linuxlite' && ! test -e /run/bko-linuxlite"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-linuxlite /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-linuxlite|filesystem.squashfs\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "no NVRAM entry for \\EFI\\Linux_Lite (no efivarfs in the installer's target)" sh -c "test -s '$W/efibootmgr-rescue.txt' && ! grep -qi 'Linux_Lite' '$W/efibootmgr-rescue.txt'"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/crypttab /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/systemd/sleep.conf.d/* /root/.ssh/authorized_keys /etc/backshot1/luks-unlock /boot/initrd.img-* 2>&1'
uuid= suuid=
# adopt NAME: BackShot1 staged on the drive, as `backshot1 stage` does on
# mybig512 (the keys are there already, from the rescue boot), then
# bs1-adopt twice.
adopt() {
    local n=$1 names=() rc x f0=${#fails[@]}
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
    on root ". /etc/backshot1/luks-unlock && $REC_FIELDS" >"$W/luks-record.txt" 2>&1 || true
    cat "$W/luks-record.txt"
    check "the record: family A (attended), initramfs-tools, no volume, GRUB's reason first" grep -qE "$(want_family_a)" "$W/luks-record.txt"
    on root 'cat /etc/crypttab' >"$W/crypttab.adopted" 2>&1 || true
    check "crypttab as the installer wrote it (bs1-adopt left it alone)" cmp -s "$W/crypttab.installed" "$W/crypttab.adopted"
    on root "$ADOPT_FILES" >"$W/adopt-files.txt" || true
    set +e
    on root "sh $BS1/bs1-adopt" >"$W/adopt-2.log" 2>&1
    rc=$?
    set -e
    on root "$ADOPT_FILES" >"$W/adopt-files-2.txt" || true
    check "a second bs1-adopt passes and changes nothing" sh -c "test $rc = 0 && cmp -s '$W/adopt-files.txt' '$W/adopt-files-2.txt'"
    check "the passphrase is in neither adopt log" sh -c "! grep -qaF -f '$PASS' '$W/adopt.log' '$W/adopt-2.log'"
}

# booted NAME: a boot's checks (facts in WORK_DIR/NAME-facts.txt).
booted() {
    local n=$1 cur
    ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/$n-state.txt" 2>&1 || true
    on root 'systemctl --failed --no-legend --plain' >"$W/$n-failed.txt" 2>&1 || true
    on root 'efibootmgr -v | grep -Ev "^ +(dp|data):"; findmnt -R /; swapon --show; cat /etc/crypttab /proc/cmdline;
             journalctl -b -o cat | grep -iE "passphrase|cryptsetup|cryptroot|resume" | head -n 20' >"$W/$n-facts.txt" 2>&1 || true
    check "the boot finished: $(cat "$W/$n-state.txt")" grep -qxE 'running|degraded' "$W/$n-state.txt"
    check "no unit failed: $(tr '\n' ' ' <"$W/$n-failed.txt")" test ! -s "$W/$n-failed.txt"
    check "/ is on /dev/mapper/luks-$uuid" on root "findmnt -no SOURCE / | grep -qx '/dev/mapper/luks-$uuid'"
    check "GRUB asked for the passphrase on the console" grep -qaiE 'enter passphrase for' "$W/console-$n.log"
    check "the passphrase isn't on the console" sh -c "! grep -qaF -f '$PASS' '$W/console-$n.log'"
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, its own NVMe entry (no Linux_Lite entry in NVRAM)" \
        sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qi 'nvme' && ! grep -qi 'Linux_Lite' '$W/$n-facts.txt'"
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    echo "== linuxlite: the disk and $BIG, the passphrase typed at GRUB and twice on the keyboard"
    vm linuxlite drive typed
    typer_after_grub linuxlite "${TYPE_DELAYS[@]}"
    shots linuxlite 30 60 90 120 180
    if wait_ssh root 900; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        uuid=$(on root 'cryptsetup luksUUID /dev/nvme0n1p2' || true)
        suuid=$(on root 'cryptsetup luksUUID /dev/nvme0n1p3' || true)
        booted linuxlite
        on root 'cat /usr/lib/os-release; hostname; cat /etc/machine-id; systemctl get-default;
                 systemctl is-enabled ssh.socket ssh.service avahi-daemon.service lightdm.service NetworkManager.service;
                 findmnt -R /; lsblk -o NAME,START,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE; swapon --show; cat /etc/fstab /etc/crypttab /etc/openswap.conf;
                 for d in /dev/nvme0n1p2 /dev/nvme0n1p3; do cryptsetup luksDump $d | grep -E "^(Version|Cipher|Hash|MK bits)|^Key Slot"; done; ls -la /boot /crypto_keyfile.bin;
                 find /boot/efi -type f | sort; grep -E "^GRUB_" /etc/default/grub; grep -E "^\s*(menuentry|submenu|cryptomount) " /boot/grub/grub.cfg;
                 cat /proc/cmdline; lsattr /etc/apt/sources.list.d/ubuntu.sources; cat /etc/vconsole.conf /etc/default/keyboard;
                 grep -vE "^\s*(#|$)" /etc/lightdm/lightdm.conf; mokutil --sb-state; id tester' >"$W/linuxlite-facts-2.txt" 2>&1 || true
        cat "$W/linuxlite-facts-2.txt" >>"$W/linuxlite-facts.txt"
        check "os-release says Linux Lite 8.2 on Ubuntu 26.04" sh -c "grep -qx 'PRETTY_NAME=\"Linux Lite 8.2\"' '$W/linuxlite-facts.txt' && grep -qx 'VERSION_ID=\"26.04\"' '$W/linuxlite-facts.txt'"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "ssh.socket and avahi are enabled" on root 'systemctl is-enabled -q ssh.socket && systemctl is-enabled -q avahi-daemon.service'
        check "the ESP: p1, vfat, 512 MiB at 2 MiB, at /boot/efi" \
            on root 'test "$(findmnt -no SOURCE /boot/efi)" = /dev/nvme0n1p1 && test "$(findmnt -no FSTYPE /boot/efi)" = vfat &&
                     test "$(cat /sys/class/block/nvme0n1p1/start)" = 4096 && test "$(cat /sys/class/block/nvme0n1p1/size)" = 1048576 &&
                     test "$(lsblk -dno PARTTYPE /dev/nvme0n1p1)" = c12a7328-f81f-11d2-ba4b-00a0c93ec93b'
        check "/ is ext4 rootfs on luks-<UUID>: p2, LUKS1, GPT name rootfs, two key slots, one /crypto_keyfile.bin's" \
            on root "d=/dev/nvme0n1p2; test \"\$(findmnt -no FSTYPE /)\" = ext4 && test \"\$(blkid -s LABEL -o value /dev/mapper/luks-$uuid)\" = rootfs &&
                     test \"\$(lsblk -dno PARTLABEL \$d)\" = rootfs && test \"\$(lsblk -dno PARTTYPE \$d)\" = 0fc63daf-8483-4772-8e79-3d69d8477de4 &&
                     test \"\$(cryptsetup luksDump \$d | sed -n 's/^Version:\s*//p')\" = 1 &&
                     test \"\$(cryptsetup luksDump \$d | grep -c '^Key Slot [0-7]: ENABLED')\" = 2 &&
                     cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin \$d && test \"\$(stat -c %a.%s /crypto_keyfile.bin)\" = 600.2048"
        check "the swap: p3, LUKS1 (two key slots), label swap, in use, from p2's end to the disk's last sector less 67" \
            on root "d=/dev/nvme0n1p3; m=/dev/mapper/luks-$suuid; test -n '$suuid' &&
                     test \"\$(cryptsetup luksDump \$d | sed -n 's/^Version:\s*//p')\" = 1 &&
                     test \"\$(cryptsetup luksDump \$d | grep -c '^Key Slot [0-7]: ENABLED')\" = 2 &&
                     test \"\$(blkid -s TYPE -o value \$m)\" = swap && test \"\$(blkid -s LABEL -o value \$m)\" = swap &&
                     test -z \"\$(lsblk -dno PARTLABEL \$d)\" &&
                     swapon --show=NAME --noheadings --raw | xargs -r -n1 readlink -f | grep -qx \"\$(readlink -f \$m)\" &&
                     s2=\$(cat /sys/class/block/nvme0n1p2/start) z2=\$(cat /sys/class/block/nvme0n1p2/size) s3=\$(cat /sys/class/block/nvme0n1p3/start) z3=\$(cat /sys/class/block/nvme0n1p3/size) &&
                     test \$((s2 + z2)) = \$s3 && test \$((s3 + z3)) = \$((\$(cat /sys/block/nvme0n1/size) - 66))"
        check "fstab: the ESP by UUID (2), / and the swap by mapper, defaults, /tmp tmpfs (NVMe: an SSD)" \
            on root "grep -qE '^UUID=\S+ +/boot/efi +vfat +defaults +0 2\$' /etc/fstab &&
                     grep -qE '^/dev/mapper/luks-$uuid +/ +ext4 +defaults +0 1\$' /etc/fstab &&
                     grep -qE '^/dev/mapper/luks-$suuid +swap +swap +defaults +0 0\$' /etc/fstab &&
                     grep -qE '^tmpfs +/tmp +tmpfs +defaults,noatime,mode=1777 +0 0\$' /etc/fstab"
        check "crypttab: luks-<UUID> UUID=<UUID> none luks for / and the swap, nothing else" \
            on root "test \"\$(grep -cv '^#' /etc/crypttab)\" = 2 && grep -qE '^luks-$uuid +UUID=$uuid +none luks\$' /etc/crypttab &&
                     grep -qE '^luks-$suuid +UUID=$suuid +none luks\$' /etc/crypttab"
        check "openswap.conf: luksopenswaphookcfg's five lines" \
            on root "test \"\$(cat /etc/openswap.conf)\" = \"\$(printf 'swap_device=/dev/disk/by-uuid/%s\ncrypt_swap_name=luks-%s\nkeyfile_device=/dev/mapper/luks-%s\nkeyfile_filename=crypto_keyfile.bin\n# keyfile_device_mount_options' $suuid $suuid $uuid)\""
        check "the initramfs: cryptroot's crypttab names / and the swap, the encrypt_hook's key file and crypttab" \
            on root "i=/boot/initrd.img-\$(uname -r); lsinitramfs \$i | sed 's|^\./||' | grep -qx crypto_keyfile.bin &&
                     lsinitramfs \$i | sed 's|^\./||' | grep -qx etc/crypttab && test -x /usr/share/initramfs-tools/hooks/encrypt_hook &&
                     d=\$(mktemp -d) && unmkinitramfs \$i \$d && t=\$(find \$d -path '*/cryptroot/crypttab' -exec cat {} +); rm -rf \$d;
                     grep -qE '^luks-$uuid [^ ]+ none' <<<\"\$t\" && grep -qE '^luks-$suuid [^ ]+ none' <<<\"\$t\""
        check "GRUB: quiet cryptdevice= root= splash resume= on the command line, GRUB_ENABLE_CRYPTODISK=y, GRUB_DISTRIBUTOR 'Linux Lite'" \
            on root "grep -qx \"GRUB_CMDLINE_LINUX_DEFAULT='quiet cryptdevice=UUID=$uuid:luks-$uuid root=/dev/mapper/luks-$uuid splash resume=/dev/mapper/luks-$suuid'\" /etc/default/grub &&
                     grep -qx GRUB_ENABLE_CRYPTODISK=y /etc/default/grub && grep -qx \"GRUB_DISTRIBUTOR='Linux Lite'\" /etc/default/grub &&
                     grep -qE '^\s*cryptomount -u ' /boot/grub/grub.cfg && ! grep -q '(on /dev/' /boot/grub/grub.cfg"
        check "the ESP: EFI/Linux_Lite's GRUB, its grub.cfg also in EFI/ubuntu; EFI/BOOT/BOOTX64.EFI is GRUB (installEFIFallback)" \
            on root 'e=/boot/efi/EFI; test -s $e/Linux_Lite/grubx64.efi && cmp -s $e/Linux_Lite/grub.cfg $e/ubuntu/grub.cfg &&
                     f=$(find $e -maxdepth 2 -iname bootx64.efi | head -n 1) && test -n "$f" && cmp -s $e/Linux_Lite/grubx64.efi "$f"'
        check "the keyboard: vconsole.conf still the link to default/keyboard (no KEYMAP=), /etc/default/keyboard and 00-keyboard.conf us" \
            on root 'test "$(readlink /etc/vconsole.conf)" = default/keyboard && ! grep -q "^KEYMAP=" /etc/vconsole.conf && grep -qx "XKBLAYOUT=\"us\"" /etc/default/keyboard &&
                     ! grep -q XKBOPTIONS /etc/default/keyboard && grep -q "Option \"XkbLayout\" \"us\"" /etc/X11/xorg.conf.d/00-keyboard.conf'
        check "the locale: LANG en_US.UTF-8, every LC_* fr_FR.UTF-8 (default/locale the link), both built by locale-gen" \
            on root 'test "$(readlink /etc/default/locale)" = ../locale.conf && grep -qx LANG=en_US.UTF-8 /etc/locale.conf &&
                     test "$(grep -c "^LC_[A-Z]*=fr_FR.UTF-8\$" /etc/locale.conf)" = 9 && test "$(wc -l </etc/locale.conf)" = 10 &&
                     locale -a | grep -qx en_US.utf8 && locale -a | grep -qx fr_FR.utf8'
        check "LightDM: [Seat:*] first, user-session=xfce, no autologin user; enabled, the graphical target, NetworkManager" \
            on root 'test "$(head -n 1 /etc/lightdm/lightdm.conf)" = "[Seat:*]" && grep -qx user-session=xfce /etc/lightdm/lightdm.conf &&
                     ! grep -qE "^autologin-user=" /etc/lightdm/lightdm.conf && systemctl is-enabled -q lightdm.service &&
                     test "$(systemctl get-default)" = graphical.target && systemctl is-enabled -q NetworkManager.service'
        check "no installer left: no calamares packages, no calamares.desktop, no ubiquity" \
            on root '! dpkg-query -W -f "\${db:Status-Status} \${Package}\n" calamares calamares-settings-linuxlite ubiquity 2>/dev/null | grep -q "^installed " &&
                     test ! -e /usr/share/applications/calamares.desktop'
        check "choose-apt-mirror.sh's ubuntu.sources, immutable" on root 'lsattr /etc/apt/sources.list.d/ubuntu.sources | cut -d" " -f1 | grep -q i'
        check "the build's os-prober drop-in and policy-rc.d are gone" on root 'test ! -e /etc/default/grub.d/zz-bko-build-no-os-prober.cfg && test ! -e /usr/sbin/policy-rc.d'
        # The image has no /etc/shadow, so the installer's hash is in
        # /etc/passwd; a field of "x" is read from shadow if it has a line
        # (root's "x" with none: no password works, locked).
        check "the user tester (sudo, sambashare), its password yescrypt and in /root/tester-password (600); root locked" \
            on root 'id -nG tester | tr " " "\n" | grep -qx sudo && id -nG tester | tr " " "\n" | grep -qx sambashare &&
                     test "$(stat -c %a /root/tester-password)" = 600 &&
                     pwf() { p=$(getent passwd "$1" | cut -d: -f2); if [ "$p" = x ] && s=$(getent shadow "$1"); then p=$(printf "%s\n" "$s" | cut -d: -f2); fi; printf "%s\n" "$p"; } &&
                     case $(pwf tester) in "\$y\$j9T\$"*) ;; *) exit 1 ;; esac && case $(pwf root) in x|"!"*|"*"*) ;; *) exit 1 ;; esac'
        check "the passphrase is in no file of /etc, /root or /boot" no_leak /etc /root /boot
        echo "  the initramfs's prompts (not checked): $(grep -ciE 'passphrase' "$W/linuxlite-facts.txt" || true) journal lines about a passphrase; typer: $(tr '\n' ' ' <"$W/typer-linuxlite.log")"
        echo "== linuxlite: BackShot1's bs1-adopt, twice"
        adopt linuxlite
        on root "umount $B" || true
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the installed disk never answered on SSH (console-linuxlite.log, screen-linuxlite-*.png, typer-linuxlite.log)"
        fails+=(linuxlite-boot)
    fi
    vm_kill
    unpass
fi

# later NAME DRIVE: a typed boot after bs1-adopt, bs1-verify --unlock run
# from the drive (DRIVE drive) or from a copy in /run.
later() {
    local n=$1 how=$2 v
    t0=$SECONDS
    vm "$n" "$how" typed
    typer_after_grub "$n" "${TYPE_DELAYS[@]}"
    shots "$n" 30 60 90 120 180
    if wait_ssh root 900; then
        typer_stop
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed"
        booted "$n"
        if [[ $how == drive ]]; then
            v="$MOUNT_BIG && bash $BS1/bs1-verify --unlock"
        else
            on root 'mkdir -p -m 700 /run/bs1-check' || true
            timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/ || true
            v='bash /run/bs1-check/bs1-verify --unlock'
        fi
        on root "$v" >"$W/unlock-$n.txt" 2>&1 || true
        cat "$W/unlock-$n.txt"
        check "bs1-verify --unlock: UNLOCK=attended, GRUB's reason, luks-<UUID> and the swap typed" \
            sh -c "grep -qx UNLOCK=attended '$W/unlock-$n.txt' && grep -q '^attended: GRUB asks for the passphrase of luks-$uuid' '$W/unlock-$n.txt' &&
                   grep -qx '  luks-$uuid typed' '$W/unlock-$n.txt' && grep -qx '  luks-$suuid typed' '$W/unlock-$n.txt'"
        if [[ $how == drive ]]; then on root "umount $B" || true
        else check "the passphrase is in no file of /etc, /root, /var/log or /boot" no_leak /etc /root /var/log /boot
        fi
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  $n never answered on SSH with the passphrase typed (console-$n.log, screen-$n-*.png, typer-$n.log)"
        fails+=("$n-boot")
    fi
    vm_kill
    unpass
}
if ((${#fails[@]} == 0)); then
    echo "== linuxlite-drive: the disk and $BIG, typed again (family A: the drive opens nothing)"
    later linuxlite-drive drive
fi
if ((${#fails[@]} == 0)); then
    echo "== linuxlite-nodrive: the disk alone, typed"
    later linuxlite-nodrive -
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
