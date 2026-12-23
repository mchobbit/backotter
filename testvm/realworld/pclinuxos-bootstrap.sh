#!/usr/bin/env bash
# Install PCLinuxOS 2026.11 (KDE) on a real machine from the BackOtter rescue
# stick, as PCLinuxOS's own installer does (mylive-install's Automated
# layout, replayed by testvm/pclinuxos/install.sh, which builds the test
# guests too), for BackShot1: docs/design/pclinuxos.md, "BackShot1 on the
# A100 (PC8, optional)".  As root, on the stick (never on an installed
# system):
#
#   pclinuxos-bootstrap.sh [--detach] SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the stick's, not the one ISO or KEYS_DIR
#             is on
#   ISO       pclinuxos64-kde-2026.11.iso (pinned by SHA-256 below), in a
#             directory that also holds the pinned openssh-server RPM (the ISO
#             has no sshd), in rpms/ or beside the ISO (where backshot1
#             bootstrap --input puts every input) and, beside the ISO or beside this
#             script, install.sh (testvm/pclinuxos/install.sh); each run's
#             log is kept there as install-DATE-exitRC.log, and the wiped
#             disk's partition GUIDs in old-partuuids until a run gets as far
#             as the NVRAM (so a writable directory)
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login) and ssh_host_ed25519_key{,.pub} (the fixed host key)
#   HOSTNAME  the installed system's host name (BackShot1's: a100)
#   --detach  in the background, past a dropped SSH connection: the log, pid
#             and exit status in /run/bko-pclinuxos/ (install.log, pid,
#             exit; exit is written last)
#
# Nothing is fetched: the ISO and the RPM are all it needs.  One run at a
# time (flock on /run/bko-pclinuxos/lock).  It runs in a mount namespace of
# its own, so nothing it mounts (install.sh's live root, the target) is seen
# or held by anything else on the stick.  Rerunnable after a failure: every
# run starts again from the wipe.  Stopped by TERM, HUP or INT (kill $(cat
# /run/bko-pclinuxos/pid)), it ends install.sh first, then cleans up, and
# exits 128 and the signal's number.
#
# The disk, the installer's layout (GPT, its own MB units): a 300 MB ESP at
# /boot/EFI, 1024 MB swap, ext4 / (30 GB, the rest of the disk under 100 GB)
# and, from 100 GB, ext4 /home on the rest; no LUKS (the installer offers
# none, Decision 3).  GRUB by the installer's bare grub2-install:
# EFI/pclinuxos/grubx64.efi, its NVRAM entry "pclinuxos", no EFI/BOOT
# fallback.  os-prober stays off for the install's own grub2-mkconfig runs
# (install.sh --no-os-prober), so the stick and the backup drive stay out of
# grub.cfg.  Runlevel 5 with SDDM, as a real install has it; nobody logs in.
#
# On top of the installer's: the host name, openssh-server with sshd on,
# root by key only (root's password '*'; the image's is the live session's
# well-known one), the fixed host key (the image ships one set of SSH host
# keys for every PCLinuxOS there is: they go), a user "tester" with a random
# password in /root/tester-password (mode 600, printed nowhere).
#
# Checked before it says it is done: the NVRAM entry names this disk's ESP
# and is first in BootOrder; the kernel has the disk's drivers built in, or
# its image holds them (nvme and nvme_core for an NVMe disk, ahci and sd_mod
# for a SATA one); it has the driver of one of the wired interfaces the stick
# sees (igc, e1000e, ...); the image's init makes the root device from / 's
# UUID; grub.cfg boots a kernel and names no other disk's system; the host
# key, by cmp.  Prints BKO-PCLINUXOS-INSTALL-OK.
# pclinuxos-bootstrap-qemu.sh rehearses it in QEMU.

set -euo pipefail
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
export LC_ALL=C

