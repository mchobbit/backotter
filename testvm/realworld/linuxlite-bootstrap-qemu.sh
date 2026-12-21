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
# labelled mybig512, as the A100's was), OVMF's variables, keys, console
# logs, screendumps.  The testbeds' drive is now their stick's own ext4
# partition 4 (bs1-a100, bs1-x13, bs1-g3); for the install that only moves
# ISO and KEYS_DIR, which the script is given, and Linux Lite's boots never
# read the drive (family A), so the fake mybig512 stays, as in the other
# bootstraps' rehearsals.  The drive is staged over SSH as mybig512 is: the ISO
# and the script in backshot1/linuxlite/, the keys in backshot1/keys/ with a
# fresh disk-passphrase (24 lower-case letters and digits, which QEMU's
# sendkey names as themselves and GRUB's serial terminal takes as typed; no
# final newline, as BackShot1 keeps it).  The firmware is OVMF's Secure Boot
# build with an empty store, so Secure Boot is off but supported, as on the
# A100 (Linux Lite's kernel is unsigned: it needs Secure Boot off).
# 8 GiB of RAM, as the A100 has.  Four boots:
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
#            finished with no failed unit but the image's own
#            user@<lightdm's UID> (KNOWN_FAILED), and the installer's layout: p1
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
#            KEYMAP=); the locale (LANG en_US, LC_* fr_FR, LANGUAGE
#            en_US:en, both built); LightDM (xfce, no autologin) enabled, the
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
# unit (but the image's own), / on /dev/mapper/luks-<UUID>, GRUB asked on the
# console, and the firmware booted its NVMe entry.  Keys typed after the
# volumes opened land in LightDM's greeter (a failed login, logged without
# the text).  Every booted boot leaves its warnings (journalctl -b -p
# warning, the last 400 lines) and its failed units' status in WORK_DIR, and
# a failed check prints what it found ("found:" lines; never the passphrase,
# a key or a password hash).
#
# The caller runs it under a reservation (docs/design/linuxlite.md,
# "Rehearsal"): it cannot tell.  DISK_DIR=DIR (the run's own) puts the NVMe
# disk's image in DIR instead: a cool disk, where a small host's RAM disk
# can't hold the install.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it
# isn't ../../stick's.  PORT defaults to 2986, which no other bootstrap
# rehearsal uses; vm() stops if it is taken.
#
# LINUXLITE_GUEST=NAME, for testvm/make-linuxlite.sh (a rehearsal never sets
# it), installs the HoltTest guest NAME: the rescue boot as above, its checks
# made, with the host name NAME and OVMF without Secure Boot (vm-run
# --no-secure-boot's OVMF_CODE_4M.fd, plain q35, on the same variable store);
# the disk stays the rehearsal's 40 GiB NVMe with serial BKOLLTEST (the
# testbeds' bus, and the guest's: vm-run --disk-bus nvme, which ht1.sh knows),
# so the layout, the names (nvme0n1p1-p3) and every check stay as they are.
# Then the linuxlite boot alone (the disk only, typed at GRUB and twice on
# the keyboard), its checks made, and, in BackShot1's adopt's place, the
# script LINUXLITE_GUEST_SETUP=FILE run as root on it (bash -s, its output in
# WORK_DIR/guest-setup.log), which makes the later boots ask the initramfs's
# two prompts on the serial console.  No drive or nodrive boot.  Prints
# INSTALLED in PASS's place; WORK_DIR/keys (id_ed25519, disk-passphrase) and
# DISK_DIR/internal.qcow2 are then the guest's.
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
GUEST=${LINUXLITE_GUEST:-}      # a guest's install (above)
if [[ -n $GUEST ]]; then
    [[ -n ${LINUXLITE_GUEST_SETUP:-} && -s $LINUXLITE_GUEST_SETUP ]] ||
        { echo "linuxlite-bootstrap-qemu: LINUXLITE_GUEST needs LINUXLITE_GUEST_SETUP, the guest's setup script" >&2; exit 2; }
    HOST=$GUEST
