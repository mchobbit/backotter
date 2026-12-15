#!/usr/bin/env bash
# Rehearse nitrux-bootstrap.sh end to end in QEMU: the rescue stick installs
# Nitrux 7.0.0 (OpenRC, Hyprland, NX Overlayroot) onto a blank NVMe disk the
# way its Calamares 3.4.2 does "Erase disk" with "Encrypt system", from the
# ISO on a fake mybig512; then that disk boots from the NVRAM entry
# grub-install made ("Nitrux"), the passphrase typed at GRUB's prompt only
# (the initramfs and OpenRC's dmcrypt open the rest with
# /crypto_keyfile.bin); then BackShot1's bs1-adopt, which can only record
# this install as attended (family A: GRUB opens /boot inside LUKS;
# docs/design/nitrux.md, "Bootstrap (N2)").  On a KVM host, through QEMU's
# user network (the install fetches openssh-server from Debian's snapshot
# archive, so the host must reach snapshot.debian.org):
#
#   nitrux-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO nitrux-contemporary-cachy-mesa-5dbf2755-amd64.iso (its size
# and SHA-512 are checked by nitrux-bootstrap.sh).  Give them as absolute
# paths (cmp-run.sh runs this from ~/backotter-work).  Everything is written
# in WORK_DIR: the stick's copy (with a fresh key added by
# stick/add-ssh-key.sh), a 40 GiB NVMe disk (serial BKONXTEST), a fake
# mybig512 (USB, GPT, one 12 GiB XFS partition labelled mybig512, as the
# Thinkpad's), OVMF's variables, keys, console logs.  The drive is staged
# over SSH as mybig512 is: the ISO and the script in backshot1/nitrux/, the
# keys in backshot1/keys/ with a fresh disk-passphrase (24 lower-case
# letters and digits; no final newline, as BackShot1 keeps it).  The
# firmware is OVMF's Secure Boot build with an empty store, so Secure Boot
# is off but supported (Nitrux's GRUB is unsigned: the testbed's Secure Boot
# must be off).  8 GiB of RAM, as the Thinkpad has: the swap is then the
# tenth of the disk after the ESP (layout below).  Three boots:
#
#   rescue     the stick, the blank disk and the drive: nitrux-bootstrap.sh;
#              then the teardown (nothing of the disk or /run/bko-nitrux
#              still mounted, in any process's mount namespace, no LUKS
#              mapping left open, no loop device left on the ISO or its
#              squashfs), the NVRAM entry Nitrux (\EFI\Nitrux\), and the
#              drive unmounts
#   nitrux     the disk and the drive, from NVRAM.  GRUB's prompt is on
#              OVMF's console, which QEMU's serial carries: console-boot.py
#              types the passphrase there (and at any other prompt, which
#              is counted), until root's SSH answers with the fixed host
#              key.  Then: GRUB asked once and the initramfs nothing; the
#              firmware booted \EFI\Nitrux\; the layout as Calamares makes
#              it on this disk (EXPECT_LAYOUT, the bootstrap's own plan in
#              bootstrap.log the same), each LUKS2 with two argon2id slots,
#              GPT names and file system labels; / an overlay
#              (overlayroot) over /media/root-ro, the XFS on luks-<NX_ROOT>;
#              /home and /var/lib f2fs on their luks-<UUID>; the swap on
#              luks-<SWAP>; fstab's, crypttab's and /etc/conf.d/dmcrypt's
#              lines; grub.cfg's linux lines judged by the bootstrap's
#              grub_linux_check (overlayroot on all but the one rescue
#              entry, nx_rescue=1 root=LABEL=NX_ROOT; none with ro),
#              /proc/cmdline with overlayroot and grubcfg's parameters; the initramfs with cryptroot and
#              the key file; ssh and avahi-daemon started by OpenRC, UDP
#              5353 avahi-daemon's alone and dnscrypt-proxy's files on
#              the bootstrap's DNSCRYPT_PORT (mdns_port_ok).  Then
#              the "Unverified" items of docs/design/nitrux.md, printed with
#              what this boot shows of each.  Then BackShot1's scripts
#              staged on the drive as `backshot1 stage` does (bs1.conf:
#              nxtest, BKONXTEST, mybig512); bs1-adopt (sshd -T lets root in
#              by key; the record family A, initramfs-tools, GRUB's reason;
#              crypttab as the installer left it); bs1-adopt again (nothing
#              changed); the passphrase in neither log
#   nitrux-nodrive  the disk alone, typed at GRUB as above: it answers, and
#              bs1-verify --unlock says UNLOCK=attended; bs1-adopt's record
#              and files still there after the reboot (adopt-files-2.txt
#              against adopt-files-nodrive.txt); the passphrase in no file
#              of /etc, /root, /var/log or /boot
#
# bs1-adopt writes through the overlay: what it changes in / (not /home or
# /var/lib) would be in the overlay's tmpfs only, so on overlayroot it also
# writes those changes into the real root (/media/root-ro, remounted rw for
# that); the nodrive boot checks that its record and files lasted the
# reboot (docs/design/nitrux.md).
#
# This proves the install and bs1-adopt only, never a backup.
#
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR instead: a
# cool disk, as cmp-run.sh's "!" does, where a small host's RAM disk can't
# hold the install.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it
# isn't ../../stick's.  PORT (default 3043, which no other bootstrap
# rehearsal takes) must be free on 127.0.0.1; vm() checks it.
#
# Run it under `cmp-run.sh --reserve 9 10` with WEAR_TAG=nitrux:rehearse
# and DISK_DIR on /bkoscratch, on a host `pick-host --reserve 9 10` gives
# (estimates: QEMU's 8 GiB and its overhead; in WORK_DIR the stick's copy
# and the fake mybig512 holding a copy of the 2.8 GB ISO; the 40G qcow2,
# which the install grows to some 10 GiB, on DISK_DIR).  This script can't
# tell whether it runs under a reservation.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: nitrux-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-3043}                  # a default no other bootstrap rehearsal uses (2026-12-15); vm() checks it is free
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKONXTEST HOST=nxtest
TDEV=nvme0n1 SIZE=40G           # the target disk
ESPP=${TDEV}p1 ROOTP=${TDEV}p2 HOMEP=${TDEV}p3 VARP=${TDEV}p4 SWAPP=${TDEV}p5
# doAutopartition's layout on a 40 GiB disk of 512-byte sectors with more
# than 4 GiB of RAM (nitrux-bootstrap.sh's layout_plan): NUMBER START
# SECTORS NAME.  The swap is a tenth of the space after the ESP.
EXPECT_LAYOUT="1 4096 204800 ESP
2 208896 17321162 NX_ROOT
3 17530058 50457298 NX_HOME
4 67987356 7530940 NX_VAR_LIB
5 75518296 8367712 SWAP"
BIG=mybig512                   # bs1.conf's BACKUP_LABEL, as the Thinkpad's (thinkpad.conf)
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/nitrux
KD=$B/backshot1/keys
KVER=7.2.6-nitrux
F2FS_OPTS=compress_algorithm=zstd:6,compress_chksum,atgc,gc_merge,lazytime
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "nitrux-bootstrap-qemu: $*" >&2; exit 1; }
# grub_linux_check, the bootstrap's own judge of grub.cfg's linux lines
# (the rescue entry, 10_linux's, the Xe submenu's), run here on the guest's
# grub.cfg.
eval "$(sed -n '/^grub_linux_check() {$/,/^}$/p' "$HERE/nitrux-bootstrap.sh")"
declare -F grub_linux_check >/dev/null || die "no grub_linux_check in $HERE/nitrux-bootstrap.sh"
# Where the bootstrap moved Nitrux's dnscrypt-proxy (off avahi's port 5353).
for v in DNSCRYPT_TOML DNSCRYPT_DNSMASQ DNSCRYPT_PORT; do
    val=$(sed -n "s|^$v=\([A-Za-z0-9._/-]*\)\$|\1|p" "$HERE/nitrux-bootstrap.sh")
    [[ -n $val ]] || die "no $v= in $HERE/nitrux-bootstrap.sh"
    printf -v "$v" '%s' "$val"