USAGE="usage: pclinuxos-bootstrap.sh [--detach] SERIAL ISO KEYS_DIR HOSTNAME"
# make-bootstrap.sh's pins (PCLINUXOS_ISO_SHA256, PCLINUXOS_SSH_RPM*).
ISO_SHA256=8844514243f1923dd4f03a4e8bff89f52c4c0998aa4bd910eb0b836a91a85dbb
SSH_RPM=openssh-server-9.8p1-2pclos2024.x86_64.rpm
SSH_RPM_SHA256=9e8317306ca7e022215230a08e68b7d502d38bcc2f3445aa17451014b808f5ae
STATE=/run/bko-pclinuxos
BOOT_LABEL=pclinuxos
BOOT_LOADER='\EFI\pclinuxos\grubx64.efi'
SECURE_BOOT_VAR=/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c

die() { echo "pclinuxos-bootstrap: $*" >&2; exit 1; }

# secure_boot_on VAR: whether efivarfs's SecureBoot variable VAR (the EFI
# global variable GUID's) says on: its value, the byte after the four of
# attributes, is 1.  No variable: off; 0: off.  Fails closed: a variable
# that is there but can't be read, isn't four bytes of attributes and one
# of value, or holds anything else dies rather than passing for off.  od
# reads the whole variable, no -j or -N: the rescue's od (Ubuntu 26.10's
# uutils 0.12) fails "cannot skip past end of combined input" on an
# efivarfs file it is asked to skip in, where GNU od reads it.
secure_boot_on() {
    local out b=() x
    [[ -e $1 || -L $1 ]] || return 1
    out=$(od -An -t u1 -v "$1" 2>&1) || die "can't read $1 (${out//$'\n'/ }): whether Secure Boot is on can't be told"
    read -r -d '' -a b <<<"$out" || true
    for x in ${b[@]+"${b[@]}"}; do
        [[ $x =~ ^[0-9]+$ ]] || die "can't read $1 (od said: ${out//$'\n'/ }): whether Secure Boot is on can't be told"
    done
    (( ${#b[@]} == 5 )) || die "can't read $1: ${#b[@]} bytes, not four of attributes and one of value, so whether Secure Boot is on can't be told"
    case ${b[4]} in
        1) return 0 ;;
        0) return 1 ;;
        *) die "$1's value is ${b[4]}, not 0 or 1: whether Secure Boot is on can't be told" ;;
    esac
}
say() { echo "== $(date -u +%H:%M:%S) $*"; }