fi
BIG=mybig512                   # bs1.conf's BACKUP_LABEL, as the A100's was
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/linuxlite
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "linuxlite-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# found SHOW: what a failed check found, so a failure needs no disk
# forensics.  SHOW is a command run as root on the guest, or, with a leading
# "@", here (bash -c); at most 30 lines, indented, any line holding the
# passphrase dropped.  SHOWs print values, never a key or a password hash.
found() {
    local s=$1
    { if [[ $s == @* ]]; then bash -c "${s#@}"; else ON_TIMEOUT=120 on root "$s"; fi; } 2>&1 |
        grep -avF -f "$PASS" | head -n 30 | sed 's/^/        found: /' || true
}
# checkv NAME SHOW CMD...: check, and when it fails, found SHOW.
checkv() {
    local name=$1 show=$2; shift 2
    if "$@"; then echo "  ok    $name"; else echo "  FAIL  $name"; fails+=("$name"); found "$show"; fi
}
# KNOWN_FAILED (run as root on the guest): the one failed unit the image
# itself makes on every boot (docs/design/linuxlite.md, "Verified facts about
# the image"; run 3), printed as `systemctl --failed --plain --no-legend`
# prints it, and only while its cause holds: LightDM's greeter user lightdm
# says "x" in /etc/passwd and the image has no /etc/shadow, so when logind
# starts the greeter's user@<lightdm's UID>.service, common-account's
# pam_unix finds no shadow entry for lightdm (nss-systemd makes one for root
# and nobody only), its helper unix_chkpwd says "could not obtain user info
# (lightdm)", and systemd-user's PAM session is refused; the journal must say
# both.  Any other failed unit, or this one for another reason, still fails
# the boot.
KNOWN_FAILED='u=$(id -u lightdm) && test "$(getent passwd lightdm | cut -d: -f2)" = x && test ! -e /etc/shadow &&
    journalctl -b -o cat -t unix_chkpwd | grep -qx "could not obtain user info (lightdm)" &&
    journalctl -b -o cat | grep -qx "user@$u.service: Failed to set up PAM session: Operation not permitted" &&
    echo "user@$u.service loaded failed failed User Manager for UID $u"'