done
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi hold xcheck"
# The record's fields as the rehearsal prints them (REC_FIELDS, run on the
# guest after sourcing /etc/backshot1/luks-unlock), and what bs1-adopt must
# have written (want_family_a, a pattern): family A, initramfs-tools, GRUB's
# reason first (lk_grub_luks puts it first, whatever else follows it).
REC_FIELDS='echo "family=$family generator=$generator volumes=$volumes reason=$reason"'
want_family_a() { echo '^family=A generator=initramfs-tools volumes=[^ ]* reason=GRUB asks for the passphrase of [^ ]+ before Linux: /boot is inside LUKS'; }
# want_crypttab UUID: a crypttab line as the installer left it (the fstab
# module's, the key file in it), which family A leaves alone.
want_crypttab() { printf '^luks-%s +UUID=%s +/crypto_keyfile.bin luks$\n' "$1" "$1"; }

[[ $IMG == /* && $ISO == /* ]] || die "TEST_IMG and ISO take absolute paths (cmp-run.sh runs this from ~/backotter-work)"
mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C nitrux-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@nitrux-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'nitrux-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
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
      -o HostKeyAlias=nitrux-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=nitrux-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).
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
    # QMP, for screendumps.
    rm -f "$W/qmp-$1.sock"
    # The port free, so another session's VM on this host is never reached.
    # SO_REUSEADDR: the last boot's TIME_WAIT sockets on the port (its ssh
    # sessions through the forward) are no conflict, as they are none to
    # QEMU's forward; a listening socket (another VM's forward) still is.
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$PORT" 2>/dev/null ||
        die "127.0.0.1:$PORT is taken (another session's VM?): give another PORT"
    ${wrap[@]+"${wrap[@]}"} qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none \
        -qmp "unix:$W/qmp-$1.sock,server,nowait" \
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
# gone and reaped, the screendumps stopped.
vm_kill() {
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
# unpass: the passphrase out of the console logs (console-boot.py doesn't
# echo it, but a stray echo would put it there).
# The passphrase is read from its file, never put on a command line.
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
# EFIVARS: efivarfs mounted, for efibootmgr.
EFIVARS='mountpoint -q /sys/firmware/efi/efivars || mount -t efivarfs efivarfs /sys/firmware/efi/efivars'

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
# The drive staged as mybig512 is (backshot1/README.md): the script and the
# ISO in backshot1/nitrux/, the keys in backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/nitrux-bootstrap.sh" "$P/nitrux-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
on backotter 'sudo -n efibootmgr' >"$W/efibootmgr-before.txt" 2>&1 || true
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/nitrux-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  nitrux-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^copy took|^layout: |^ +NX_ROOT (PBKDF|Memory)|^ +GRUB|^ +NVRAM: |^ +packages out: |^ +the image.s |^ +plymouth: |\.deb: [0-9]+ bytes|^ +firewalld: |^ +OpenRC: ' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "nitrux-bootstrap.sh ran to the end" grep -qx BKO-NITRUX-INSTALL-OK "$W/bootstrap.log"
check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "the bootstrap's layout is the one expected on this disk" \
    test "$(sed -n 's/^layout: p\([0-9]*\) start=\([0-9]*\) size=\([0-9]*\) name=\(.*\)$/\1 \2 \3 \4/p' "$W/bootstrap.log")" = "$EXPECT_LAYOUT"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|/dev/mapper/luks-'"
check "no LUKS mapping is left open" on backotter "! ls /dev/mapper | grep -q '^luks-'"
check "nothing of the bootstrap's /run/bko-nitrux is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-nitrux' && ! test -e /run/bko-nitrux"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-nitrux /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-nitrux|filesystem.squashfs\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "grub-install made one NVRAM entry, Nitrux, for \\EFI\\Nitrux\\" \
    sh -c "test \"\$(grep -cE '^Boot[0-9A-F]{4}\*? +Nitrux\b' '$W/efibootmgr-rescue.txt')\" = 1 &&
           grep -E '^Boot[0-9A-F]{4}\*? +Nitrux\b' '$W/efibootmgr-rescue.txt' | grep -qiE 'EFI.Nitrux.(grubx64|shimx64)\.efi' &&
           test \"\$((\$(grep -cE '^Boot[0-9A-F]{4}' '$W/efibootmgr-before.txt') + 1))\" = \"\$(grep -cE '^Boot[0-9A-F]{4}' '$W/efibootmgr-rescue.txt')\""
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/crypttab /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/ssh/ssh_host_* /root/.ssh/authorized_keys /etc/backshot1/luks-unlock /etc/elogind/sleep.conf.d/* /etc/firewalld/zones/public.xml /boot/initrd.img-* 2>&1; ls -l /etc/runlevels/default/ 2>&1'
uuid=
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
    check "bs1-adopt passes (under OpenRC, on the overlay root)" test "$rc" = 0
    on root 'sshd -T | grep -i "^permitrootlogin"' >"$W/$n-sshd.txt" 2>&1 || true
    check "sshd -T: permitrootlogin prohibit-password/without-password (root by key only)" grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/$n-sshd.txt"
    on root ". /etc/backshot1/luks-unlock && $REC_FIELDS" >"$W/luks-record.txt" 2>&1 || true
    cat "$W/luks-record.txt"
    check "the record: family A (attended), initramfs-tools, GRUB's reason first" grep -qE "$(want_family_a)" "$W/luks-record.txt"
    on root 'cat /etc/crypttab' >"$W/crypttab.adopted" 2>&1 || true
    check "crypttab as the installer left it: its four lines luks-<UUID> UUID=<UUID> /crypto_keyfile.bin luks" \
        sh -c 'cmp -s "$1" "$2" && test "$(grep -cv "^#" "$2")" = 4 && test "$(grep -v "^#" "$2" | grep -cE "^luks-([0-9a-f-]{36}) +UUID=\\1 +/crypto_keyfile.bin luks$")" = 4 &&
               grep -v "^#" "$2" | head -n 1 | grep -qE "$3"' sh \
            "$W/crypttab.installed" "$W/crypttab.adopted" "$(want_crypttab "$uuid")"
    on root "$ADOPT_FILES" >"$W/adopt-files.txt" || true
    set +e
    on root "sh $BS1/bs1-adopt" >"$W/adopt-2.log" 2>&1
    rc=$?
    set -e
    on root "$ADOPT_FILES" >"$W/adopt-files-2.txt" || true
    check "a second bs1-adopt passes and changes nothing" sh -c "test $rc = 0 && cmp -s '$W/adopt-files.txt' '$W/adopt-files-2.txt'"
    check "the passphrase is in neither adopt log" sh -c "! grep -qaF -f '$PASS' '$W/adopt.log' '$W/adopt-2.log'"
    check "ssh still answers after bs1-adopt (its restart under OpenRC)" on root true
}

# booted NAME: a boot's checks (facts in WORK_DIR/NAME-facts.txt).
booted() {
    local n=$1 cur
    on root "$EFIVARS; efibootmgr -v | grep -Ev '^ +(dp|data):'; findmnt -R /; cat /etc/crypttab /proc/cmdline; cat /proc/1/comm;
             rc-status default 2>&1" >"$W/$n-facts.txt" 2>&1 || true
    check "PID 1 is init, OpenRC's default runlevel" on root 'test "$(cat /proc/1/comm)" = init && test "$(rc-status -r)" = default'
    check "/ is an overlay (overlayroot) over /media/root-ro, the XFS on /dev/mapper/luks-$uuid" \
        on root "test \"\$(findmnt -no FSTYPE /)\" = overlay && findmnt -no OPTIONS / | tr , '\n' | grep -qx 'lowerdir=/media/root-ro' &&
                 test \"\$(findmnt -no SOURCE,FSTYPE /media/root-ro | tr -s ' ')\" = '/dev/mapper/luks-$uuid xfs'"
    check "GRUB asked for the passphrase on the console, once" test "$(grep -aciE 'enter passphrase for' "$W/console-$n.log")" = 1
    check "the initramfs asked for nothing (the key file opened / and the swap)" sh -c "! grep -aqiE 'please unlock disk' '$W/console-$n.log'"
    cur=$(on root "$EFIVARS; efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, \\EFI\\Nitrux\\" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qiE 'EFI.Nitrux.(grubx64|shimx64)\.efi'"
    check "OpenRC started ssh and avahi-daemon" services_up
    check "UDP 5353 is avahi-daemon's alone; dnscrypt-proxy's toml and dnsmasq's drop-in say port $DNSCRYPT_PORT" mdns_port_ok
    avahi_diag "$n"
}
# services_up: ssh's and avahi-daemon's rc-service status; both printed
# when either isn't started.
services_up() {
    on root 'rc-service ssh status >/dev/null 2>&1 && rc-service avahi-daemon status >/dev/null 2>&1' && return 0
    on root 'for s in ssh avahi-daemon; do echo "rc-service $s status:"; rc-service $s status 2>&1; done' 2>&1 | sed 's/^/    /' || true
    return 1
}
# mdns_port_ok: every UDP socket on port 5353 (ss -ulpn, printed) is
# avahi-daemon's, and there is one; dnscrypt-proxy's toml listens on
# 127.0.0.1 and [::1] port DNSCRYPT_PORT and the dnsmasq drop-in forwards
# there, neither naming 5353 (rehearsal 5: dnscrypt-proxy held 5353).
mdns_port_ok() {
    local u c
    u=$(on root "ss -Hulpn 'sport = :5353'") || return 1
    c=$(on root "cat /$DNSCRYPT_TOML /$DNSCRYPT_DNSMASQ") || return 1
    sed 's/^/    udp 5353: /' <<<"$u"
    [[ -n $u ]] && ! grep -qv '"avahi-daemon"' <<<"$u" &&
        grep -qxF "listen_addresses = ['127.0.0.1:$DNSCRYPT_PORT', '[::1]:$DNSCRYPT_PORT']" <<<"$c" &&
        [[ $(grep -cxE "server=(127\.0\.0\.1|::1)#$DNSCRYPT_PORT" <<<"$c") == 2 ]] &&
        ! grep -vE '^[[:space:]]*#' <<<"$c" | grep -q 5353
}
# avahi_diag NAME: why avahi-daemon does or doesn't run (WORK_DIR/NAME-avahi.txt,
# and the log when it doesn't): its user, its runtime and D-Bus's
# directories, its configuration's check, a foreground start as its service
# runs it and one as root without its chroot (each under timeout: only that
# process is stopped), its D-Bus policy and AppArmor profile, rc.log and
# messages; who holds port 5353 (ss, and /proc/net/udp{,6}'s socket inodes
# to the processes' fds and command lines), whether the host name.local
# resolves, dnscrypt-proxy's listen and dnsmasq's server lines.
avahi_diag() {
    on root 'q() { echo "--- $*"; }
        q id avahi; id avahi; getent group avahi netdev
        q ls -ld /run/avahi-daemon /run/dbus; ls -ld /run/avahi-daemon /run/dbus /run/dbus/system_bus_socket 2>&1
        q rc-service avahi-daemon status; rc-service avahi-daemon status 2>&1
        q avahi-daemon --check; avahi-daemon --check; echo "exit $?"
        o=/run/bko-avahi-diag.txt
        q avahi-daemon --debug, as the service runs it; timeout 8 avahi-daemon --debug >$o 2>&1; echo "exit $? (124: still running after 8 s)"; head -n 40 $o
        q avahi-daemon --no-drop-root --no-chroot --debug; timeout 8 avahi-daemon --no-drop-root --no-chroot --debug >$o 2>&1; echo "exit $?"; head -n 40 $o; rm -f $o
        q its D-Bus name, policy and AppArmor profile
        dbus-send --system --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.ListNames 2>&1 | grep -iE "avahi|error" || echo "(no Avahi name on the system bus)"
        ls -l /usr/share/dbus-1/system.d/avahi-dbus.conf /etc/dbus-1/system.d/avahi-dbus.conf /etc/apparmor.d/usr.sbin.avahi-daemon 2>&1
        aa-status 2>/dev/null | grep -i avahi || echo "(aa-status names no avahi profile)"
        grep -vE "^[[:space:]]*(#|$)" /etc/avahi/avahi-daemon.conf 2>&1
        head -n 3 /etc/init.d/avahi-daemon
        q /var/log/rc.log, messages; tail -n 25 /var/log/rc.log 2>&1; grep -iE "avahi|dbus" /var/log/messages 2>&1 | tail -n 25
        q port 5353 UDP and TCP, port '"$DNSCRYPT_PORT"' UDP; ss -ulpn "sport = :5353" 2>&1; ss -tlpn "sport = :5353" 2>&1; ss -ulpn "sport = :'"$DNSCRYPT_PORT"'" 2>&1
        q /proc/net/udp and udp6: port 5353 sockets and the processes holding them
        for f in /proc/net/udp /proc/net/udp6; do
            awk "NR > 1 && \$2 ~ /:14E9\$/ { print \$2, \$10 }" $f | while read -r a i; do
                echo "$f $a inode $i:"
                for p in /proc/[0-9]*; do ls -l $p/fd 2>/dev/null | grep -qF "socket:[$i]" && echo "  pid ${p#/proc/}: $(tr "\0" " " <$p/cmdline)"; done
            done
        done
        q the host name in .local; h=$(hostname); timeout 10 getent hosts "$h.local" || echo "(getent hosts $h.local: nothing; nsswitch $(grep "^hosts:" /etc/nsswitch.conf))"
        q dnscrypt-proxy and dnsmasq; grep -E "^listen_addresses" '"/$DNSCRYPT_TOML"' 2>&1; grep -E "^server=" '"/$DNSCRYPT_DNSMASQ"' 2>&1; rc-service dnscrypt-proxy status 2>&1' >"$W/$1-avahi.txt" 2>&1 || true
    if ! on root 'rc-service avahi-daemon status >/dev/null 2>&1'; then
        echo "  avahi-daemon isn't started: what $1-avahi.txt shows"
        sed 's/^/    /' "$W/$1-avahi.txt"
    fi
}
# no_ssh NAME: why a boot's SSH never answered, as far as the serial console
# tells.
no_ssh() {
    if grep -qaiE 'please unlock disk' "$W/console-$1.log"; then
        echo "the initramfs asked for a passphrase too (the key file didn't open the volume?)"
    elif grep -qaiE 'error: .*(out of memory|argon|invalid passphrase|access denied)' "$W/console-$1.log"; then
        echo "GRUB failed to open NX_ROOT: $(grep -aiE 'error: ' "$W/console-$1.log" | tail -n 1 | tr -d '\r')"
    elif grep -qaiE 'enter passphrase for' "$W/console-$1.log"; then
        echo "GRUB asked (and was typed to), then nothing on the console: did GRUB derive the argon2id key, or Linux stop before OpenRC's sshd?"
    else
        echo "GRUB never asked (did the firmware boot \\EFI\\Nitrux\\?)"
    fi
}
# unverified: docs/design/nitrux.md's "Unverified" items, each with what
# this boot shows of it (into WORK_DIR/unverified.txt and the log).
unverified() {
    on root 'q() { echo "--- $1"; }
        q "1. partition sizes, swap encryption, the ESP"
        lsblk -o NAME,START,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE /dev/'"$TDEV"'; swapon --show
        q "2. LUKS: slots and PBKDFs, GRUB and Argon2id, the key file, mapper names, dmcrypt versus crypttab"
        for p in '"$ROOTP $HOMEP $VARP $SWAPP"'; do echo "$p:"; cryptsetup luksDump /dev/$p | grep -E "^(Version|UUID):|^ +[0-9]+: luks2|^\s+(PBKDF|Memory|Threads|Time cost):"; done
        ls -l /crypto_keyfile.bin /media/root-ro/crypto_keyfile.bin 2>&1; ls /dev/mapper
        grep -v "^#" /etc/crypttab; grep -E "^(target|source|key)=" /etc/conf.d/dmcrypt
        q "3. the EFI directory, the NVRAM entry"
        find /boot/efi -type f | sort; efibootmgr | grep -E "^Boot(Current|Order)|Nitrux"
        q "4. ro on the kernel line; overlayroot"
        cat /proc/cmdline; grep -cE "^\s*linux\s.*\sro(\s|$)" /boot/grub/grub.cfg; findmnt -no SOURCE,FSTYPE,OPTIONS / /media/root-ro
        q "5. sshd (BackShot1 installs it: the image has none)"
        command -v sshd; ls -l /etc/init.d/ssh
        q "6. os-release"
        grep -E "^(NAME|ID|VERSION_ID|BUILD_ID|VARIANT_ID)=" /etc/os-release
        q "7. f2fs features, compression"
        for m in /home /var/lib; do s=$(findmnt -no SOURCE $m); d=$(basename "$(readlink -f "$s")"); echo "$m $s ($d): $(cat /sys/fs/f2fs/$d/features 2>/dev/null)"; findmnt -no OPTIONS $m; done
        q "8. the ESP and the other mounts under the overlay"
        findmnt -rno TARGET,SOURCE,FSTYPE -t xfs,f2fs,vfat,overlay,tmpfs,swap | grep -vE "^/(dev|run|sys|proc)"
        q "9. a NUTS run in progress (not this rehearsal'"'"'s)"
        ls -ld /home/.nuts 2>&1
        q "10. a non-interactive Calamares (not this rehearsal'"'"'s: the bootstrap replays it)"' >"$W/unverified.txt" 2>&1 || true
    echo "== the Unverified items of docs/design/nitrux.md, as this boot shows them (unverified.txt)"
    sed 's/^/    /' "$W/unverified.txt"
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    echo "== nitrux: the disk and $BIG, from NVRAM, the passphrase typed at GRUB only"
    vm nitrux drive typed
    shots nitrux 30 60 90 150 240 400 700
    # GRUB derives the argon2id key on one core: allow it time.
    if wait_ssh root 1500; then
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        uuid=$(on root "cryptsetup luksUUID /dev/$ROOTP" || true)
        booted nitrux
        on root 'cat /etc/os-release; hostname; findmnt -R /; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE; swapon --show;
                 cat /etc/fstab /etc/crypttab; tail -n 12 /etc/conf.d/dmcrypt; ls -la /boot /crypto_keyfile.bin; find /boot/efi -type f | sort;
                 grep -E "^GRUB_" /etc/default/grub; grep -E "^\s*(menuentry|submenu|cryptomount|linux) " /boot/grub/grub.cfg; cat /proc/cmdline;
                 lsinitramfs /boot/initrd.img-* | grep -E "crypt|keyfile|overlayroot" | head -n 20; id tester; cat /etc/greetd/config.toml;
                 rc-status default' >"$W/nitrux-facts-2.txt" 2>&1 || true
        cat "$W/nitrux-facts-2.txt" >>"$W/nitrux-facts.txt"
        check "os-release says Nitrux 7.0.0" on root 'grep -qxE "ID=\"?nitrux\"?" /etc/os-release && grep -qxE "VERSION_ID=\"?7\.0\.0\"?" /etc/os-release'
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        layout=$(on root "for l in \$(seq 1 6); do test -e /dev/${TDEV}p\$l || continue; echo \$l \$(cat /sys/class/block/${TDEV}p\$l/start /sys/class/block/${TDEV}p\$l/size) \$(lsblk -dno PARTLABEL /dev/${TDEV}p\$l); done" || true)
        types=$(on root "for p in $ESPP $ROOTP $HOMEP $VARP $SWAPP; do lsblk -dno PARTTYPE /dev/\$p; done | paste -sd ' ' -" || true)
        check "the partitions are the expected layout (start, size, GPT name), the ESP typed ESP and the rest Linux filesystem" \
            sh -c 'test "$1" = "$2" && test "$3" = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b$(printf " %s" 0fc63daf-8483-4772-8e79-3d69d8477de4 0fc63daf-8483-4772-8e79-3d69d8477de4 0fc63daf-8483-4772-8e79-3d69d8477de4 0fc63daf-8483-4772-8e79-3d69d8477de4)"' sh \
            "$layout" "$EXPECT_LAYOUT" "$types"
        check "each of p2 to p5 is LUKS2 with two key slots, both argon2id; the key file opens it" \
            on root "for p in $ROOTP $HOMEP $VARP $SWAPP; do d=/dev/\$p; test \"\$(cryptsetup luksDump \$d | sed -n 's/^Version:\s*//p')\" = 2 &&
                     test \"\$(cryptsetup luksDump \$d | grep -cE '^\s+[0-9]+: luks2')\" = 2 &&
                     test \"\$(cryptsetup luksDump \$d | sed -n 's/^\s*PBKDF:\s*//p' | sort -u)\" = argon2id &&
                     cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin \$d || exit 1; done"
        check "the file systems: NX_ROOT xfs, NX_HOME and NX_VAR_LIB f2fs, swap (label swap), each in luks-<its UUID>; the ESP vfat with no label" \
            on root "m() { echo /dev/mapper/luks-\$(cryptsetup luksUUID /dev/\$1); };
                     test \"\$(blkid -s TYPE -o value \$(m $ROOTP)).\$(blkid -s LABEL -o value \$(m $ROOTP))\" = xfs.NX_ROOT &&
                     test \"\$(blkid -s TYPE -o value \$(m $HOMEP)).\$(blkid -s LABEL -o value \$(m $HOMEP))\" = f2fs.NX_HOME &&
                     test \"\$(blkid -s TYPE -o value \$(m $VARP)).\$(blkid -s LABEL -o value \$(m $VARP))\" = f2fs.NX_VAR_LIB &&
                     test \"\$(blkid -s TYPE -o value \$(m $SWAPP)).\$(blkid -s LABEL -o value \$(m $SWAPP))\" = swap.swap &&
                     test \"\$(blkid -s TYPE -o value /dev/$ESPP)\" = vfat && test -z \"\$(blkid -s LABEL -o value /dev/$ESPP)\""
        check "mounted: /home and /var/lib f2fs on their luks-<UUID> (zstd), the ESP at /boot/efi, the swap on luks-<SWAP>" \
            on root "m() { echo /dev/mapper/luks-\$(cryptsetup luksUUID /dev/\$1); };
                     test \"\$(findmnt -no SOURCE,FSTYPE /home | tr -s ' ')\" = \"\$(m $HOMEP) f2fs\" &&
                     test \"\$(findmnt -no SOURCE,FSTYPE /var/lib | tr -s ' ')\" = \"\$(m $VARP) f2fs\" &&
                     findmnt -no OPTIONS /home | grep -q compress_algorithm=zstd &&
                     test \"\$(findmnt -no SOURCE,FSTYPE /boot/efi | tr -s ' ')\" = '/dev/$ESPP vfat' &&
                     test \"\$(swapon --show=NAME --noheadings | xargs -r readlink -f)\" = \"\$(readlink -f \$(m $SWAPP))\""
        # The installer's /etc/fstab is the real root's (/media/root-ro);
        # / has overlayroot's rewrite of it.
        check "the installer's fstab (/media/root-ro/etc/fstab): the ESP (umask=0077, 2), / xfs (defaults,inode64,discard, 1), /home and /var/lib f2fs (2), the swap, /tmp a tmpfs (NVMe: an SSD), its only lines" \
            on root "m() { echo /dev/mapper/luks-\$(cryptsetup luksUUID /dev/\$1); }; f=\$(grep -v '^#' /media/root-ro/etc/fstab | tr -s ' ');
                     test \"\$f\" = \"UUID=\$(blkid -s UUID -o value /dev/$ESPP) /boot/efi vfat umask=0077 0 2
\$(m $ROOTP) / xfs defaults,inode64,discard 0 1
\$(m $HOMEP) /home f2fs defaults,$F2FS_OPTS 0 2
\$(m $VARP) /var/lib f2fs defaults,$F2FS_OPTS 0 2
\$(m $SWAPP) swap swap defaults 0 0
tmpfs /tmp tmpfs defaults,noatime,mode=1777 0 0\""
        check "overlayroot's /etc/fstab: / the overlay over /media/root-ro (its xfs line commented, ro,noauto), the ESP fs-unsupported, /tmp fs-virtual, the rest as installed" \
            on root "m() { echo /dev/mapper/luks-\$(cryptsetup luksUUID /dev/\$1); }; f=\$(grep -v '^#' /etc/fstab | tr -s ' ');
                     grep -qx \"#\$(m $ROOTP) /media/root-ro/ xfs ro,defaults,inode64,discard,noauto 0 1\" /etc/fstab &&
                     grep -q '^# *This fstab is for overlayroot' /etc/fstab &&
                     test \"\$f\" = \"UUID=\$(blkid -s UUID -o value /dev/$ESPP) /boot/efi vfat umask=0077 0 2 # overlayroot:fs-unsupported
/media/root-ro/ / overlay lowerdir=/media/root-ro/,upperdir=/media/root-rw/overlay/ 0 1
\$(m $HOMEP) /home f2fs defaults,$F2FS_OPTS 0 2
\$(m $VARP) /var/lib f2fs defaults,$F2FS_OPTS 0 2
\$(m $SWAPP) swap swap defaults 0 0
tmpfs /tmp tmpfs defaults,noatime,mode=1777 0 0 # overlayroot:fs-virtual\""
        check "crypttab: luks-<UUID> UUID=<UUID> /crypto_keyfile.bin luks for /, /home, /var/lib and the swap, in that order; the key file 600, 2048 bytes" \
            on root "test \"\$(grep -v '^#' /etc/crypttab | awk '{ print \$1, \$2, \$3, \$4 }')\" = \"\$(for p in $ROOTP $HOMEP $VARP $SWAPP; do u=\$(cryptsetup luksUUID /dev/\$p); echo luks-\$u UUID=\$u /crypto_keyfile.bin luks; done)\" &&
                     test \"\$(stat -c %a.%s /media/root-ro/crypto_keyfile.bin)\" = 600.2048"
        check "/etc/conf.d/dmcrypt ends with /home's and /var/lib's targets (source by UUID, the key file)" \
            on root "test \"\$(grep -E '^(target|source|key)=' /etc/conf.d/dmcrypt | tail -n 6)\" = \"\$(for p in $HOMEP $VARP; do u=\$(cryptsetup luksUUID /dev/\$p); printf 'target=luks-%s\nsource=/dev/disk/by-uuid/%s\nkey=/crypto_keyfile.bin\n' \$u \$u; done)\""
        # grub.cfg's linux lines, each judged and printed: overlayroot on
        # all but the rescue entry (exactly one, nx_rescue=1,
        # root=LABEL=NX_ROOT), grubcfg's cryptdevice=, root= and resume= on
        # 10_linux's, no ro anywhere.
        swapu=$(on root "cryptsetup luksUUID /dev/$SWAPP" || true)
        on root 'cat /boot/grub/grub.cfg' >"$W/grub.cfg" 2>/dev/null || : >"$W/grub.cfg"
        check "grub.cfg's linux lines: overlayroot=tmpfs:swap=1,recurse=0 on all but the one rescue entry (nx_rescue=1, root=LABEL=NX_ROOT), cryptdevice=, root= and resume= on 10_linux's, no ro (grub.cfg)" \
            grub_linux_check "$W/grub.cfg" "$KVER" "$uuid" "luks-$uuid" "luks-$swapu"
        check "/proc/cmdline: overlayroot=tmpfs:swap=1,recurse=0, cryptdevice= and root= for NX_ROOT, resume= for the swap, no ro" \
            on root "u=$uuid; s=\$(cryptsetup luksUUID /dev/$SWAPP); k=\" \$(cat /proc/cmdline) \";
                     case \$k in *' overlayroot=tmpfs:swap=1,recurse=0 '*) ;; *) exit 1 ;; esac
                     case \$k in *\" cryptdevice=UUID=\$u:luks-\$u \"*) ;; *) exit 1 ;; esac
                     case \$k in *\" root=/dev/mapper/luks-\$u \"*) ;; *) exit 1 ;; esac
                     case \$k in *\" resume=/dev/mapper/luks-\$s \"*) ;; *) exit 1 ;; esac
                     case \$k in *' ro '*) exit 1 ;; esac"
        check "GRUB: GRUB_ENABLE_CRYPTODISK=y, GRUB_DISTRIBUTOR 'Nitrux', cryptomount, no os-prober entry" \
            on root "grep -qx GRUB_ENABLE_CRYPTODISK=y /etc/default/grub && grep -qxE \"GRUB_DISTRIBUTOR=['\\\"]?Nitrux['\\\"]?\" /etc/default/grub &&
                     grep -qE '^\s*cryptomount -u ' /boot/grub/grub.cfg && ! grep -q '(on /dev/' /boot/grub/grub.cfg"
        check "the initramfs: cryptroot's crypttab, the key file (encrypt_hook), overlayroot; mode 600" \
            on root "f=/boot/initrd.img-$KVER && test \"\$(stat -c %a \$f)\" = 600 && l=\$(lsinitramfs \$f) &&
                     grep -qE '^(\./)?cryptroot/crypttab\$' <<<\"\$l\" && grep -qE '^(\./)?crypto_keyfile\.bin\$' <<<\"\$l\" && grep -q overlayroot <<<\"\$l\""
        check "no installer left: no calamares, no casper, no live user nitrux, no dpkg database (undebianize)" \
            on root '! command -v calamares >/dev/null && ! getent passwd nitrux >/dev/null && test ! -e /var/lib/dpkg/status &&
                     test ! -e /usr/share/calamares/settings.conf && test ! -e /etc/calamares/settings.conf'
        check "the user tester (sudo, zsh); its password in /root/tester-password (600), yescrypt; root locked" \
            on root 'id -nG tester | tr " " "\n" | grep -qx sudo && test "$(getent passwd tester | cut -d: -f7)" = /bin/zsh &&
                     test "$(stat -c %a /root/tester-password)" = 600 &&
                     case $(getent shadow tester | cut -d: -f2) in "\$y\$"*) ;; *) exit 1 ;; esac &&
                     case $(getent shadow root | cut -d: -f2) in "*"|"!"*) ;; *) exit 1 ;; esac'
        check "greetd: vt 7, the greeter user _greetd, greetd-hyprland" \
            on root 'c=/etc/greetd/config.toml && grep -qE "^ *vt *= *7\$" $c && grep -qE "^ *user *= *\"_greetd\"" $c &&
                     grep -qF "command = \"greetd-hyprland --config /var/lib/greetd/.config/hypr/hyprland.lua\"" $c'
        check "firewalld's zone public lets ssh in" \
            on root 'z=/etc/firewalld/zones/public.xml; test -f $z || z=/usr/lib/firewalld/zones/public.xml;
                     grep -qE "<port +port=\"22\" +protocol=\"tcp\"|<service +name=\"ssh\"" $z'
        check "the passphrase is in no file of /etc, /root or /boot" no_leak /etc /root /boot
        unverified
        echo "== nitrux: BackShot1's bs1-adopt, twice"
        adopt nitrux
        on root "umount $B" || true
        vm_off root 'poweroff'
    else
        echo "  FAIL  the installed disk never answered on SSH (console-nitrux.log, screen-nitrux-*.png): $(no_ssh nitrux)"
        fails+=(nitrux-boot)
    fi
    vm_kill
    unpass
