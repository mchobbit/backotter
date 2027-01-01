#!/usr/bin/env bash
# Rehearse avlinux-bootstrap.sh, and BackShot1 on what it makes, end to end in
# QEMU, as a testbed will run them (docs/design/av-linux.md): the rescue stick
# installs AV Linux MX Edition 25.3.1 (AVL_MXe-25.3.1-E-XFCE4_x64.iso) onto a
# blank NVMe disk of the a100's size, the way minstall does the encrypted
# whole-disk install with nothing else changed: the ESP, a plain /boot and one
# LUKS2 volume with / and /home in it.  That disk boots by the NVRAM entry the
# script made, the passphrase typed; BackShot1's bs1-adopt adds the drive's
# key to crypttab's one line (family D); the disk boots again with nothing
# typed; then bs1-qemu.py does BackShot1's backup, wipe and restore from the
# rescue image, and boots the restored system.  It is mx-bootstrap-qemu.sh,
# changed where the layout (one volume) and the system (systemd, ufw off,
# ConnMan) differ.  On a KVM host with OVMF and a route to Debian's archive
# (openssh-server), through QEMU's user network:
#
#   avlinux-bootstrap-qemu.sh TEST_IMG ISO TOOLS_DIR WORK_DIR [PORT]
#
# Passed on Cinqcent on 2026-12-28, in two runs (docs/design/av-linux.md).  The
# first passed the install and the boots, then failed bs1-verify on root's new
# mail alone, which bs1-manifest expects since 2265d7323.  The second, of the
# bs1 step alone, passed.  No testbed has run avlinux-bootstrap.sh yet.
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO is AVL_MXe-25.3.1-E-XFCE4_x64.iso (on Cinqcent in
# /bkoscratch/rebuild-inputs/avlinux2531/; avlinux-bootstrap.sh checks its
# sha256); TOOLS_DIR has bko-holt and rustic-bko for x86-64, built from the
# commit under test, for bs1-qemu.py.  Give all as absolute paths: cmp-run.sh
# runs its command from ~/backotter-work.
#
# Everything is written in WORK_DIR: the stick's copy (stick/add-ssh-key.sh
# adds a fresh key and the fixed host key); an NVMe disk of 512110190592
# bytes, the a100's to the byte (serial BKOAVLTEST); a USB drive (GPT, one
# ext4 partition labelled BKOBACKUPA, which is bs1-qemu.py's drive's label, so
# that its drive opens the disk later as this one does), staged over SSH as a
# testbed's is: the script and the ISO in backshot1/avlinux/, the keys in
# backshot1/keys/ with a fresh disk-passphrase (24 lower-case letters and
# digits, which QEMU's sendkey names as themselves; no final newline, as
# BackShot1 keeps it); three 64 MiB scratch disks for the refusals; OVMF's
# variables, keys, console logs, screendumps.  The firmware is OVMF's Secure
# Boot build with an empty store, so Secure Boot is off but supported, as on
# the a100, for bs1-qemu.py's boots too.  8 GiB of RAM.  Steps:
#
#   rescue    the stick: avlinux-bootstrap.sh refuses, before it writes
#             anything, an ISO of another size, one of the right size with
#             other bytes, a serial no disk has, one two disks share, the
#             drive's (a USB disk) and that of the disk holding KEYS_DIR (the
#             scratch disks' bytes unchanged, the target still blank).  Then
#             the install, to BKO-AVL-INSTALL-OK, with a watch for the
#             passphrase in any process's command line or environment.  Then
#             the teardown: nothing of the target or of /run/bko-avlinux
#             mounted in any process's mount namespace, no luks- mapping left,
#             no loop device on the ISO or its squashfs; "AVL-MXe"
#             (\EFI\AVL-MXe\shimx64.efi) first in the boot order; the target
#             refused while its ESP is mounted; the drive unmounts
#   avlinux   the disk and the drive, from NVRAM, the passphrase typed blind
#             until root's SSH answers with the fixed host key
#             (omarchy/type-luks-passphrase.py: the initramfs asks through
#             Plymouth).  Then what every boot is checked for (booted,
#             below), and the installer's result: the partition table, the
#             labels, LUKS2, fstab and crypttab to the byte, the kernel's
#             command line, the ESP's files, the user tester (its password
#             fits), root locked, no trace of the build or the live system,
#             the passphrase in no file.  Then BackShot1's scripts staged on
#             the drive as `backshot1 stage` does, and bs1-adopt twice: the
#             record (family D, the key on the drive), crypttab's line, the
#             remade initramfs; the second run changes nothing
#   avlinux-drive  the disk and the drive again, nothing typed: it answers,
#             and bs1-verify --unlock says UNLOCK=drive, the volume by the
#             drive's key
#   bs1       the disk as a guest directory (WORK_DIR/guest) for
#             bs1-qemu.py --adopted, whose own checks must pass: a boot
#             without the drive (it asks), the backup to its drive, the wipe
#             and the restore from the stick, the restored system's boot from
#             NVRAM with nothing typed, bs1-verify, and its boot without the
#             drive
#
# booted, at both boots of the installed disk: systemd is PID 1 and says that
# the boot is over ("running" or "degraded"); / is ext4 on the LUKS volume on
# p3, /home is in it, /boot and the ESP are on p2 and p1; the swap file is on;
# ufw is off, as in the image; sshd, avahi-daemon, ConnMan, the display manager
# and cron are active; the firmware booted the entry "AVL-MXe".
#
# The same two boots also print "note" lines (SEEN), which fail nothing: what
# nobody had seen when this was written.  The failed units, the words before
# BOOT_IMAGE= on the kernel's command line (its own CONFIG_CMDLINE), zram (its
# unit is masked in the image), ConnMan's state, whether a name can be looked
# up, /boot's free space.  On 2026-12-28: no failed unit, the kernel's own words
# first, zram off, ConnMan online, /boot 31 % used.
#
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image and bs1-qemu.py's
# work (its overlay of that disk, which the restore fills, its drive and its
# copy of the stick) in DIR instead: a cool disk.  PORT (default 3067;
# bs1-qemu.py takes PORT+1; no other rehearsal takes either) must be free on
# 127.0.0.1.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it isn't
# ../../stick's.
#
# AVL_GUEST=NAME, for testvm/make-avlinux.sh (a rehearsal never sets it),
# installs the test guest NAME: the rescue boot as above with all its checks,
# the host name NAME, and a virtio disk of the farm's usual 32 GiB (vda, the
# same serial).  QEMU's virtio disk calls itself rotational, on which minstall
# would leave two options out of crypttab, so the rescue is told that it isn't:
# the guest's crypttab is a laptop's.  Then the avlinux boot, of the disk alone,
# on OVMF_CODE_4M.fd (vm-run --no-secure-boot's firmware) and the rescue boot's
# variable store, which every later boot of the guest is on: its checks as
# above, and, in bs1-adopt's place, the script AVL_GUEST_SETUP=FILE run as
# root on it (bash -s, its output in WORK_DIR/guest-setup.log).  No
# avlinux-drive boot and no bs1-qemu.py, so TOOLS_DIR isn't looked at ("-" will
# do), nor PORT+1.  Prints INSTALLED in PASS's place; WORK_DIR/keys
# (id_ed25519, disk-passphrase), WORK_DIR/vars.fd and DISK_DIR/internal.qcow2
# are then the guest's.
#
# Run it under `cmp-run.sh --reserve 11 12` with WEAR_TAG=avlinux:rehearse,
# WORK_DIR /mnt/bko-ram/avlinux-wt and DISK_DIR=/bkoscratch/avlinux-wt/rehearse
# (never /bkoscratch itself), from the ~/backotter-work/avlinux-wt copy of this
# branch (rsync'd there: never sync-hosts), on a host that has the ISO and that
# `testvm/pick-host --reserve 11 12` gives.  That was enough on 2026-12-28.  The
# parts are estimates, scaled from MX's: in
# WORK_DIR ~8 GB (the stick's copy, the drive with the ISO), in memory QEMU's 8
# GiB and its overhead, in DISK_DIR ~50 GB (the installed disk, the restored
# one, the repository, another copy of the stick: encrypted, so nothing is
# sparse).  This script can't tell whether it runs under a reservation.
#
# Prints PASS and exits 0 if all of that held, after deleting the bulk (the
# stick's copy, the drives, the NVMe disk; bs1-qemu.py --discard-on-pass its
# own); logs and keys stay.  On a failure all of it stays: move WORK_DIR to
# /bkoscratch/avlinux-wt (DISK_DIR is there already).

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
USAGE="usage: avlinux-bootstrap-qemu.sh TEST_IMG ISO TOOLS_DIR WORK_DIR [PORT]"
IMG=${1:?$USAGE}
ISO=${2:?$USAGE}
TOOLS=${3:?$USAGE}
W=${4:?$USAGE}
PORT=${5:-3067}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOAVLTEST HOST=avltest DUP=BKODUPSERIAL HOLDER=BKOHOLDER
LABEL=BKOBACKUPA                # bs1-qemu.py's drive's: adopt's record names it
SIZE=512110190592               # the a100's disk
MEMORY=8192
ISO_NAME=$(sed -n 's/^ISO_NAME=//p' "$HERE/avlinux-bootstrap.sh")
ISO_BYTES=$(sed -n 's/^ISO_BYTES=//p' "$HERE/avlinux-bootstrap.sh")
KVER=$(sed -n 's/^KVER=//p' "$HERE/avlinux-bootstrap.sh")
B=/mnt/bs1-backup               # where the stick has the drive, as backshot1's $DRIVE
P=$B/backshot1/avlinux
KD=$B/backshot1/keys
R=/run/avlinux-rehearse         # on the stick: this rehearsal's own files
GUEST=${AVL_GUEST:-}            # a guest's install (above)
TDEV=/dev/nvme0n1 TP=/dev/nvme0n1p      # the target disk; its partitions, less the number
if [[ -n $GUEST ]]; then
    [[ -n ${AVL_GUEST_SETUP:-} && -s $AVL_GUEST_SETUP ]] ||
        { echo "avlinux-bootstrap-qemu: AVL_GUEST needs AVL_GUEST_SETUP, the guest's setup script" >&2; exit 2; }
    HOST=$GUEST TDEV=/dev/vda TP=/dev/vda SIZE=34359738368
fi
# Typed blind: after GRUB's 5 s, then again for a slow boot (seconds after
# power-on), until sshd answers.
TYPE_AT=(30 45 60 80 100 130 160 200 240)
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "avlinux-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }

# --- What must come out -------------------------------------------------------------------

# The table minstall makes on SIZE bytes (number, first sector, sectors,
# type, name), by avlinux-bootstrap.sh's mkpart_args: the slider at 100 %, so
# no fourth partition.
TABLE='1 2048 524288 C12A7328-F81F-11D2-BA4B-00A0C93EC93B primary
2 526336 2097152 0FC63DAF-8483-4772-8E79-3D69D8477DE4 primary
3 2623488 997588992 0FC63DAF-8483-4772-8E79-3D69D8477DE4 primary'
# By the same rule, on a guest's 32 GiB.
[[ -z $GUEST ]] || TABLE='1 2048 524288 C12A7328-F81F-11D2-BA4B-00A0C93EC93B primary
2 526336 2097152 0FC63DAF-8483-4772-8E79-3D69D8477DE4 primary
3 2623488 64483328 0FC63DAF-8483-4772-8E79-3D69D8477DE4 primary'
# table_of: sfdisk -d's output on stdin, as TABLE has it.
table_of() {
    sed -n 's/^[^ ]*[a-z]\([0-9]\) : start= *\([0-9]*\), size= *\([0-9]*\), type=\([0-9A-F-]*\),.* name="\([^"]*\)".*/\1 \2 \3 \4 \5/p'
}
# want_fstab ROOT_LUKS BOOT_UUID ESP_UUID: minstall's /etc/fstab.
want_fstab() {
    cat <<EOF
# Pluggable devices are handled by uDev, they are not in fstab
/dev/mapper/luks-$1 / ext4 noatime,lazytime 1 1
UUID=$2 /boot ext4 noatime,lazytime 1 1
UUID=$3 /boot/efi vfat noatime,lazytime,dmask=0002,fmask=0113,iocharset=ascii,utf8 0 0
/swap/swap swap swap defaults 0 0
EOF
}
# installer_crypttab UUID: minstall's /etc/crypttab for one volume on an SSD
# that can discard: no keyscript.
installer_crypttab() { echo "luks-$1 UUID=$1 none luks,no-read-workqueue,no-write-workqueue,discard"; }
# want_crypttab UUID: the same after bs1-adopt: BackShot1's keyscript added,
# tab-separated as bs1-luks's lk_tab_edit writes it.
want_crypttab() {
    printf 'luks-%s\tUUID=%s\tnone\tluks,no-read-workqueue,no-write-workqueue,discard,keyscript=/usr/local/lib/backshot1/unlock-key\n' "$1" "$1"
}
# The record's fields as the rehearsal prints them (REC_FIELDS, run on the
# guest after sourcing /etc/backshot1/luks-unlock), and what bs1-adopt must
# have written for the volume's LUKS UUID.
REC_FIELDS='echo "family=$family generator=$generator volumes=$volumes label=$label path=$path fstype=$fstype"'
want_record() {
    echo "family=D generator=initramfs-tools volumes=luks-$1:$1:D label=$LABEL path=/backshot1/keys/disk-passphrase fstype=ext4"
}
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi hold xcheck zimaos"
# The ESP's files: those that the same installer and shim gave MX 25.3 on the
# a100, in AV Linux's own directory.
ESP_FILES="EFI/BOOT/BOOTX64.EFI EFI/BOOT/fbx64.efi EFI/BOOT/grubx64.efi EFI/BOOT/mmx64.efi
    EFI/AVL-MXe/BOOTX64.CSV EFI/AVL-MXe/fbx64.efi EFI/AVL-MXe/grub.cfg EFI/AVL-MXe/grubx64.efi EFI/AVL-MXe/mmx64.efi EFI/AVL-MXe/shimx64.efi
    EFI/debian/grub.cfg"

# --- Checks run on the installed system (the guest's shell expands them) ------------------

PID1='[ "$(cat /proc/1/comm)" = systemd ] && [ -d /run/systemd/system ] && ! grep -qE "(^| )init=" /proc/cmdline'
# $1: p3's LUKS UUID.
MOUNTED='dev() { readlink -f "$(findmnt -no SOURCE "$1")"; }
[ "$(dev /)" = "$(readlink -f "/dev/mapper/luks-$1")" ] && [ "$(findmnt -no TARGET --target /home)" = / ] &&
    [ "$(cryptsetup status "luks-$1" | sed -n "s/^ *device: *//p")" = "'"${TP}3"'" ] &&
    [ "$(dev /boot) $(dev /boot/efi)" = "'"${TP}2 ${TP}1"'" ] &&
    [ "$(for m in / /boot /boot/efi; do findmnt -no FSTYPE "$m"; done | paste -sd " " -)" = "ext4 ext4 vfat" ]'
# The swap file: round(sqrt(8 GiB)) = 3 GiB.  Whether zram is on beside it is
# only noted (SEEN).
SWAP='swapon --show=NAME --noheadings | grep -qx /swap/swap && [ "$(stat -c "%a %U %s" /swap/swap)" = "600 root 3221225472" ]'
UFW_OFF='LC_ALL=C ufw status | grep -qx "Status: inactive"'
RUNNING='for u in ssh avahi-daemon connman display-manager cron; do
    systemctl is-active -q "$u.service" || { echo "        not active: $u.service"; exit 1; }
done'
# tester's password, read from its file into perl: it fits /etc/shadow's hash.
TESTER='[ "$(id -u tester) $(stat -c "%a %U" /root/tester-password)" = "1000 600 root" ] && id -nG tester | tr " " "\n" | grep -qx sudo &&
    passwd -S root | grep -q "^root L" && ! id demo >/dev/null 2>&1 && [ ! -e /home/demo ] &&
    perl -e '\''chomp($p = <STDIN>); $h = (getpwnam("tester"))[1]; exit !(length($p) && crypt($p, $h) eq $h)'\'' </root/tester-password'
FACTS='set -x; cat /proc/1/comm; uname -r; cat /proc/cmdline; uptime
efibootmgr -v | grep -Ev "^ +(dp|data):"; findmnt -R /; swapon --show; free -m; df -h / /boot /boot/efi
for m in /dev/mapper/luks-*; do cryptsetup status "$m"; done
cat /etc/fstab /etc/crypttab; ufw status verbose; ps -eo pid,args
systemctl --failed --no-legend --plain; systemctl is-enabled zramswap.service; cat /etc/default/zramswap
systemctl status --no-pager connman.service; connmanctl services; ls -l /etc/resolv.conf; cat /etc/resolv.conf
cat /etc/adjtime; timedatectl; ip -br address; dmesg | tail -n 40'
# What nobody had seen when this was written, a line each; it fails nothing.
# one SEPARATOR ELSE: stdin on one line, or ELSE when it is empty.
SEEN='one() { x=$(paste -sd "$1" - | tr -s " \t" "  "); echo "${x:-$2}"; }
echo "failed units: $(systemctl --failed --no-legend --plain | sed "s/ .*//" | one " " none)"
echo "words before BOOT_IMAGE=: $(sed -n "s/ *BOOT_IMAGE=.*//p" /proc/cmdline | one " " none)"
echo "zram: $(swapon --show=NAME,SIZE --noheadings | grep zram | one ";" "no swap on it"); zramswap.service $(systemctl is-enabled zramswap.service 2>/dev/null | one " " unknown)"
echo "ConnMan: $(connmanctl state 2>/dev/null | sed "s/^ *//" | one "," unknown)"
echo "a name looked up: $(timeout 20 getent hosts deb.debian.org | one ";" "no answer")"
echo "/boot: $(df -h --output=avail,size,pcent /boot | tail -n 1 | sed "s/^ *//" | one " " unknown) (free, size, used)"'

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
[[ $(stat -Lc %s "$ISO") == "$ISO_BYTES" ]] || die "$ISO isn't $ISO_NAME: $(stat -Lc %s "$ISO") bytes, not $ISO_BYTES"
[[ -n $GUEST || ( -x $TOOLS/bko-holt && -x $TOOLS/rustic-bko ) ]] || die "no $TOOLS/bko-holt or $TOOLS/rustic-bko"
for f in OVMF_CODE_4M.secboot.fd OVMF_VARS_4M.fd ${GUEST:+OVMF_CODE_4M.fd}; do [[ -s $OVMF/$f ]] || die "no $OVMF/$f"; done
for c in qemu-system-x86_64 qemu-img ssh-keygen openssl sfdisk mkfs.ext4 python3; do command -v $c >/dev/null || die "no $c"; done
port_free() {
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$1" 2>/dev/null
}
[[ -n $GUEST ]] || port_free "$((PORT + 1))" || die "127.0.0.1:$((PORT + 1)) (bs1-qemu.py's) is taken: give another PORT"

K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C avlinux-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@avlinux-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'avlinux-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
PASS=$K/disk-passphrase
(umask 077; openssl rand -base64 64 | tr -dc 'a-z0-9' | head -c 24 >"$PASS")
[[ $(wc -c <"$PASS") -eq 24 ]] || die "a short passphrase came out of openssl; run again"

cp "$IMG" "$W/stick.img"
"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}" --host-key "$K/ssh_host_ed25519_key" "$W/stick.img" "$K/id_ed25519.pub" >/dev/null
qemu-img create -q -f qcow2 -F raw -b "$W/stick.img" "$W/stick.qcow2" 16G
D=${DISK_DIR:-$W}
mkdir -p "$D"
D=$(cd "$D" && pwd)
INTERNAL=$D/internal.qcow2
rm -f "$INTERNAL"
qemu-img create -q -f qcow2 "$INTERNAL" "$SIZE"
cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"
# The drive, empty: it is staged over SSH in the rescue boot.
rm -f "$W/drive.raw"
truncate -s 8G "$W/drive.raw"
sfdisk -q --label gpt "$W/drive.raw" <<<",,L"
mkfs.ext4 -q -F -L "$LABEL" -E offset=1048576 "$W/drive.raw" 8148M
# The scratch disks: two with one serial, and one that holds a KEYS_DIR.
for n in dup1 dup2 holder; do rm -f "$W/$n.raw"; truncate -s 64M "$W/$n.raw"; done
rm -rf "$W/holder.d"; mkdir -m 700 "$W/holder.d"
cp -p "$K/authorized_keys" "$K/ssh_host_ed25519_key" "$K/ssh_host_ed25519_key.pub" "$PASS" "$W/holder.d/"
mkfs.ext4 -q -F -d "$W/holder.d" "$W/holder.raw"
rm -rf "$W/holder.d"
scratch_sums() { sha256sum "$W/dup1.raw" "$W/dup2.raw" "$W/holder.raw" | cut -d' ' -f1 | paste -sd ' ' -; }
scratch_before=$(scratch_sums)
# The watch for any process whose command line or environment holds the
# passphrase while the bootstrap runs (five times a second).
cat >"$W/pw-watch.sh" <<'SH'
#!/bin/sh
# pw-watch.sh KEY_FILE HITS STOP: until STOP exists.
[ -s "$1" ] && [ -r "$1" ] || { echo "the watch has no key to look for" >>"$2"; exit 1; }
while [ ! -e "$3" ]; do
    grep -laF -f "$1" /proc/[0-9]*/cmdline /proc/[0-9]*/environ 2>/dev/null |
        while read -r f; do p=${f%/*}; echo "${p#/proc/} $(cat "$p/comm" 2>/dev/null) ${f##*/}"; done >>"$2"
    sleep 0.2
done
SH

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=avlinux-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=avlinux-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).  --foreground: ssh may
# read a terminal on stdin.
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
vm() {      # vm NAME rescue|drive|-: starts QEMU in the background (-: the disk alone)
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "nvme,drive=internal,serial=$SERIAL") n
    # Secure Boot's firmware with an empty store (off, but supported, as on
    # the a100).
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    # A guest's: a virtio disk, and, once it is installed, the firmware that
    # vm-run --no-secure-boot gives it.
    if [[ -n $GUEST ]]; then
        d[3]="virtio-blk-pci,drive=internal,serial=$SERIAL"
        [[ $2 == rescue ]] ||
            fw=(-machine q35 -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd")
    fi
    [[ $2 == - ]] ||
        d+=(-drive "if=none,id=drive,format=raw,file=$W/drive.raw" -device "usb-storage,bus=usb.0,drive=drive,serial=$LABEL")
    if [[ $2 == rescue ]]; then
        d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1")
        for n in dup1 dup2 holder; do
            d+=(-drive "if=none,id=$n,format=raw,file=$W/$n.raw"
                -device "virtio-blk-pci,drive=$n,serial=$(if [[ $n == holder ]]; then echo $HOLDER; else echo $DUP; fi)")
        done
    fi
    # SO_REUSEADDR: the last boot's TIME_WAIT sockets on the port (its ssh
    # sessions through the forward) are no conflict; a listener (another
    # VM's forward) still is.
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$PORT" 2>/dev/null ||
        die "127.0.0.1:$PORT is taken (another session's VM?): give another PORT"
    # The monitor, for the keyboard (type-luks-passphrase.py), and QMP, for
    # screendumps.
    rm -f "$W/monitor-$1.sock" "$W/qmp-$1.sock"
    # shellcheck disable=SC2054  # QEMU's own commas
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m "$MEMORY" -display none \
        -monitor "unix:$W/monitor-$1.sock,server,nowait" -qmp "unix:$W/qmp-$1.sock,server,nowait" \
        "${fw[@]}" -drive "if=pflash,format=raw,unit=1,file=$W/vars.fd" \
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
# vm_off USER CMD: CMD powers it off; then waits, and kills only this QEMU
# (OFF: whether it went off by itself).
OFF=
vm_off() {
    OFF=yes
    ON_TIMEOUT=60 on "$1" "$2" >/dev/null 2>&1 || true
    for _ in $(seq 180); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
    ! kill -0 "$qemu_pid" 2>/dev/null || { OFF=no; echo "  (QEMU didn't power off in 180 s: killed)"; }
    vm_kill
}
# vm_kill: this QEMU surely gone (TERM, then KILL) and reaped, its
# screendumps stopped; only then is qemu_pid cleared (a boot that never
# answers must not leave QEMU holding the port and the disks' locks).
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
# typer NAME DELAY...: the passphrase and Enter typed after each DELAY s;
# typer_stop ends it (once SSH answers).
typer_pid=
typer() {
    python3 "$HERE/../omarchy/type-luks-passphrase.py" "$W/monitor-$1.sock" "$PASS" "${@:2}" >"$W/typer-$1.log" 2>&1 &
    typer_pid=$!
}
typer_stop() { [[ -z $typer_pid ]] || kill "$typer_pid" 2>/dev/null || true; typer_pid=; }
# shot NAME TAG: the screen as WORK_DIR/screen-NAME-TAG.png, through QMP;
# shots NAME SECONDS...: one after each (in the background).  The kernel
# and cryptroot say nothing on the serial port (no console=ttyS0).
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
# no_leak DIR...: the passphrase in no file under the installed system's
# DIRs.  It goes there on ssh's stdin, never on a command line, into a file on
# /run's tmpfs while grep looks.  "checked" is said only by grep's status 1, all
# searched and nothing found: an ssh that fails, an empty pattern or a search
# that failed (status 2) is no pass, and grep's own words say why.  The system
# is running, so a log rotated away under grep fails a search too: one that
# failed is made again, three in all, 5 s apart.  A leak ends it at once.
no_leak() {
    local out
    out=$(on root "umask 077; f=\$(mktemp /run/bko-pw.XXXXXX) && cat >\$f && [ \$(wc -c <\$f) = 24 ] &&
        for try in 1 2 3; do
            [ \$try = 1 ] || sleep 5
            rc=0; leaks=\$(grep -rlaF -f \$f $* 2>\$f.err) || rc=\$?
            [ -z \"\$leaks\" ] && [ \$rc -gt 1 ] || break
        done &&
        if [ -z \"\$leaks\" ] && [ \$rc = 1 ]; then echo checked; else echo \"\$leaks (grep: \$rc)\"; cat \$f.err; fi
        rm -f \$f \$f.err" <"$PASS" || true)
    [[ $out == checked ]] || echo "        in, or not looked for: $(paste -sd ' ' - <<<"$out")"
    [[ $out == checked ]]
}
# no_pass FILE...: the passphrase in none of these logs of ours.  A log that
# isn't there is no pass (grep's status 2).
no_pass() { local rc=0; grep -qaF -f "$PASS" "$@" || rc=$?; [[ $rc == 1 ]]; }
trap 'typer_stop; vm_kill' EXIT

echo "== rescue: the stick, a blank $SERIAL, the drive, three scratch disks"
vm rescue rescue
shots rescue 60
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
# The drive staged as a testbed's is.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$LABEL $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the drive on the stick"
t0=$SECONDS
put "$HERE/avlinux-bootstrap.sh" "$P/avlinux-bootstrap.sh" 755
put "$ISO" "$P/$ISO_NAME" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
put "$W/pw-watch.sh" "$R/pw-watch.sh" 700
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"

echo "== rescue: the refusals (refusals.log)"
rm -f "$W/refusals.log"
# refused WHAT PATTERN SERIAL ISO KEYS_DIR: the bootstrap stops, saying
# PATTERN last, before it writes anything.
refused() {
    local out rc=0
    out=$(ON_TIMEOUT=600 on backotter "sudo -n bash $P/avlinux-bootstrap.sh $3 $4 $5 $HOST" </dev/null 2>&1) || rc=$?
    printf '== %s: exit %s\n%s\n' "$1" "$rc" "$out" >>"$W/refusals.log"
    check "refused: $1 ($(tail -n 1 <<<"$out"))" \
        sh -c 'test "$1" -ne 0 && printf "%s\n" "$2" | tail -n 1 | grep -qE "$3"' _ "$rc" "$out" "$2"
}
on backotter "sudo -n sh -c 'echo x >$R/short.iso && truncate -s $ISO_BYTES $R/other.iso && mkdir -p $R/holder &&
    mount -o ro,noload /dev/disk/by-id/virtio-$HOLDER $R/holder'" || die "couldn't set up the refusals on the stick"
refused "an ISO of another size" "short\.iso is 2 bytes, not $ISO_BYTES" "$SERIAL" "$R/short.iso" "$KD"
refused "an ISO of the right size with other bytes" "other\.iso's sha256 is [0-9a-f]{64}, not " "$SERIAL" "$R/other.iso" "$KD"
refused "a serial no disk has" "not exactly one disk has serial NOSUCHSERIAL0 \(found: none\)" NOSUCHSERIAL0 "$P/$ISO_NAME" "$KD"
refused "a serial two disks share" "not exactly one disk has serial $DUP \(found: /dev/vd[a-z] /dev/vd[a-z]\)" "$DUP" "$P/$ISO_NAME" "$KD"
drive_serial=$(on backotter "lsblk -dno SERIAL \"/dev/\$(lsblk -no PKNAME \"\$(findmnt -no SOURCE $B)\")\"" | tr -d '[:space:]') || drive_serial=""
if [[ -n $drive_serial ]]; then
    refused "a USB disk (the drive)" "/dev/sd[a-z] \(serial $drive_serial\) is a USB disk" "$drive_serial" "$P/$ISO_NAME" "$KD"
else
    echo "  note  lsblk gives the drive no serial: the USB refusal not tried"
fi
refused "the disk holding KEYS_DIR" "$R/holder is on /dev/vd[a-z]" "$HOLDER" "$P/$ISO_NAME" "$R/holder"
check "the target is still blank" on backotter "sudo -n cmp -s -n 16777216 /dev/zero $TDEV && ! ls ${TP}[1-9]* >/dev/null 2>&1"
on backotter "sudo -n umount $R/holder" || true
[[ -z $GUEST ]] || check "the guest's disk passes for one that doesn't rotate, as the a100's" \
    on backotter "sudo -n sh -c 'q=/sys/block/${TDEV##*/}/queue/rotational; echo 0 >\$q && grep -qx 0 \$q'"

echo "== rescue: the install (bootstrap.log)"
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'setsid -f sh $R/pw-watch.sh $KD/disk-passphrase $R/pw-hits $R/pw-stop </dev/null >/dev/null 2>&1; cd / && bash $P/avlinux-bootstrap.sh $SERIAL $P/$ISO_NAME $KD $HOST'" </dev/null >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  avlinux-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^image: |^copied |^ +(new|upgraded|removed): ' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "avlinux-bootstrap.sh ran to the end" grep -qx BKO-AVL-INSTALL-OK "$W/bootstrap.log"
on backotter "sudo -n sh -c 'touch $R/pw-stop; sleep 1; cat $R/pw-hits'" >"$W/pw-hits.txt" 2>&1 || echo "the watch never ran" >>"$W/pw-hits.txt"
check "no process had the passphrase in its command line or environment: $(sort -u "$W/pw-hits.txt" | tr '\n' ' ')" test ! -s "$W/pw-hits.txt"
check "the passphrase is in neither log" no_pass "$W/bootstrap.log" "$W/console-rescue.log"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|/dev/mapper/luks-'"
check "no luks- mapping is left" on backotter "! ls /dev/mapper | grep -q '^luks-'"
check "nothing of the bootstrap's /run/bko-avlinux is left" on backotter "! findmnt -rn -o TARGET | grep -qE '^/run/bko-avlinux(/|\$)' && ! test -e /run/bko-avlinux"
check "no process's mount namespace still holds it" on backotter "sudo -n sh -c '! grep -qsE \" /run/bko-avlinux[ /]\" /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-avlinux|linuxfs\")\"'"
# nvram_first FILE: in efibootmgr -v's FILE, BootOrder starts with "AVL-MXe",
# \EFI\AVL-MXe\shimx64.efi, its only entry.
nvram_first() {
    local first
    first=$(sed -n 's/^BootOrder: *\([0-9A-Fa-f]\{4\}\).*/\1/p' "$1")
    [[ -n $first && $(grep -cE '^Boot[0-9A-Fa-f]{4}\*? AVL-MXe[[:space:]]' "$1") == 1 ]] &&
        grep -E "^Boot$first\*? AVL-MXe[[:space:]]" "$1" | grep -qiF '\EFI\AVL-MXe\shimx64.efi'
}
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "the boot order starts with the one entry \"AVL-MXe\", \\EFI\\AVL-MXe\\shimx64.efi" nvram_first "$W/efibootmgr-rescue.txt"
if ((${#fails[@]} == 0)); then
    on backotter "sudo -n sh -c 'mkdir -p $R/esp && mount -o ro ${TP}1 $R/esp'" || true
    refused "the target with its ESP mounted" "something on $TDEV is mounted" "$SERIAL" "$P/$ISO_NAME" "$KD"
    check "the ESP is as it was after that" on backotter "sudo -n test -s $R/esp/EFI/AVL-MXe/shimx64.efi"
    on backotter "sudo -n umount $R/esp" || true
fi
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'
check "the refusals wrote nothing on the scratch disks" test "$(scratch_sums)" = "$scratch_before"

# booted NAME: what every boot of the installed disk is checked for (facts in
# WORK_DIR/NAME-facts.txt), then the notes (NAME-seen.txt).  Sets ROOT_LUKS.
ROOT_LUKS=''
booted() {
    local n=$1 cur state
    ROOT_LUKS=$(on root "cryptsetup luksUUID ${TP}3" || true)
    state=$(ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' 2>/dev/null || true)
    check "$n: systemd says that the boot is over: ${state:-no answer in 300 s}" grep -qxE 'running|degraded' <<<"$state"
    on root "$FACTS" >"$W/$n-facts.txt" 2>&1 || true
    check "$n: PID 1 is systemd" on root "$PID1"
    check "$n: / is ext4 on the LUKS volume of p3, /home in it, /boot on p2, the ESP on p1" on root "set -- '$ROOT_LUKS'; $MOUNTED"
    check "$n: the 3 GiB swap file is on" on root "$SWAP"
    check "$n: ufw is off, as in the image" on root "$UFW_OFF"
    check "$n: sshd, avahi-daemon, ConnMan, the display manager and cron are active" on root "$RUNNING"
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "$n: the firmware booted Boot$cur, \"AVL-MXe\", \\EFI\\AVL-MXe\\shimx64.efi" \
        sh -c 'test -n "$1" && grep -E "^Boot$1\*? AVL-MXe[[:space:]]" "$2" | grep -qiF "\\EFI\\AVL-MXe\\shimx64.efi"' _ "$cur" "$W/$n-facts.txt"
    on root "$SEEN" >"$W/$n-seen.txt" 2>&1 || true
    sed 's/^/  note  /' "$W/$n-seen.txt"
}

# installed: the first boot's checks of what the installer makes.
installed() {
    local uuids f disk="a disk of the a100's size"
    [[ -z $GUEST ]] || disk="a 32 GiB disk"
    on root "sfdisk -d $TDEV" >"$W/sfdisk.txt" 2>&1 || true
    check "the partition table is minstall's on $disk (sfdisk.txt)" test "$(table_of <"$W/sfdisk.txt")" = "$TABLE"
    check "p3 is LUKS2" on root "cryptsetup luksDump ${TP}3 | grep -qE '^Version:[[:space:]]+2\$'"
    check "the labels are EFI-SYSTEM, boot and rootAVL-MXe25" \
        test "$(on root "for d in ${TP}1 ${TP}2 /dev/mapper/luks-$ROOT_LUKS; do blkid -s LABEL -o value \$d; done" | paste -sd ' ' -)" = "EFI-SYSTEM boot rootAVL-MXe25"
    uuids=$(on root "for p in 2 1; do blkid -s UUID -o value $TP\$p; done" | paste -sd ' ' - || true)
    on root 'cat /etc/fstab' >"$W/fstab" 2>&1 || true
    on root 'cat /etc/crypttab' >"$W/crypttab" 2>&1 || true
    want_fstab "$ROOT_LUKS" "${uuids% *}" "${uuids#* }" >"$W/fstab.want"
    installer_crypttab "$ROOT_LUKS" >"$W/crypttab.want"
    check "fstab is minstall's, to the byte" cmp "$W/fstab.want" "$W/fstab"
    check "crypttab is minstall's, to the byte" cmp "$W/crypttab.want" "$W/crypttab"
    on root 'cat /etc/lsb-release /etc/os-release /etc/hostname /etc/default/locale /etc/timezone /etc/minstall.conf; readlink /etc/localtime /usr/sbin/init; id tester; ls -la / /root /home
             find /boot -type f | sort; grep -E "^GRUB_" /etc/default/grub; grep -E "^\s*(menuentry|submenu|linux) " /boot/grub/grub.cfg
             lsblk -o NAME,SIZE,TYPE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE; mokutil --sb-state; dpkg-query -W openssh-server openssh-client ufw cryptsetup connman' \
        >"$W/install-facts.txt" 2>&1 || true
    check "it is AV Linux on $KVER, with Debian 13's os-release, named $HOST" \
        on root "grep -qx DISTRIB_ID=AVL_MXe /etc/lsb-release && grep -qx ID=debian /etc/os-release && grep -qx 'VERSION_ID=\"13\"' /etc/os-release && test \"\$(uname -r) \$(cat /proc/sys/kernel/hostname)\" = '$KVER $HOST'"
    # The kernel puts its own CONFIG_CMDLINE before GRUB's words.
    check "GRUB's words on the kernel's command line: root by UUID, ro quiet threadirqs splash" \
        on root "grep -qxE '([^ ]+ +)*BOOT_IMAGE=/vmlinuz-${KVER//[.+]/.} root=UUID=[0-9a-f-]{36} ro quiet threadirqs splash ?' /proc/cmdline"
    for f in $ESP_FILES; do check "the ESP has $f" on root "test -s /boot/efi/$f"; done
    check "tester is uid 1000 and in sudo, and its password fits; root is locked; the live user is gone" on root "$TESTER"
    check "nothing of the build or the live system is left" \
        on root 'for f in /usr/sbin/policy-rc.d /etc/default/grub.d/zz-bko-build-no-os-prober.cfg /live/linux /mnt/antiX; do [ ! -e "$f" ] || { echo "        still there: $f"; exit 1; }; done'
    on root 'sshd -T | grep -i "^permitrootlogin"' >"$W/avlinux-sshd.txt" 2>&1 || true
    check "sshd lets root in by key only: $(cat "$W/avlinux-sshd.txt")" grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/avlinux-sshd.txt"
    check "the passphrase is in no file of /etc, /root, /var/log or /boot" no_leak /etc /root /var/log /boot
}

BS1=$B/backshot1
MOUNT_DRIVE="mkdir -p $B; for i in \$(seq 15); do mount -t ext4 LABEL=$LABEL $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/systemd/sleep.conf.d/* /root/.ssh/authorized_keys 2>&1'
LUKS_FILES='sha256sum /etc/crypttab /etc/initramfs-tools/hooks/backshot1 /boot/initrd.img-* /etc/backshot1/luks-unlock /etc/backshot1/orig/* /usr/local/lib/backshot1/* 2>&1'
# adopt: BackShot1 staged on the drive, as `backshot1 stage` does on a
# testbed's (the keys are there already, from the rescue boot), then bs1-adopt
# twice.
adopt() {
    local names=() rc x f0=${#fails[@]}
    check "the drive mounts on the installed system" on root "$MOUNT_DRIVE && mkdir -p $BS1/bin $BS1/runs"
    printf 'SOURCE_HOST=%s\nINTERNAL_SERIAL=%s\nBACKUP_LABEL=%s\nBACKUP_FSTYPE=ext4\n' "$HOST" "$SERIAL" "$LABEL" >"$W/bs1.conf"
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
    on root ". /etc/backshot1/luks-unlock && $REC_FIELDS" >"$W/luks-record.txt" 2>&1 || true
    cat "$W/luks-record.txt"
    check "the record: $(want_record "$ROOT_LUKS")" grep -qxF "$(want_record "$ROOT_LUKS")" "$W/luks-record.txt"
    on root 'cat /etc/crypttab' >"$W/crypttab.adopted" 2>&1 || true
    want_crypttab "$ROOT_LUKS" >"$W/crypttab.adopted.want"
    check "crypttab's line has BackShot1's keyscript added, and nothing else changed" cmp "$W/crypttab.adopted.want" "$W/crypttab.adopted"
    on root 'cat /etc/backshot1/orig/%etc%crypttab' >"$W/crypttab.orig" 2>&1 || true
    check "the installer's crypttab is kept for --luks-off" cmp "$W/crypttab.want" "$W/crypttab.orig"
    check "the keyscript is the drive's bs1-unlock-key" \
        on root "test -x /usr/local/lib/backshot1/unlock-key && cmp -s /usr/local/lib/backshot1/unlock-key $BS1/bs1-unlock-key && test -x /etc/initramfs-tools/hooks/backshot1"
    on root 'lsinitramfs "/boot/initrd.img-$(uname -r)" | sed "s|^\./||"' >"$W/initrd-list.txt" 2>&1 || true
    # (ext4, the drive's file system, is built into this kernel.)
    check "the remade initramfs has the keyscript, the record and the USB storage driver" \
        sh -c 'for f in "usr/local/lib/backshot1/unlock-key" "etc/backshot1/luks-unlock" ".*/usb-storage\.ko(\.[a-z]+)?"; do
                   grep -qE "^$f\$" "$1" || { echo "        not there: $f"; exit 1; }
               done' _ "$W/initrd-list.txt"
    on root 'd=$(mktemp -d /tmp/bko-initrd.XXXXXX) && unmkinitramfs "/boot/initrd.img-$(uname -r)" "$d" &&
             find "$d" -path "*/cryptroot/crypttab" -exec cat {} +; rc=$?; rm -rf "$d"; exit $rc' >"$W/initrd-crypttab.txt" 2>&1 || true
    check "its cryptroot/crypttab gives the volume BackShot1's keyscript" \
        grep -qE "^luks-${ROOT_LUKS}[[:space:]].*keyscript=/usr/local/lib/backshot1/unlock-key" "$W/initrd-crypttab.txt"
    on root "$ADOPT_FILES; $LUKS_FILES" >"$W/adopt-files.txt" || true
    set +e
    on root "sh $BS1/bs1-adopt" >"$W/adopt-2.log" 2>&1
    rc=$?
    set -e
    on root "$ADOPT_FILES; $LUKS_FILES" >"$W/adopt-files-2.txt" || true
    check "a second bs1-adopt changes nothing and remakes nothing" \
        sh -c 'test "$1" = 0 && grep -q "unchanged; the initramfs isn'\''t remade" "$2" && cmp -s "$3" "$4"' _ "$rc" "$W/adopt-2.log" "$W/adopt-files.txt" "$W/adopt-files-2.txt"
    check "the passphrase is in neither adopt log" no_pass "$W/adopt.log" "$W/adopt-2.log"
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    if [[ -n $GUEST ]]; then
        echo "== avlinux: the guest's disk alone, from NVRAM, the passphrase typed"
        vm avlinux -
    else
        echo "== avlinux: the disk and the drive, from NVRAM, the passphrase typed"
        vm avlinux drive
    fi
    typer avlinux "${TYPE_AT[@]}"
    shots avlinux 20 40 70 120
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        booted avlinux
        installed
        if ((${#fails[@]} == 0)); then
            if [[ -n $GUEST ]]; then
                echo "== $GUEST: the guest's setup (guest-setup.log)"
                set +e
                ON_TIMEOUT=1800 on root 'bash -s' <"$AVL_GUEST_SETUP" >"$W/guest-setup.log" 2>&1
                rc=$?
                set -e
                check "the guest's setup ran (exit $rc)" test "$rc" = 0
                check "the passphrase is not in guest-setup.log" no_pass "$W/guest-setup.log"
            else
                echo "== avlinux: BackShot1's bs1-adopt, twice"
                adopt
                on root "umount $B" || true
            fi
        fi
        vm_off root 'systemctl poweroff'
        [[ -z $GUEST ]] || check "the guest powered off by itself" test "$OFF" = yes
    else
        typer_stop
        echo "  FAIL  the installed disk never answered on SSH (screen-avlinux-*.png, typer-avlinux.log)"
        fails+=(avlinux-boot)
    fi
    vm_kill
fi
if [[ -n $GUEST ]]; then
    if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
    echo INSTALLED
    exit 0
fi

if ((${#fails[@]} == 0)); then
    echo "== avlinux-drive: the disk and the drive again, nothing typed"
    t0=$SECONDS
    vm avlinux-drive drive
    shots avlinux-drive 20 35 50 80 120
    if wait_ssh root 300; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, nothing typed"
        booted avlinux-drive
        on root "$MOUNT_DRIVE && bash $BS1/bs1-verify --unlock" >"$W/unlock-drive.txt" 2>&1 || true
        cat "$W/unlock-drive.txt"
        check "bs1-verify --unlock: UNLOCK=drive, the volume by the drive's key" \
            sh -c 'for l in UNLOCK=drive "  luks-$2 drive"; do grep -qxF "$l" "$1" || exit 1; done' _ "$W/unlock-drive.txt" "$ROOT_LUKS"
        on root "umount $B" || true
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the disk never answered on SSH with the drive and nothing typed (screen-avlinux-drive-*.png)"
        fails+=(avlinux-drive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)); then
    echo "== bs1: bs1-qemu.py on the installed disk (bs1-qemu.log)"
    G=$W/guest
    rm -rf "$G"; mkdir -m 700 "$G"
    ln -s "$INTERNAL" "$G/avlinux.qcow2"
    # Relative: it still holds when a failed run's WORK_DIR is moved.
    ln -s ../keys/disk-passphrase "$G/luks-passphrase"
    cp "$K/id_ed25519" "$G/id_ed25519"
    cp "$W/vars.fd" "$G/uefi-vars.fd"
    # --guest-vars without --no-secure-boot: this store, on the firmware
    # above.
    echo "--uefi --guest-vars uefi-vars.fd --memory $MEMORY" >"$G/vm-run-options"
    # --adopted: adopted above, so its first boot too opens from its drive;
    # typed only at the boots without the drive.
    BS1_W=$D/bs1
    set +e
    python3 "$HERE/backshot1/bs1-qemu.py" "$IMG" "$G" "$TOOLS" "$BS1_W" --port "$((PORT + 1))" \
        --adopted --luks-typed --luks-monitor --discard-on-pass >"$W/bs1-qemu.log" 2>&1
    rc=$?
    set -e
    grep -E '^(==|  FAIL|PASS|FAILED|  \(LUKS)' "$W/bs1-qemu.log" | tail -n 60 || true
    check "bs1-qemu.py passes (exit $rc; bs1-qemu.log, $BS1_W)" test "$rc" = 0
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
# A pass deletes the bulk (and the copies of the keys on the drives).
rm -f "$W/stick.img" "$W/stick.qcow2" "$W/drive.raw" "$W/dup1.raw" "$W/dup2.raw" "$W/holder.raw" "$INTERNAL"
echo PASS
