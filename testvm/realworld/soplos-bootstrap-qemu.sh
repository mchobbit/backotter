#!/usr/bin/env bash
# REHEARSED: which layouts passed, with which image and when, is in
# soplos-bootstrap.sh's header.
#
# Rehearse soplos-bootstrap.sh in QEMU: the rescue stick installs Soplos
# Linux onto a blank disk with Soplos's own installer, then that disk starts
# alone, twice.  On a KVM host with internet access:
#
#   SOPLOS_ISO_BYTES=N SOPLOS_ISO_SHA256=SUM \
#   soplos-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR LOADER uefi|bios PLAIN|LUKS [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never written);
# ISO the Soplos image, whose size and SHA-256 have no default.  Everything is
# written in WORK_DIR, but the 40 GiB NVMe disk in DISK_DIR if that is set.
# ADD_SSH_KEY names stick/add-ssh-key.sh where it isn't beside testvm/.
#
#   rescue   the stick, the blank disk and a USB drive with the image, the
#            script and the keys.  First five command lines that must be
#            refused, with the disk's bytes unchanged; then the install
#   first    the disk alone, through the boot entry that the installer made
#            (UEFI): root's SSH with the fixed host key, and the facts below
#   restart  the same again
#
# With LUKS, console-boot.py types the passphrase at a prompt on the serial
# console, where the console= words should bring it.  Unproved: if Plymouth
# keeps it on the screen, use omarchy/type-luks-passphrase.py instead.
#
# make-soplos.sh's mode: SOPLOS_GUEST=1 gives the disk virtio instead of NVMe,
# takes the random password off the disk into keys/tester-password, and stops
# after the first boot with INSTALLED.
#
# Prints PASS and exits 0 if all of that held, and then deletes the disks; a
# failure leaves everything in WORK_DIR, to be moved or deleted by hand.  BackShot1's bs1-adopt isn't
# rehearsed here.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
USAGE="usage: SOPLOS_ISO_BYTES=N SOPLOS_ISO_SHA256=SUM soplos-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR grub|systemd-boot|limine uefi|bios PLAIN|LUKS [PORT]"
die() { echo "soplos-bootstrap-qemu: $*" >&2; exit 1; }
[[ $# -eq 6 || $# -eq 7 ]] || die "$USAGE"
IMG=$1 ISO=$2 W=$3 LOADER=$4 FIRMWARE=$5 MODE=$6
PORT=${7:-3067}
case $LOADER in grub|systemd-boot|limine) ;; *) die "$USAGE" ;; esac
case $FIRMWARE-$MODE in uefi-PLAIN|uefi-LUKS|bios-PLAIN|bios-LUKS) ;; *) die "$USAGE" ;; esac
[[ $LOADER-$FIRMWARE != systemd-boot-bios ]] || die "systemd-boot needs uefi"
BYTES=${SOPLOS_ISO_BYTES:-} SHA=${SOPLOS_ISO_SHA256:-}
[[ $BYTES =~ ^[1-9][0-9]*$ && $SHA =~ ^[0-9a-f]{64}$ ]] || die "SOPLOS_ISO_BYTES and SOPLOS_ISO_SHA256 must say which image this is; there is no default"
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
NAME=$(basename "$ISO")
[[ $NAME =~ ^[A-Za-z0-9][A-Za-z0-9._+-]*$ ]] || die "the image's name isn't plain: $NAME"
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOSOPTEST HOST=soplostest LABEL=BKOSOPDRIVE
DISK=/dev/nvme0n1 P=/dev/nvme0n1p
[[ -z ${SOPLOS_GUEST:-} ]] || DISK=/dev/vda P=/dev/vda
export PATH=$PATH:/usr/sbin:/sbin
fails=()
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }

mkdir -p "$W"
W=$(cd "$W" && pwd)
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C soplos-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@soplos-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'soplos-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
# Lower-case letters and digits: all that type-luks-passphrase.py can type.
(umask 077; head -c 4096 /dev/urandom | LC_ALL=C tr -dc 'a-z0-9' | cut -c1-20 | tr -d '\n' >"$K/disk-passphrase")