fi

if ((${#fails[@]} == 0)); then
    echo "== nitrux-nodrive: the disk alone, the passphrase typed at GRUB only"
    t0=$SECONDS
    vm nitrux-nodrive - typed
    shots nitrux-nodrive 30 60 90 150 240 400
    if wait_ssh root 1500; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed at GRUB"
        booted nitrux-nodrive
        on root 'mkdir -p -m 700 /run/bs1-check' || true
        timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/ || true
        on root 'bash /run/bs1-check/bs1-verify --unlock' >"$W/unlock-nodrive.txt" 2>&1 || true
        cat "$W/unlock-nodrive.txt"
        check "bs1-verify --unlock: UNLOCK=attended" grep -qx UNLOCK=attended "$W/unlock-nodrive.txt"
        # bs1-adopt wrote through the overlay into the real root: after this
        # reboot (a fresh tmpfs upper) its record and files are still there,
        # as they were after its second run, and in the real root itself.
        on root ". /etc/backshot1/luks-unlock && $REC_FIELDS" >"$W/luks-record-nodrive.txt" 2>&1 || true
        cat "$W/luks-record-nodrive.txt"
        check "after the reboot, bs1-adopt's record is still there: family A (attended), initramfs-tools, GRUB's reason first" \
            grep -qE "$(want_family_a)" "$W/luks-record-nodrive.txt"
        on root "$ADOPT_FILES" >"$W/adopt-files-nodrive.txt" || true
        check "after the reboot, bs1-adopt's files are as it left them (adopt-files-2.txt, adopt-files-nodrive.txt)" \
            cmp -s "$W/adopt-files-2.txt" "$W/adopt-files-nodrive.txt"
        check "bs1-adopt's record and sleep drop-in are in the real root (/media/root-ro)" \
            on root 'test -s /media/root-ro/etc/backshot1/luks-unlock && test -s /media/root-ro/etc/elogind/sleep.conf.d/90-backshot1.conf'
        diff "$W/adopt-files-2.txt" "$W/adopt-files-nodrive.txt" | sed 's/^/    /' || true
        check "the passphrase is in no file of /etc, /root, /var/log or /boot" no_leak /etc /root /var/log /boot
        vm_off root 'poweroff'
    else
        echo "  FAIL  the disk alone never answered on SSH with the passphrase typed (console-nitrux-nodrive.log, screen-nitrux-nodrive-*.png): $(no_ssh nitrux-nodrive)"
        fails+=(nitrux-nodrive-boot)
    fi
    vm_kill
    unpass
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