# other_failed FAILED KNOWN: FAILED's lines (systemctl --failed's) but those
# exactly in KNOWN.
other_failed() { grep -vxF -f "$2" "$1" || true; }
# want_locale_conf: /etc/locale.conf (and so /etc/default/locale, the
# image's link to it) as the installer leaves it: localecfg's LANG and the
# nine LC_* in key order, then the LANGUAGE chain that Linux Lite's
# calamares-write-language-chain.sh (shellprocess) appends, from LANG.
want_locale_conf() {
    local k
    echo LANG=en_US.UTF-8
    for k in LC_ADDRESS LC_IDENTIFICATION LC_MEASUREMENT LC_MONETARY LC_NAME LC_NUMERIC LC_PAPER LC_TELEPHONE LC_TIME; do
        echo "$k=fr_FR.UTF-8"
    done
    echo LANGUAGE=en_US:en
}
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi hold xcheck zimaos"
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
rm -rf "$K"; mkdir -m 700 "$K"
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
    # the A100).
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    # A guest's: vm-run --no-secure-boot's firmware (its NVMe disk as here).
    if [[ -n ${GUEST:-} ]]; then
        fw=(-machine q35 -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd")
    fi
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
uuid="" suuid=""
# adopt NAME: BackShot1 staged on the drive, as `backshot1 stage` does on
# mybig512 (the keys are there already, from the rescue boot), then
# bs1-adopt twice.
adopt() {
    local n=$1 names=() rc x f0=${#fails[@]}
    on root 'cat /etc/crypttab' >"$W/crypttab.installed" 2>&1 || true
    checkv "the drive mounts on the installed system" "findmnt $B; lsblk -o NAME,LABEL,FSTYPE,SIZE" on root "$MOUNT_BIG && mkdir -p $BS1/bin $BS1/runs"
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
    checkv "bs1-adopt passes" "@echo 'exit $rc'; tail -n 15 '$W/adopt.log'" test "$rc" = 0
    on root 'sshd -T | grep -i "^permitrootlogin"' >"$W/$n-sshd.txt" 2>&1 || true
    checkv "sshd -T: permitrootlogin prohibit-password/without-password (root by key only)" "@cat '$W/$n-sshd.txt'" grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/$n-sshd.txt"
    on root ". /etc/backshot1/luks-unlock && $REC_FIELDS" >"$W/luks-record.txt" 2>&1 || true
    cat "$W/luks-record.txt"
    checkv "the record: family A (attended), initramfs-tools, no volume, GRUB's reason first" "@cat '$W/luks-record.txt'" grep -qE "$(want_family_a)" "$W/luks-record.txt"
    on root 'cat /etc/crypttab' >"$W/crypttab.adopted" 2>&1 || true
    checkv "crypttab as the installer wrote it (bs1-adopt left it alone)" "@diff '$W/crypttab.installed' '$W/crypttab.adopted'" cmp -s "$W/crypttab.installed" "$W/crypttab.adopted"
    on root "$ADOPT_FILES" >"$W/adopt-files.txt" || true
    set +e
    on root "sh $BS1/bs1-adopt" >"$W/adopt-2.log" 2>&1
    rc=$?
    set -e
    on root "$ADOPT_FILES" >"$W/adopt-files-2.txt" || true
    checkv "a second bs1-adopt passes and changes nothing" "@echo 'exit $rc'; diff '$W/adopt-files.txt' '$W/adopt-files-2.txt'; tail -n 10 '$W/adopt-2.log'" sh -c "test $rc = 0 && cmp -s '$W/adopt-files.txt' '$W/adopt-files-2.txt'"
    checkv "the passphrase is in neither adopt log" "@grep -laF -f '$PASS' '$W/adopt.log' '$W/adopt-2.log'" sh -c "! grep -qaF -f '$PASS' '$W/adopt.log' '$W/adopt-2.log'"
}

# booted NAME: a boot's checks (facts in WORK_DIR/NAME-facts.txt; the boot's
# warnings in NAME-journal-warnings.txt, its failed units' status in
# NAME-failed-status.txt).
booted() {
    local n=$1 cur
    ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/$n-state.txt" 2>&1 || true
    on root 'systemctl --failed --no-legend --plain' >"$W/$n-failed.txt" 2>&1 || true
    on root "$KNOWN_FAILED" >"$W/$n-failed-known.txt" 2>/dev/null || true
    other_failed "$W/$n-failed.txt" "$W/$n-failed-known.txt" >"$W/$n-failed-other.txt"
    on root 'efibootmgr -v | grep -Ev "^ +(dp|data):"; findmnt -R /; swapon --show; cat /etc/crypttab /proc/cmdline;
             journalctl -b -o cat | grep -iE "passphrase|cryptsetup|cryptroot|resume" | head -n 20' >"$W/$n-facts.txt" 2>&1 || true
    on root 'journalctl -b -p warning -o short-monotonic --no-pager | tail -n 400' 2>&1 | grep -avF -f "$PASS" >"$W/$n-journal-warnings.txt" || true
    on root 'systemctl --failed --no-pager; for u in $(systemctl --failed --no-legend --plain | cut -d" " -f1); do echo; systemctl status --no-pager -n 20 "$u"; done' 2>&1 |
        grep -avF -f "$PASS" >"$W/$n-failed-status.txt" || true
    check "the boot finished: $(cat "$W/$n-state.txt")" grep -qxE 'running|degraded' "$W/$n-state.txt"
    [[ ! -s $W/$n-failed-known.txt ]] ||
        echo "  known $(tr '\n' ' ' <"$W/$n-failed-known.txt")(the image's: lightdm says x in /etc/passwd, no /etc/shadow; docs/design/linuxlite.md)"
    checkv "no unit failed (but the image's user@<lightdm>): $(tr '\n' ' ' <"$W/$n-failed-other.txt")" \
        "@cat '$W/$n-failed-status.txt'" test ! -s "$W/$n-failed-other.txt"
    checkv "/ is on /dev/mapper/luks-$uuid" 'findmnt -no SOURCE,FSTYPE /' \
        on root "findmnt -no SOURCE / | grep -qx '/dev/mapper/luks-$uuid'"
    checkv "GRUB asked for the passphrase on the console" "@tail -n 8 '$W/console-$n.log'" \
        grep -qaiE 'enter passphrase for' "$W/console-$n.log"
    checkv "the passphrase isn't on the console" "@echo \"\$(grep -caF -f '$PASS' '$W/console-$n.log') line(s) of console-$n.log hold it\"" \
        sh -c "! grep -qaF -f '$PASS' '$W/console-$n.log'"
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    checkv "the firmware booted Boot$cur, its own NVMe entry (no Linux_Lite entry in NVRAM)" \
        "@echo 'BootCurrent: $cur'; grep -E '^Boot' '$W/$n-facts.txt'" \
        sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qi 'nvme' && ! grep -qi 'Linux_Lite' '$W/$n-facts.txt'"
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    if [[ -n $GUEST ]]; then
        echo "== linuxlite: the guest's disk alone, the passphrase typed at GRUB and twice on the keyboard"
        vm linuxlite - typed
    else
        echo "== linuxlite: the disk and $BIG, the passphrase typed at GRUB and twice on the keyboard"
        vm linuxlite drive typed
    fi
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
        checkv "os-release says Linux Lite 8.2 on Ubuntu 26.04" 'grep -E "^(PRETTY_NAME|VERSION_ID)=" /usr/lib/os-release' sh -c "grep -qx 'PRETTY_NAME=\"Linux Lite 8.2\"' '$W/linuxlite-facts.txt' && grep -qx 'VERSION_ID=\"26.04\"' '$W/linuxlite-facts.txt'"
        checkv "hostname is $HOST" 'cat /proc/sys/kernel/hostname /etc/hostname' test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        checkv "ssh.socket and avahi are enabled" 'for u in ssh.socket avahi-daemon.service; do echo "$u $(systemctl is-enabled $u)"; done' on root 'systemctl is-enabled -q ssh.socket && systemctl is-enabled -q avahi-daemon.service'
        checkv "the ESP: p1, vfat, 512 MiB at 2 MiB, at /boot/efi" \
            'findmnt -no SOURCE,FSTYPE /boot/efi; echo "p1 start $(cat /sys/class/block/nvme0n1p1/start) size $(cat /sys/class/block/nvme0n1p1/size) type $(lsblk -dno PARTTYPE /dev/nvme0n1p1)"' \
            on root 'test "$(findmnt -no SOURCE /boot/efi)" = /dev/nvme0n1p1 && test "$(findmnt -no FSTYPE /boot/efi)" = vfat &&
                     test "$(cat /sys/class/block/nvme0n1p1/start)" = 4096 && test "$(cat /sys/class/block/nvme0n1p1/size)" = 1048576 &&
                     test "$(lsblk -dno PARTTYPE /dev/nvme0n1p1)" = c12a7328-f81f-11d2-ba4b-00a0c93ec93b'
        checkv "/ is ext4 rootfs on luks-<UUID>: p2, LUKS1, GPT name rootfs, two key slots, one /crypto_keyfile.bin's" \
            "d=/dev/nvme0n1p2; findmnt -no SOURCE,FSTYPE /; echo \"label \$(blkid -s LABEL -o value /dev/mapper/luks-$uuid) partlabel \$(lsblk -dno PARTLABEL \$d) type \$(lsblk -dno PARTTYPE \$d)\";
             cryptsetup luksDump \$d | grep -E '^(Version|Key Slot)'; stat -c '%a %s %n' /crypto_keyfile.bin;
             cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin \$d && echo 'the key file opens p2' || echo 'the key file does not open p2'" \
            on root "d=/dev/nvme0n1p2; test \"\$(findmnt -no FSTYPE /)\" = ext4 && test \"\$(blkid -s LABEL -o value /dev/mapper/luks-$uuid)\" = rootfs &&
                     test \"\$(lsblk -dno PARTLABEL \$d)\" = rootfs && test \"\$(lsblk -dno PARTTYPE \$d)\" = 0fc63daf-8483-4772-8e79-3d69d8477de4 &&
                     test \"\$(cryptsetup luksDump \$d | sed -n 's/^Version:\s*//p')\" = 1 &&
                     test \"\$(cryptsetup luksDump \$d | grep -c '^Key Slot [0-7]: ENABLED')\" = 2 &&
                     cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin \$d && test \"\$(stat -c %a.%s /crypto_keyfile.bin)\" = 600.2048"
        checkv "the swap: p3, LUKS1 (two key slots), label swap, in use, from p2's end to the disk's last sector less 67" \
            "d=/dev/nvme0n1p3; echo 'luks-$suuid'; cryptsetup luksDump \$d | grep -E '^(Version|Key Slot)'; blkid /dev/mapper/luks-$suuid;
             echo \"partlabel '\$(lsblk -dno PARTLABEL \$d)'\"; swapon --show; for p in nvme0n1p2 nvme0n1p3; do echo \"\$p start \$(cat /sys/class/block/\$p/start) size \$(cat /sys/class/block/\$p/size)\"; done;
             echo \"disk size \$(cat /sys/block/nvme0n1/size)\"" \
            on root "d=/dev/nvme0n1p3; m=/dev/mapper/luks-$suuid; test -n '$suuid' &&
                     test \"\$(cryptsetup luksDump \$d | sed -n 's/^Version:\s*//p')\" = 1 &&
                     test \"\$(cryptsetup luksDump \$d | grep -c '^Key Slot [0-7]: ENABLED')\" = 2 &&
                     test \"\$(blkid -s TYPE -o value \$m)\" = swap && test \"\$(blkid -s LABEL -o value \$m)\" = swap &&
                     test -z \"\$(lsblk -dno PARTLABEL \$d)\" &&
                     swapon --show=NAME --noheadings --raw | xargs -r -n1 readlink -f | grep -qx \"\$(readlink -f \$m)\" &&
                     s2=\$(cat /sys/class/block/nvme0n1p2/start) z2=\$(cat /sys/class/block/nvme0n1p2/size) s3=\$(cat /sys/class/block/nvme0n1p3/start) z3=\$(cat /sys/class/block/nvme0n1p3/size) &&
                     test \$((s2 + z2)) = \$s3 && test \$((s3 + z3)) = \$((\$(cat /sys/block/nvme0n1/size) - 66))"
        checkv "fstab: the ESP by UUID (2), / and the swap by mapper, defaults, /tmp tmpfs (NVMe: an SSD)" \
            'grep -v "^#" /etc/fstab' \
            on root "grep -qE '^UUID=\S+ +/boot/efi +vfat +defaults +0 2\$' /etc/fstab &&
                     grep -qE '^/dev/mapper/luks-$uuid +/ +ext4 +defaults +0 1\$' /etc/fstab &&
                     grep -qE '^/dev/mapper/luks-$suuid +swap +swap +defaults +0 0\$' /etc/fstab &&
                     grep -qE '^tmpfs +/tmp +tmpfs +defaults,noatime,mode=1777 +0 0\$' /etc/fstab"
        checkv "crypttab: luks-<UUID> UUID=<UUID> none luks for / and the swap, nothing else" \
            'grep -v "^#" /etc/crypttab' \
            on root "test \"\$(grep -cv '^#' /etc/crypttab)\" = 2 && grep -qE '^luks-$uuid +UUID=$uuid +none luks\$' /etc/crypttab &&
                     grep -qE '^luks-$suuid +UUID=$suuid +none luks\$' /etc/crypttab"
        checkv "openswap.conf: luksopenswaphookcfg's five lines" \
            'cat /etc/openswap.conf' \
            on root "test \"\$(cat /etc/openswap.conf)\" = \"\$(printf 'swap_device=/dev/disk/by-uuid/%s\ncrypt_swap_name=luks-%s\nkeyfile_device=/dev/mapper/luks-%s\nkeyfile_filename=crypto_keyfile.bin\n# keyfile_device_mount_options' $suuid $suuid $uuid)\""
        checkv "the initramfs: cryptroot's crypttab names / and the swap, the encrypt_hook's key file and crypttab" \
            'i=/boot/initrd.img-$(uname -r); ls -l $i /usr/share/initramfs-tools/hooks/encrypt_hook; lsinitramfs $i | grep -E "crypto_keyfile.bin|etc/crypttab|cryptroot";
             d=$(mktemp -d) && unmkinitramfs $i $d && find $d -path "*/cryptroot/crypttab" -exec cat {} +; rm -rf $d' \
            on root "i=/boot/initrd.img-\$(uname -r); lsinitramfs \$i | sed 's|^\./||' | grep -qx crypto_keyfile.bin &&
                     lsinitramfs \$i | sed 's|^\./||' | grep -qx etc/crypttab && test -x /usr/share/initramfs-tools/hooks/encrypt_hook &&
                     d=\$(mktemp -d) && unmkinitramfs \$i \$d && t=\$(find \$d -path '*/cryptroot/crypttab' -exec cat {} +); rm -rf \$d;
                     grep -qE '^luks-$uuid [^ ]+ none' <<<\"\$t\" && grep -qE '^luks-$suuid [^ ]+ none' <<<\"\$t\""
        checkv "GRUB: quiet cryptdevice= root= splash resume= on the command line, GRUB_ENABLE_CRYPTODISK=y, GRUB_DISTRIBUTOR 'Linux Lite'" \
            'grep -E "^GRUB_(CMDLINE_LINUX_DEFAULT|ENABLE_CRYPTODISK|DISTRIBUTOR)=" /etc/default/grub;
             echo "grub.cfg: $(grep -cE "^\s*cryptomount -u " /boot/grub/grub.cfg) cryptomount -u line(s), $(grep -c "(on /dev/" /boot/grub/grub.cfg) os-prober line(s)"' \
            on root "grep -qx \"GRUB_CMDLINE_LINUX_DEFAULT='quiet cryptdevice=UUID=$uuid:luks-$uuid root=/dev/mapper/luks-$uuid splash resume=/dev/mapper/luks-$suuid'\" /etc/default/grub &&
                     grep -qx GRUB_ENABLE_CRYPTODISK=y /etc/default/grub && grep -qx \"GRUB_DISTRIBUTOR='Linux Lite'\" /etc/default/grub &&
                     grep -qE '^\s*cryptomount -u ' /boot/grub/grub.cfg && ! grep -q '(on /dev/' /boot/grub/grub.cfg"
        checkv "the ESP: EFI/Linux_Lite's GRUB, its grub.cfg also in EFI/ubuntu; EFI/BOOT/BOOTX64.EFI is GRUB (installEFIFallback)" \
            'e=/boot/efi/EFI; find /boot/efi -type f | sort; cmp $e/Linux_Lite/grub.cfg $e/ubuntu/grub.cfg && echo "the two grub.cfg: the same";
             f=$(find $e -maxdepth 2 -iname bootx64.efi | head -n 1); cmp $e/Linux_Lite/grubx64.efi "$f" && echo "$f: Linux_Lite/grubx64.efi"' \
            on root 'e=/boot/efi/EFI; test -s $e/Linux_Lite/grubx64.efi && cmp -s $e/Linux_Lite/grub.cfg $e/ubuntu/grub.cfg &&
                     f=$(find $e -maxdepth 2 -iname bootx64.efi | head -n 1) && test -n "$f" && cmp -s $e/Linux_Lite/grubx64.efi "$f"'
        checkv "the keyboard: vconsole.conf still the link to default/keyboard (no KEYMAP=), /etc/default/keyboard and 00-keyboard.conf us" \
            'ls -l /etc/vconsole.conf; grep -E "^(KEYMAP|XKB)" /etc/vconsole.conf /etc/default/keyboard; grep -i xkb /etc/X11/xorg.conf.d/00-keyboard.conf' \
            on root 'test "$(readlink /etc/vconsole.conf)" = default/keyboard && ! grep -q "^KEYMAP=" /etc/vconsole.conf && grep -qx "XKBLAYOUT=\"us\"" /etc/default/keyboard &&
                     ! grep -q XKBOPTIONS /etc/default/keyboard && grep -q "Option \"XkbLayout\" \"us\"" /etc/X11/xorg.conf.d/00-keyboard.conf'
        # localecfg's LANG and nine LC_*, then the LANGUAGE line that
        # shellprocess's calamares-write-language-chain.sh appends: eleven.
        want_locale_conf >"$W/linuxlite-locale.want"
        on root 'cat /etc/locale.conf' >"$W/linuxlite-locale.conf" 2>&1 || true
        checkv "locale.conf: LANG en_US.UTF-8, every LC_* fr_FR.UTF-8 in key order, then LANGUAGE=en_US:en (calamares-write-language-chain.sh)" \
            "@diff '$W/linuxlite-locale.want' '$W/linuxlite-locale.conf'" \
            cmp -s "$W/linuxlite-locale.want" "$W/linuxlite-locale.conf"
        checkv "the locale: /etc/default/locale the image's link to it; en_US and fr_FR built by locale-gen" \
            'ls -l /etc/default/locale; grep -vE "^\s*(#|$)" /etc/locale.gen; locale -a | grep -E "^(en_US|fr_FR)"' \
            on root 'test "$(readlink /etc/default/locale)" = ../locale.conf && locale -a | grep -qx en_US.utf8 && locale -a | grep -qx fr_FR.utf8'
        checkv "LightDM: [Seat:*] first, user-session=xfce, no autologin user; enabled, the graphical target, NetworkManager" \
            'head -n 1 /etc/lightdm/lightdm.conf; grep -E "^(user-session|autologin-user)=" /etc/lightdm/lightdm.conf;
             for u in lightdm.service NetworkManager.service; do echo "$u $(systemctl is-enabled $u)"; done; systemctl get-default' \
            on root 'test "$(head -n 1 /etc/lightdm/lightdm.conf)" = "[Seat:*]" && grep -qx user-session=xfce /etc/lightdm/lightdm.conf &&
                     ! grep -qE "^autologin-user=" /etc/lightdm/lightdm.conf && systemctl is-enabled -q lightdm.service &&
                     test "$(systemctl get-default)" = graphical.target && systemctl is-enabled -q NetworkManager.service'
        checkv "no installer left: no calamares packages, no calamares.desktop, no ubiquity" \
            'dpkg-query -W -f "\${db:Status-Status} \${Package}\n" calamares calamares-settings-linuxlite ubiquity; ls -l /usr/share/applications/calamares.desktop' \
            on root '! dpkg-query -W -f "\${db:Status-Status} \${Package}\n" calamares calamares-settings-linuxlite ubiquity 2>/dev/null | grep -q "^installed " &&
                     test ! -e /usr/share/applications/calamares.desktop'
        checkv "choose-apt-mirror.sh's ubuntu.sources, immutable" 'lsattr /etc/apt/sources.list.d/ubuntu.sources' on root 'lsattr /etc/apt/sources.list.d/ubuntu.sources | cut -d" " -f1 | grep -q i'
        checkv "the build's os-prober drop-in and policy-rc.d are gone" 'ls -l /etc/default/grub.d/zz-bko-build-no-os-prober.cfg /usr/sbin/policy-rc.d' on root 'test ! -e /etc/default/grub.d/zz-bko-build-no-os-prober.cfg && test ! -e /usr/sbin/policy-rc.d'
        # The image has no /etc/shadow, so the installer's hash is in
        # /etc/passwd; a field of "x" is read from shadow if it has a line
        # (root's "x" with none: no password works, locked).
        checkv "the user tester (sudo, sambashare), its password yescrypt and in /root/tester-password (600); root locked" \
            'id tester; stat -c "%a %U %n" /root/tester-password;
             for u in tester root; do p=$(getent passwd $u | cut -d: -f2); f=passwd; if [ "$p" = x ] && s=$(getent shadow $u); then p=$(printf "%s\n" "$s" | cut -d: -f2); f=shadow; fi;
                 case $p in "\$y\$j9T\$"*) k="yescrypt, \$y\$j9T\$" ;; "\$"*) k="another crypt" ;; x) k=x ;; "!"*|"*"*) k=locked ;; "") k=empty ;; *) k=unrecognised ;; esac;
                 echo "$u: $k (from $f)"; done' \
            on root 'id -nG tester | tr " " "\n" | grep -qx sudo && id -nG tester | tr " " "\n" | grep -qx sambashare &&
                     test "$(stat -c %a /root/tester-password)" = 600 &&
                     pwf() { p=$(getent passwd "$1" | cut -d: -f2); if [ "$p" = x ] && s=$(getent shadow "$1"); then p=$(printf "%s\n" "$s" | cut -d: -f2); fi; printf "%s\n" "$p"; } &&
                     case $(pwf tester) in "\$y\$j9T\$"*) ;; *) exit 1 ;; esac && case $(pwf root) in x|"!"*|"*"*) ;; *) exit 1 ;; esac'
        check "the passphrase is in no file of /etc, /root or /boot" no_leak /etc /root /boot
        echo "  the initramfs's prompts (not checked): $(grep -ciE 'passphrase' "$W/linuxlite-facts.txt" || true) journal lines about a passphrase; typer: $(tr '\n' ' ' <"$W/typer-linuxlite.log")"
        if [[ -n $GUEST ]]; then
            echo "== $GUEST: the guest's setup (guest-setup.log)"
            if ((${#fails[@]} == 0)); then
                set +e
                ON_TIMEOUT=1800 on root 'bash -s' <"$LINUXLITE_GUEST_SETUP" >"$W/guest-setup.log" 2>&1
                rc=$?
                set -e
                checkv "the guest's setup ran (exit $rc)" "@tail -n 15 '$W/guest-setup.log'" test "$rc" = 0
                checkv "the passphrase is not in guest-setup.log" "@echo 'guest-setup.log holds it'" \
                    sh -c "! grep -qaF -f '$PASS' '$W/guest-setup.log'"
            fi
        else
            echo "== linuxlite: BackShot1's bs1-adopt, twice"
            adopt linuxlite
            on root "umount $B" || true
        fi
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the installed disk never answered on SSH (console-linuxlite.log, screen-linuxlite-*.png, typer-linuxlite.log)"
        fails+=(linuxlite-boot)
    fi
    vm_kill
    unpass
fi
if [[ -n $GUEST ]]; then
    if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
    echo INSTALLED
    exit 0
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