cp "$IMG" "$W/stick.img"
"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}" --host-key "$K/ssh_host_ed25519_key" "$W/stick.img" "$K/id_ed25519.pub" >/dev/null
rm -f "$W/stick.qcow2"
qemu-img create -q -f qcow2 -F raw -b "$W/stick.img" "$W/stick.qcow2" 16G
D=${DISK_DIR:-$W}
mkdir -p "$D"
INTERNAL=$(cd "$D" && pwd)/internal.qcow2
rm -f "$INTERNAL"
qemu-img create -q -f qcow2 "$INTERNAL" 40G
[[ $FIRMWARE == bios ]] || cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"
# The drive: one ext4 partition with the image, the script and the keys.
rm -rf "$W/drive.d" "$W/drive.raw"
mkdir -p "$W/drive.d/backshot1/soplos" "$W/drive.d/backshot1/keys"
cp "$ISO" "$HERE/soplos-bootstrap.sh" "$W/drive.d/backshot1/soplos/"
cp "$K/authorized_keys" "$K/ssh_host_ed25519_key" "$K/ssh_host_ed25519_key.pub" "$K/disk-passphrase" "$W/drive.d/backshot1/keys/"
mib=$((BYTES / 1048576 * 11 / 10 + 512))
truncate -s "$((mib + 2))M" "$W/drive.raw"
sfdisk -q --label gpt "$W/drive.raw" <<<"start=2048,size=$((mib * 2048)),type=L"
mkfs.ext4 -q -F -L "$LABEL" -E offset=1048576 -d "$W/drive.d" "$W/drive.raw" "${mib}M"
rm -rf "$W/drive.d"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=soplos-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900).
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }

qemu_pid=
vm() {      # vm NAME [rescue]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL") fw wrap=() serial=(-serial "file:$W/console-$1.log")
    if [[ -n ${SOPLOS_GUEST:-} ]]; then d+=(-device "virtio-blk-pci,drive=internal,serial=$SERIAL,bootindex=2")
    else d+=(-device "nvme,drive=internal,serial=$SERIAL,bootindex=2"); fi
    if [[ $FIRMWARE == uefi ]]; then
        fw=(-machine q35 -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd"
            -drive "if=pflash,format=raw,unit=1,file=$W/vars.fd")
        # The entry that the installer made decides, not QEMU's order.
        [[ ${2:-} == rescue ]] || d=("${d[@]/,bootindex=2/}")
    else
        # pci64=no: SeaBIOS can't read an NVMe disk above 4 GiB (antix-bootstrap-qemu.sh, vm).
        fw=(-machine q35 -fw_cfg "name=opt/org.seabios/pci64,string=no")
    fi
    if [[ ${2:-} == rescue ]]; then
        d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1"
            -drive "if=none,id=drive,format=raw,file=$W/drive.raw" -device "usb-storage,bus=usb.0,drive=drive,serial=$LABEL")
    elif [[ $MODE == LUKS ]]; then
        serial=(-serial stdio)
        wrap=(python3 "$HERE/../console-boot.py" "$W/console-$1.log" "$K/disk-passphrase" --)
    fi
    # The port free, so another session's VM on this host is never reached.
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$PORT" 2>/dev/null ||
        die "127.0.0.1:$PORT is taken (another session's VM?): give another PORT"
    ${wrap[@]+"${wrap[@]}"} qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none -monitor none \
        "${fw[@]}" -device qemu-xhci,id=usb -device virtio-rng-pci "${d[@]}" \
        -netdev "user,id=n,ipv6=off,hostfwd=tcp:127.0.0.1:$PORT-:22" -device virtio-net-pci,netdev=n \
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
# vm_kill: this QEMU (or console-boot.py, which passes TERM on to it) gone and reaped.
vm_kill() {
    [[ -n $qemu_pid ]] || return 0
    kill "$qemu_pid" 2>/dev/null || true
    for _ in $(seq 60); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
    kill -9 "$qemu_pid" 2>/dev/null || true
    wait "$qemu_pid" 2>/dev/null || true
    qemu_pid=
}
vm_off() {      # vm_off USER CMD: CMD powers it off
    ON_TIMEOUT=60 on "$1" "$2" >/dev/null 2>&1 || true
    for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
    vm_kill
}
trap vm_kill EXIT