# holder DEV: the whole disk DEV is on.  find_disk SERIAL DIR...: the one
# whole disk whose serial is SERIAL, on stdout; not a USB disk, nor one
# that holds a DIR or the stick (/cdrom).
holder() { lsblk -snlpo NAME,TYPE "$1" 2>/dev/null | awk '$2 == "disk" { print $1 }'; }
find_disk() {
    local disks d src s=$1
    shift
    disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$s" '$2 == "disk" && $3 == s { print $1 }')
    [[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] || die "not exactly one disk has serial $s (found: $(paste -sd ' ' - <<<"${disks:-none}"))"
    d=$disks
    [[ $(lsblk -dno TRAN "$d" | tr -d ' ') != usb ]] || die "$d (serial $s) is a USB disk"
    for src in "$@"; do
        [[ $(holder "$(findmnt -nro SOURCE --target "$src")") != "$d" ]] || die "$src is on $d"
    done
    if src=$(findmnt -nro SOURCE /cdrom 2>/dev/null) && [[ -n $src ]]; then
        [[ $(holder "$src") != "$d" ]] || die "the stick is on $d"
    fi
    echo "$d"
}
part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }
# wired_ifaces [SYS]: the wired Ethernet interfaces SYS (/sys/class/net)
# has, by name: a device behind them, type 1, not wireless.
wired_ifaces() {
    local d=${1:-/sys/class/net} i
    for i in "$d"/*; do
        [[ -e $i/device && $(cat "$i/type" 2>/dev/null) == 1 && ! -e $i/wireless && ! -e $i/phy80211 ]] || continue
        echo "${i##*/}"
    done
}
# nic_driver IFACE [SYS]: the kernel module (else the driver) behind IFACE.
nic_driver() {
    local d=${2:-/sys/class/net}/$1/device/driver m
    if m=$(readlink -f "$d/module") && [[ -n $m && -e $m ]]; then echo "${m##*/}"; return 0; fi
    m=$(readlink -f "$d") && [[ -n $m && -e $m ]] || return 1
    echo "${m##*/}"
}
# disk_modules TRAN: the drivers a root disk on that transport (lsblk's TRAN)
# needs, by module file name.
disk_modules() {
    case $1 in
        nvme) echo nvme nvme-core ;;
        sata) echo ahci sd_mod ;;
        *) return 1 ;;
    esac
}
# has_module MODDIR NAME: kernel MODDIR (/lib/modules/K) has module NAME
# built in or as a file (- and _ alike, as modprobe takes them).
has_module() {
    local re=${2//[-_]/[-_]}
    grep -qE "/$re\.ko" "$1/modules.builtin" 2>/dev/null ||
        [[ -n $(find "$1" \( -name "${2//-/_}.ko*" -o -name "${2//_/-}.ko*" \) -print -quit 2>/dev/null) ]]
}
# find_rpm DIR: the pinned openssh-server RPM, in DIR/rpms/ or in DIR.
find_rpm() {
    local f
    for f in "$1/rpms/$SSH_RPM" "$1/$SSH_RPM"; do
        [[ -s $f ]] && { echo "$f"; return 0; }
    done
    return 1
}
# find_installer ISO SELF: install.sh, beside the ISO (the drive's
# backshot1/pclinuxos/), beside this script, or in the repository.
find_installer() {
    local f
    for f in "$(dirname "$1")/install.sh" "$(dirname "$2")/install.sh" "$(dirname "$2")/../pclinuxos/install.sh"; do
        [[ -s $f ]] && { readlink -f "$f"; return 0; }
    done
    return 1
}
# stale_entries GUIDS: the Boot#### numbers of efibootmgr -v's lines (stdin)
# that name one of those partitions (lower-case GUIDs, spaces between).
stale_entries() {
    local line low u
    while IFS= read -r line; do
        [[ $line =~ ^Boot([0-9A-Fa-f]{4})[*\ ] ]] || continue
        low=$(tr 'A-F' 'a-f' <<<"$line")
        for u in $1; do
            if [[ $low == *"$u"* ]]; then echo "${line:4:4}"; break; fi
        done
    done
    return 0
}
# record_partuuids DISK FILE: DISK's partitions' GUIDs, lower-case, added to
# FILE and synced.  recorded_partuuids FILE: those in FILE, spaces between.
record_partuuids() { lsblk -rno PARTUUID "$1" | awk 'NF' | tr 'A-F' 'a-f' >>"$2" && sync "$2"; }
recorded_partuuids() { { grep -E '^[0-9a-f-]{36}$' "$1" || true; } | sort -u | paste -sd ' ' -; }
# main_entry GUID: the Boot#### number of the entry labelled $BOOT_LABEL
# whose loader is $BOOT_LOADER on partition GUID, in efibootmgr -v (stdin).
main_entry() {
    awk -v g="$1" -v l="$BOOT_LABEL" -v f="$(tr '[:upper:]\\' '[:lower:]/' <<<"$BOOT_LOADER")" '
        /^Boot[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f]/ {
            n = substr($1, 5, 4); lbl = $2; low = tolower($0); gsub(/\\/, "/", low)
            if (lbl == l && index(low, g) && index(low, f)) { print n; exit } }'
}

# --- Arguments ------------------------------------------------------------------------
detach=no
pos=()
for arg in "$@"; do
    case $arg in
        --detach) detach=yes ;;
        -*) die "$USAGE" ;;
        *) pos+=("$arg") ;;
    esac