B=/mnt/bs1-backup
S=$B/backshot1/soplos
# bootstrap LOG SERIAL [BYTES]: soplos-bootstrap.sh on the stick.
bootstrap() {
    ON_TIMEOUT=7200 on backotter "sudo -n env SOPLOS_ISO_NAME=$NAME SOPLOS_ISO_BYTES=${3:-$BYTES} SOPLOS_ISO_SHA256=$SHA \
        bash $S/soplos-bootstrap.sh $2 $S/$NAME $B/backshot1/keys $HOST $LOADER $MODE" >"$1" 2>&1
}
# refused WHAT WORDS SERIAL [BYTES]: that command line stops with WORDS.
refused() {
    local rc=0
    bootstrap "$W/refused.log" "$3" "${4:-}" || rc=$?
    check "refused: $1" sh -c 'test "$1" = 1 && grep -qF -- "$2" "$3"' _ "$rc" "$2" "$W/refused.log"
}
# The disk's first MiB and its size, as one sum.
SUM="sudo -n sh -c 'blockdev --getsize64 $DISK; head -c 1048576 $DISK | sha256sum'"

echo "== rescue ($FIRMWARE): the stick, a blank $SERIAL and the drive"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
check "the stick was started by $FIRMWARE" on backotter "test $FIRMWARE = \$(test -d /sys/firmware/efi && echo uefi || echo bios)"
on backotter "sudo -n sh -c 'mkdir -p $B && mount LABEL=$LABEL $B'" || die "the drive doesn't mount on the stick"
on backotter "sudo -n mkfs.ext4 -q -F -L BKOKEEP $DISK && sudo -n udevadm settle"
before=$(on backotter "$SUM")
refused "a serial that no disk has" "not exactly one disk has serial" BKONONE
refused "the USB drive that holds the image" "is a USB disk" "$LABEL"
refused "an image of another size" "isn't a file of" "$SERIAL" 1
on backotter "sudo -n sh -c 'mkdir -p /mnt/keep && mount -o ro,noload $DISK /mnt/keep'"
refused "a disk with something mounted" "is mounted" "$SERIAL"
on backotter 'sudo -n umount /mnt/keep'
on backotter "sudo -n dmsetup create bkoheld --table '0 2048 linear $DISK 0'"
refused "a disk that is held open" "still sits on" "$SERIAL"
on backotter 'sudo -n dmsetup remove bkoheld'
check "none of them changed the disk" test "$before" = "$(on backotter "$SUM")"
((${#fails[@]} == 0)) || { echo "FAILED: ${fails[*]}"; exit 1; }

t0=$SECONDS rc=0
bootstrap "$W/bootstrap.log" "$SERIAL" || rc=$?
echo "  soplos-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
tail -n 3 "$W/bootstrap.log"
check "soplos-bootstrap.sh ran to the end" grep -qx BKO-SOPLOS-INSTALL-OK "$W/bootstrap.log"
check "nothing of it is left mounted or open" on backotter "! findmnt -rn -o TARGET,SOURCE | grep -qE '/run/bko-soplos|$DISK' && test ! -e /dev/mapper/soplos-root"
check "the drive unmounts" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

# boot NAME: the disk alone, and what must hold each time it starts.
boot() {
    local t0=$SECONDS root=${P}$ROOTN f=$W/$1-facts.txt bad
    echo "== $1: the disk alone"
    vm "$1"
    if ! wait_ssh root 600; then
        echo "  FAIL  the installed disk never answered on SSH (console-$1.log)"
        fails+=("$1"); vm_kill; return 0
    fi
    echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
    on root 'systemctl is-system-running --wait' >"$W/$1-state.txt" 2>&1 || true
    on root 'systemctl --failed --no-legend --plain' >"$W/$1-failed.txt" 2>&1 || true
    on root 'cat /usr/lib/os-release /proc/cmdline /etc/fstab /etc/crypttab /etc/kernel/cmdline /etc/kernel/entry-token; uname -r; efibootmgr -v;
             findmnt -R /; swapon --show; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTTYPE,UUID; sfdisk -d '"$DISK"'; bootctl status --no-pager;
             find /boot -type f ! -path "*/grub/*" | sort; dpkg-query -W "grub-*" shim-signed systemd-boot limine limine-soplos avahi-daemon;
             for c in /etc/limine-soplos/install.conf $(find /boot -name "*.conf" -o -path "*/efi/*" -name grub.cfg); do echo "== $c"; cat "$c"; done;
             echo "== images and boot sector"; find /boot \( -name "initrd*" -o -name "limine*" -o -iname "*.efi" \) -type f -exec sha256sum {} +;
             df -h /boot /boot/*/; head -c 512 '"$DISK"' | od -A x -t x1z' >"$f" 2>&1 || true
    check "the boot finished: $(cat "$W/$1-state.txt")" grep -qxE 'running|degraded' "$W/$1-state.txt"
    # These two fail on every machine but VirtualBox's, by the image itself: it
    # has the Guest Additions 7.2.10 in /opt, in no package, with both units
    # enabled, and no headers of its kernel (2027.01, seen 2027-01-01: "Kernel
    # headers not found for target kernel 7.4.0-soplos-v1", then "unable to load
    # vboxguest kernel module"; "VirtualBox Additions module not loaded!").
    bad=$(grep -vE '^vboxadd(-service)?\.service ' "$W/$1-failed.txt" | tr '\n' ' ' || true)
    check "no unit failed but the image's two of VirtualBox: $bad" test -z "$bad"
    check "os-release says ID=soplos; hostname $HOST" on root "grep -qx ID=soplos /usr/lib/os-release && test \$(cat /proc/sys/kernel/hostname) = $HOST"
    # GRUB puts GRUB_CMDLINE_LINUX_DEFAULT ("quiet splash") after them.
    check "the kernel's words have the serial console" on root 'grep -qE "console=tty0 console=ttyS0,115200n8( .*)?$" /proc/cmdline'
    check "/ is btrfs @, /boot ext4 on this disk, a swap in use" \
        on root "test \"\$(findmnt -no FSTYPE,FSROOT / | tr -s ' ')\" = 'btrfs /@' && test \$(findmnt -no FSTYPE /boot) = ext4 && swapon --show --noheadings | grep -q ."
    if [[ $MODE == LUKS ]]; then
        check "/ is in LUKS2 on $root" on root "cryptsetup luksDump $root | grep -qE '^Version:[[:space:]]*2$' && lsblk -nlo TYPE,MOUNTPOINTS $root | grep -qE '^crypt +.*/'"
    else
        check "/ is on $root, not encrypted" on root "test \"\$(findmnt -vno SOURCE /)\" = $root"
    fi
    if [[ $FIRMWARE == uefi ]]; then
        check "it started through a boot entry on this disk, not the firmware's fallback" \
            on root 'c=$(efibootmgr | sed -n "s/^BootCurrent: //p"); l=$(efibootmgr -v | grep "^Boot$c") && echo "$l" | grep -q "HD(1,GPT" && ! echo "$l" | grep -qi "EFI.BOOT.BOOTX64"'
    fi
    case $LOADER in
        grub) check "GRUB's menu is on /boot" on root 'test -s /boot/grub/grub.cfg' ;;
        systemd-boot) check "systemd-boot started it" on root 'bootctl status --no-pager 2>/dev/null | grep -q "Product: systemd-boot"' ;;
        limine) check "Limine's menu is on a FAT under /boot" on root 'find /boot -name limine.conf | grep -q .' ;;
    esac
    [[ -z ${SOPLOS_GUEST:-} ]] || (umask 077; on root 'cat /root/tester-password && rm /root/tester-password' >"$K/tester-password") ||
        fails+=("tester-password")
    vm_off root 'systemctl poweroff'
}
# The root's number: after the ESP and /boot, or the BIOS partition, Limine's FAT and /boot.
ROOTN=3
[[ $LOADER-$FIRMWARE != limine-bios ]] || ROOTN=4

if ((${#fails[@]} == 0)); then boot first; fi
if ((${#fails[@]} == 0)) && [[ -z ${SOPLOS_GUEST:-} ]]; then boot restart; fi
check "the passphrase is in no log here" sh -c "! grep -laF -f '$K/disk-passphrase' '$W'/*.log '$W'/*.txt"

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
if [[ -n ${SOPLOS_GUEST:-} ]]; then echo INSTALLED; exit 0; fi
# A pass deletes the bulk (and the copies of the keys on the drive).
rm -f "$W/stick.img" "$W/stick.qcow2" "$W/drive.raw" "$INTERNAL"
echo PASS