done
[[ ${#pos[@]} -eq 4 ]] || die "$USAGE"
SERIAL=${pos[0]} ISO=${pos[1]} KEYS=${pos[2]} HOSTNAME_=${pos[3]}
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOSTNAME_ =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOSTNAME_\" isn't a plain host name"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
SELF=$(readlink -f "$0")
INPUTS=$(dirname "$ISO")
# Where the script was started from (--detach runs a copy of it in RAM).
FROM=${BKO_PCLINUXOS_FROM:-$SELF}
# Not the caller's directory: on the drive, it would keep it busy all run.
cd /
[[ $EUID -eq 0 ]] || die "run it as root"

# take_lock: $STATE/lock, flock'd on fd 9 for the whole run; the detached
# run inherits its parent's fd 9 (the same lock) and takes it again.
take_lock() {
    command -v flock >/dev/null || die "the stick has no flock"
    [[ /proc/$$/fd/9 -ef $STATE/lock ]] || exec 9>"$STATE/lock"
    flock -n 9 || die "already running as pid $(cat "$STATE/pid" 2>/dev/null || echo '?') ($STATE/lock is held)"
}
mkdir -p "$STATE"
take_lock

if [[ $detach == yes ]]; then
    rm -f "$STATE/exit" "$STATE/pid"
    # A copy in RAM, so the run doesn't read a script replaced under it.
    cp "$SELF" "$STATE/pclinuxos-bootstrap.sh"
    BKO_PCLINUXOS_LOGGED=1 BKO_PCLINUXOS_FROM=$FROM setsid nohup bash "$STATE/pclinuxos-bootstrap.sh" "${pos[@]}" >"$STATE/install.log" 2>&1 </dev/null &
    sleep 2      # the run writes its own pid
    echo "detached: pid $(cat "$STATE/pid" 2>/dev/null || echo '?'), log $STATE/install.log, exit status in $STATE/exit"
    exit 0
fi

# A mount namespace of its own (the lock's fd 9 and the log go along).
if [[ -z ${BKO_PCLINUXOS_NS:-} ]]; then
    command -v unshare >/dev/null || die "the stick has no unshare"
    [[ -d /sys/firmware/efi ]] || die "this system wasn't booted by UEFI"
    # Before it, so that it stays mounted on the stick.
    findmnt -rn /sys/firmware/efi/efivars >/dev/null || mount -t efivarfs efivarfs /sys/firmware/efi/efivars
    BKO_PCLINUXOS_NS=1 BKO_PCLINUXOS_FROM=$FROM exec unshare --mount --propagation private bash "$SELF" "${pos[@]}"
fi
unset BKO_PCLINUXOS_NS
echo $$ >"$STATE/pid"
rm -f "$STATE/exit"
if [[ -z ${BKO_PCLINUXOS_LOGGED:-} ]]; then
    : >"$STATE/install.log"
    # tee lives on past a dropped SSH connection or Ctrl-C, and the log keeps all of it.
    exec > >(trap '' HUP INT PIPE TERM; exec tee --output-error=warn -a "$STATE/install.log") 2>&1
fi
unset BKO_PCLINUXOS_LOGGED

DISK="" T=$STATE/target INSTALL_PID=""
# run_installer ARG...: install.sh, in a session of its own (its process group
# is INSTALL_PID), in the background: bash runs a trap while it waits for it,
# but not while a foreground command runs.
run_installer() {
    setsid bash "$INSTALLER" "$@" </dev/null &
    INSTALL_PID=$!
    wait "$INSTALL_PID" || die "install.sh failed (exit $?)"
    INSTALL_PID=""
}
# (The process alone: killed before it was setsid.)
installer_alive() { kill -0 -- "-$INSTALL_PID" 2>/dev/null || kill -0 "$INSTALL_PID" 2>/dev/null; }
# stop_installer: an install.sh that hasn't ended well, and all it started,
# stopped and gone (its own cleanup included; killed after a minute), and what
# is left of its mounts, with the ISO's loop device.
stop_installer() {
    local i=0 m
    [[ -n $INSTALL_PID ]] || return 0
    if installer_alive; then
        echo "pclinuxos-bootstrap: stopping install.sh" >&2
        kill -TERM -- "-$INSTALL_PID" 2>/dev/null || kill -TERM "$INSTALL_PID" 2>/dev/null
    fi
    # To its end: until then it may write to the disk, and reads the ISO.
    while installer_alive; do
        if ((++i % 60 == 0)); then
            echo "pclinuxos-bootstrap: install.sh still runs after $i s: killing it" >&2
            kill -KILL -- "-$INSTALL_PID" 2>/dev/null
        fi
        sleep 1
    done
    findmnt -rno TARGET | grep '^/tmp/bko-pclos\.' | sort -r | while read -r m; do umount -l "$m" 2>/dev/null; done
    for ((i = 0; i < 10; i++)); do
        [[ -n $(losetup -j "$ISO" 2>/dev/null) ]] || break
        sleep 1
    done
    INSTALL_PID=""
}
unmount_all() {
    findmnt -rn "$T" >/dev/null || return 0
    umount -R "$T" 2>/dev/null || umount -R -l "$T" || true
}
# release_disk: swap, crypt mappings, LVs and arrays on DISK off and closed,
# the deepest first, again for as long as that takes some away: what one
# pass can't close (a thin pool while a thin LV is on it) or has no name of
# its own (a pool's -tpool, _tdata and _tmeta, an array's sub-LVs, which go
# with their LV) may be gone after it.  Says what is left.
release_disk() {
    local n t left was=""
    [[ -n $DISK ]] || return 0
    while :; do
        while read -r n t; do
            swapoff "$n" 2>/dev/null || true
            case $t in
                crypt) cryptsetup close "$n" ;;
                lvm) lvchange -an "$n" ;;
                raid*|linear) mdadm --stop "$n" ;;
            esac >/dev/null 2>&1 || true
        done < <(lsblk -nlpo NAME,TYPE "$DISK" | tac | awk '!seen[$1]++')
        left=$(lsblk -nlpo NAME,TYPE "$DISK" | awk '$2 ~ /^(crypt|lvm|raid.*|linear)$/ && !seen[$1]++ { print $1 }')
        [[ -n $left ]] || return 0
        [[ $left != "$was" ]] || { echo "pclinuxos-bootstrap: still open on $DISK: $(paste -sd ' ' - <<<"$left")" >&2; return 1; }
        was=$left
    done
}
on_exit() {
    local rc=$?
    set +e
    trap '' HUP PIPE INT TERM
    stop_installer
    unmount_all
    release_disk
    rmdir "$T" 2>/dev/null
    if [[ $rc -ne 0 ]]; then echo "pclinuxos-bootstrap: FAILED (exit $rc)" >&2; fi
    # The log beside the ISO too: /run is gone at the next boot.
    if [[ -d $INPUTS && -s $STATE/install.log ]]; then
        cp "$STATE/install.log" "$INPUTS/install-$(date -u +%Y%m%d-%H%M%S)-exit$rc.log" 2>/dev/null
        sync
    fi
    # Last, and whole: whoever waits for it may unplug the drive at once.
    echo "$rc" >"$STATE/exit.tmp" && mv -f "$STATE/exit.tmp" "$STATE/exit"
}
trap on_exit EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

# --- Where we are, and what we were given -----------------------------------------------
[[ -f /cdrom/.disk/backotter.json ]] || die "this isn't the BackOtter rescue stick (no /cdrom/.disk/backotter.json)"
if secure_boot_on "$SECURE_BOOT_VAR"; then
    die "Secure Boot is on: turn it off in the firmware's setup for PCLinuxOS (it has no shim)"
fi
for t in sha256sum wipefs blockdev blkid lsblk findmnt efibootmgr chroot udevadm swapoff mountpoint base64 cmp tac od setsid losetup; do
    command -v "$t" >/dev/null || die "the stick has no $t"
done
grep -qw overlay /proc/filesystems || modprobe overlay || die "this stick has no overlayfs"
grep -qw squashfs /proc/filesystems || modprobe squashfs || die "this stick has no squashfs"
say "stick: kernel $(uname -r)"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do [[ -s $KEYS/$f ]] || die "no $KEYS/$f"; done
[[ -s $ISO ]] || die "no $ISO"
RPM=$(find_rpm "$INPUTS") || die "no $SSH_RPM in $INPUTS/rpms/ or $INPUTS"
INSTALLER=$(find_installer "$ISO" "$FROM") || die "no install.sh beside $ISO or $FROM (testvm/pclinuxos/install.sh)"
mapfile -t IFACES < <(wired_ifaces /sys/class/net)
[[ ${#IFACES[@]} -gt 0 ]] || die "the stick sees no wired network interface, so the installed system would have none configured"
NICS=()
for i in "${IFACES[@]}"; do NICS+=("$(nic_driver "$i" || echo unknown)"); done
say "checking the RPM and the ISO"
[[ $(sha256sum <"$RPM" | cut -d' ' -f1) == "$SSH_RPM_SHA256" ]] || die "$RPM doesn't match its pinned SHA-256"
sum=$(sha256sum <"$ISO" | cut -d' ' -f1)
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's SHA-256 is $sum, not the pinned $ISO_SHA256"
DISK=$(find_disk "$SERIAL" "$INPUTS" "$KEYS") || exit 1
TRAN=$(lsblk -dno TRAN "$DISK" | tr -d ' ')
DISK_MODS=$(disk_modules "$TRAN") || die "$DISK's transport is \"${TRAN:-none}\": the checks know NVMe's and SATA's drivers only"
say "target: $DISK ($SERIAL, $TRAN, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' ')), host name $HOSTNAME_, wired: ${IFACES[*]} (${NICS[*]}), install.sh $(sha256sum <"$INSTALLER" | cut -c1-12)"

# --- Wipe --------------------------------------------------------------------------------
unmount_all
release_disk || die "can't release what's open on $DISK"
mounted=$(lsblk -lnpo NAME,MOUNTPOINTS "$DISK" | awk 'NF > 1' || true)
[[ -z $mounted ]] || die "something on $DISK is still mounted: $(paste -sd ';' - <<<"$mounted")"
say "erasing $DISK"
lsblk -o NAME,SIZE,TYPE,FSTYPE,LABEL "$DISK"
# The old partitions' GUIDs: firmware entries that name them go below.
# Beside the ISO, added to and synced before the wipe: a run that wiped the
# disk and failed has recorded the earlier system's for the next.
ledger=$INPUTS/old-partuuids
record_partuuids "$DISK" "$ledger" || die "can't record $DISK's partition GUIDs in $ledger"
old_partuuids=$(recorded_partuuids "$ledger")
lsblk -lnpo NAME "$DISK" | sort -r | xargs -r wipefs -aq
sectors=$(blockdev --getsz "$DISK")
dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none
blockdev --rereadpt "$DISK" 2>/dev/null || true
udevadm settle

# --- The installer's steps ---------------------------------------------------------------
say "install.sh"
t0=$SECONDS
run_installer --firmware uefi --hostname "$HOSTNAME_" --user tester --no-os-prober \
    --rpm "$RPM" "$SSH_RPM_SHA256" "$DISK" auto "$ISO"
say "install.sh took $((SECONDS - t0)) s"

# --- The target again (install.sh has unmounted it): identity, then the checks -----------
ESP=$(part 1) ROOTP=$(part 3) HOMEP=$(part 4)
udevadm settle
[[ $(blkid -s TYPE -o value "$ESP") == vfat && $(blkid -s TYPE -o value "$ROOTP") == ext4 ]] || die "$ESP and $ROOTP aren't the installer's ESP and /"
mkdir -p "$T"
mount -t ext4 "$ROOTP" "$T"
[[ ! -b $HOMEP ]] || mount -t ext4 "$HOMEP" "$T/home"
mount -t vfat "$ESP" "$T/boot/EFI"
for d in dev proc sys; do mount --rbind "/$d" "$T/$d"; done
in_t() { chroot "$T" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
grep -qx 'ID=pclinuxos' "$T/etc/os-release" || die "the target's os-release isn't PCLinuxOS's"

say "identity: root's login, the fixed host key, tester's password"
in_t usermod -p '*' root
install -d -m 700 -o 0 -g 0 "$T/root/.ssh"
install -m 600 -o 0 -g 0 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -d -m 755 "$T/etc/ssh/sshd_config.d"
printf '# BackShot1: root by key only (pclinuxos-bootstrap.sh)\nPermitRootLogin prohibit-password\n' >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
# The image's own host keys (dated 2012 and 2016) are every install's.
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_t ssh-keygen -A >/dev/null
(umask 077; head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20 >"$T/root/tester-password")
# -c: shadow's own, not PAM's (whose pam_chauthtok fails on a pipe here).
{ printf 'tester:'; cat "$T/root/tester-password"; } | in_t chpasswd -c SHA512
in_t chkconfig --add sshd
in_t chkconfig sshd on
in_t sshd -t || die "the target's sshd rejects its configuration"

say "checks"
grep -qx "$HOSTNAME_" "$T/etc/hostname" || die "/etc/hostname isn't $HOSTNAME_"
grep -qx "HOSTNAME=$HOSTNAME_" "$T/etc/sysconfig/network" || die "/etc/sysconfig/network has no HOSTNAME=$HOSTNAME_"
grep -q '^id:5:initdefault:' "$T/etc/inittab" || die "the default runlevel isn't 5"
for s in sshd avahi-daemon messagebus NetworkManager dm; do
    ls "$T"/etc/rc.d/rc5.d/S*"$s" >/dev/null 2>&1 || die "$s isn't started in runlevel 5"
done
root_uuid=$(blkid -s UUID -o value "$ROOTP")
mapfile -t KVERS < <(ls "$T/lib/modules")
[[ ${#KVERS[@]} -gt 0 && -n ${KVERS[0]} ]] || die "no kernel in $T/lib/modules"
for k in "${KVERS[@]}"; do
    img=/boot/initrd-$k.img
    [[ -s $T$img ]] || die "no $img"
    # (The target's own zcat and cpio.)
    files=$(in_t sh -c "zcat $img | cpio -it --quiet")
    init=$(in_t sh -c "zcat $img | cpio -i --quiet --to-stdout init")
    [[ $(head -n 1 <<<"$init") == '#!/bin/nash' ]] || die "$img's init isn't nash's"
    grep -qE "^mkrootdev .*UUID=$root_uuid" <<<"$init" || die "$img's init doesn't make the root device from UUID=$root_uuid: $(grep '^mkrootdev' <<<"$init" || echo 'no mkrootdev')"
    for m in $DISK_MODS; do
        re=${m//[-_]/[-_]}
        if grep -qE "/$re\.ko" "$T/lib/modules/$k/modules.builtin"; then echo "$k: $m is built into the kernel"
        elif grep -qE "(^|/)$re\.ko" <<<"$files"; then echo "$k: $m is in $img"
        else die "$k: $m ($TRAN disk) is neither built in nor in $img"
        fi
    done
    # The network BackShot1 reaches it by: one wired interface's driver.
    nic=""
    for n in "${NICS[@]}"; do
        if has_module "$T/lib/modules/$k" "$n"; then nic=$n; break; fi
    done
    [[ -n $nic ]] || die "$k has no driver for the wired interfaces ${IFACES[*]} (${NICS[*]}): the installed system would have no network"
    echo "$k: $nic, the driver of a wired interface, is there"
    echo "$img: $(grep '^mkrootdev' <<<"$init")"
done
cfg=$T/boot/grub2/grub.cfg
grep -q "^[[:space:]]*linux[[:space:]].*root=UUID=$root_uuid" "$cfg" || die "/boot/grub2/grub.cfg boots no kernel with root=UUID=$root_uuid"
! grep -qE '^[[:space:]]*(menuentry|submenu) .*(\(on /dev/|BackOtter|osprober)' "$cfg" || die "/boot/grub2/grub.cfg lists another disk's system (os-prober ran)"
[[ ! -e $T/etc/default/grub.d/zz-bko-build-no-os-prober.cfg ]] || die "install.sh left its os-prober drop-in"
[[ -s $T/boot/EFI/EFI/pclinuxos/grubx64.efi ]] || die "grub2-install put no EFI/pclinuxos/grubx64.efi on the ESP"
cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" &&
    cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key"
[[ $(stat -c '%a %u:%g' "$T/etc/ssh/ssh_host_ed25519_key") == '600 0:0' ]] || die "/etc/ssh/ssh_host_ed25519_key isn't mode 600, owner 0"

say "the installed system"
sed 's/^/fstab: /' "$T/etc/fstab"
grep -m1 -E '^[[:space:]]*linux[[:space:]]' "$cfg" | sed 's/^[[:space:]]*/grub.cfg: /'
prefix=$(grep -aoE '\(,gpt[0-9]+\)/[!-~]*grub2' "$T/boot/EFI/EFI/pclinuxos/grubx64.efi" | head -n 1 || true)
echo "GRUB's prefix: ${prefix:-none found}"
(cd "$T/boot/EFI" && find . -type f | sed 's|^\./|ESP: |')
for i in "$T"/etc/sysconfig/network-scripts/ifcfg-eth*; do echo "${i##*/}: $(paste -sd ' ' - <"$i")"; done
ls -l "$T/boot"
lsblk -o NAME,SIZE,FSTYPE,PARTTYPE,UUID "$DISK"
df -h "$T" "$T/home" "$T/boot/EFI"
sync
unmount_all

# --- NVRAM --------------------------------------------------------------------------------
say "NVRAM: stale entries for the old partitions (${old_partuuids:-none})"
esp_guid=$(lsblk -no PARTUUID "$ESP" | tr 'A-F' 'a-f')
for n in $(efibootmgr -v | stale_entries "$old_partuuids"); do
    echo "deleting Boot$n ($(efibootmgr | sed -n "s/^Boot$n\\*\\{0,1\\} *//p" | cut -f1))"
    efibootmgr -q -b "$n" -B || die "can't delete Boot$n"
done
main=$(efibootmgr -v | main_entry "$esp_guid")
[[ -n $main ]] || { efibootmgr -v >&2; die "grub2-install made no NVRAM entry $BOOT_LABEL for $BOOT_LOADER on $ESP ($esp_guid)"; }
order=$(efibootmgr | awk '/^BootOrder:/ { print $2 }')
if [[ $order != "$main"* ]]; then
    rest=$(tr ',' '\n' <<<"$order" | awk -v a="$main" 'NF && toupper($1) != toupper(a)' | paste -sd ',' -)
    efibootmgr -q -o "$main${rest:+,$rest}" || die "can't set BootOrder"
fi
ev=$(efibootmgr -v) || die "efibootmgr -v failed"
grep -E "^(BootCurrent|BootNext|BootOrder|Boot$main)" <<<"$ev" || true
[[ $(awk '/^BootOrder:/ { print $2 }' <<<"$ev") == "$main"* ]] || die "BootOrder doesn't start with $main"
# Their entries are gone: the next run records this disk's own.
rm -f "$ledger"
sync
say "PCLinuxOS is on $DISK: $BOOT_LABEL is Boot$main, first in BootOrder"
echo BKO-PCLINUXOS-INSTALL-OK
