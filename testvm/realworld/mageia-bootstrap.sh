#!/usr/bin/env bash
# Install Mageia 10 on a real machine from the BackOtter rescue stick, laid
# out as DrakX lays out the mageia10 guest, with Mageia's own urpmi run from
# the Live Xfce ISO's root (docs/design/mageia.md, "BackShot1 on the A100",
# M8).  As root, on the stick (never on an installed system):
#
#   mageia-bootstrap.sh [--luks] [--detach] SERIAL INPUTS_DIR KEYS_DIR HOSTNAME
#
#   SERIAL      the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#               not a USB disk, not the stick's, not the one INPUTS_DIR or
#               KEYS_DIR is on
#   INPUTS_DIR  Mageia-10-Live-Xfce-x86_64.iso (pinned by SHA-512 below: its
#               signed .sha512 is checked on a farm host, README "Mageia:
#               DrakX, msec and shorewall"); urpmi's package cache is kept in
#               INPUTS_DIR/urpmi-cache, each run's log in
#               INPUTS_DIR/install-DATE-exitRC.log, and the wiped disk's
#               partition GUIDs in INPUTS_DIR/old-partuuids until a run gets
#               as far as the NVRAM (an absolute path; BackShot1's is
#               <drive>/backshot1/mageia)
#   KEYS_DIR    BackShot1's keys/ on the backup drive: authorized_keys (root's
#               login), ssh_host_ed25519_key{,.pub} (the fixed host key) and,
#               with --luks, disk-passphrase (an absolute path)
#   HOSTNAME    the installed system's host name (BackShot1's: a100)
#   --luks      / on LUKS2 behind a plain ext4 /boot (below)
#   --detach    in the background, past a dropped SSH connection: the log,
#               pid and exit status in /run/bko-mageia/ (install.log, pid,
#               exit; exit is written last, once the log's copy is in
#               INPUTS_DIR)
#
# One run at a time (flock on /run/bko-mageia/lock), from / (never the
# caller's directory, which may be on the drive).  Everything it mounts is
# under /run/bko-mageia/mnt, a private tmpfs, never on /mnt: the backup
# drive (/mnt/bs1-backup) stays where it is and visible all run.
#
# Where it runs: the Live ISO loop-mounted, its root /loopbacks/distrib.sqfs
# (What M1 found) under a tmpfs overlay, chrooted into with the stick's
# /dev, /proc and /sys, a /run of its own and the stick's resolv.conf.  The
# target is mounted at that root's /target.  Its file systems are made with
# the live root's mkfs (Mageia's e2fsprogs and dosfstools, so DrakX's
# defaults); everything else that runs in the target runs chrooted into it.
#
# The disk (WIPED in full), DrakX's own layout (the mageia10 guest's):
#   p1  300 MiB ESP (EFI System), FAT32, at /boot/EFI (iocharset=utf8)
#   p2  ext4 / (relatime,acl)
#   p3  4 GiB swap, at the end; resume=UUID= on the command line and
#       /etc/dracut.conf.d/51-mageia-resume.conf, as DrakX writes them
# With --luks:
#   p1  the same ESP
#   p2  1 GiB ext4 /boot, plain (DrakX refuses an encrypted / without one)
#   p3  LUKS2 (cryptsetup's defaults: argon2id, aes-xts-plain64), crypt_root
#       in crypttab (UUID, key field none, luks), ext4 / in it
#   p4  4 GiB swap, plain
#   Mageia's dracut leaves systemd out of the initramfs (omit_dracutmodules
#   " network systemd ": What M2 found), and then BackShot1 can only be
#   attended (bs1-luks: "dracut without its systemd module").  So --luks
#   writes /etc/dracut.conf.d/99-bko-mageia-systemd.conf, which takes
#   systemd out of that omit and adds systemd and crypt: systemd-cryptsetup
#   opens crypt_root (rd.luks.uuid on GRUB's command line, crypttab put in
#   the image by install_items: Mageia's isn't host-only), asking "Please enter passphrase for disk ..." on the
#   screen until bs1-adopt's family S gives it the drive's key.  The
#   passphrase is KEYS_DIR/disk-passphrase's bytes (printf '%s', no final
#   newline; 8 to 512 printable ASCII, since it is typed at the first boot),
#   read only by the stick's cryptsetup through --key-file, by its path:
#   never printed, logged, copied, put on a command line or in an
#   environment, and never in the installed system.
#
# The packages: urpmi --urpmi-root /target from Mageia's online media
# (urpmi.addmedia --distrib --mirrorlist, Core Release and Core Updates;
# GPG checks on, the key from the media), so the stick needs its wired
# network: basesystem, the desktop kernel, dracut, grub2-efi, cryptsetup,
# openssh, avahi, shorewall, msec, initscripts' network with dhcpcd,
# drakx-net, harddrake and Xfce (task-xfce, lightdm).  Then the target's
# media are made what the guest's first boot leaves: urpmi.addmedia
# --distrib --mirrorlist '$MIRRORLIST' (kept as they are if that fails).
#
# The boot side, chrooted into the target: dracut for each kernel
# (/boot/initrd-K.img), grub2-install --target=x86_64-efi
# --efi-directory=/boot/EFI --bootloader-id=mageia --no-nvram (so
# EFI/mageia/grubx64.efi only, no EFI/BOOT fallback, as DrakX), DrakX's
# /boot/grub2/install.sh (the 13 bytes "grub2-install") and
# /etc/default/grub, grub2-mkconfig.  The NVRAM entry "mageia" for
# \EFI\mageia\grubx64.efi is made with the stick's efibootmgr and put first
# in BootOrder, after deleting entries labelled mageia or naming the wiped
# disk's old partitions.
#
# Set at install time, so that bs1-adopt over SSH works at once: the host
# name (/etc/hostname), root's authorized_keys (root's password locked:
# '*'), the fixed host key, sshd and avahi-daemon enabled, "PermitRootLogin
# without-password" at the top of the main sshd_config (msec's own value,
# marked "# BackShot1" as bs1-adopt marks it), shorewall on as drakx-net
# configures it (zones net and fw, each wired interface in net, policy net
# all DROP, rules.drakx ACCEPT net fw tcp 22 and udp 5353), and DrakX's
# ifcfg-NAME (DHCP) for each wired interface the stick sees.  The time
# zone UTC, the US keymap, LANG en_US.UTF-8, the graphical target.
#
# BKO_MAGEIA_KERNEL_ARGUMENTS (unset on a real machine): kernel arguments
# appended to GRUB_CMDLINE_LINUX_DEFAULT.  The QEMU rehearsal sets
# "console=ttyS0,115200n8" (with --luks "console=ttyS0,115200n8
# console=tty0": the prompt on the screen, where its keyboard types).
# BKO_MAGEIA_MIRRORLIST: the mirror list urpmi.addmedia reads, default
# Mageia's (https://mirrors.mageia.org/api/mageia.10.x86_64.list);
# BKO_MAGEIA_MIRROR: one mirror's distrib/10/x86_64 URL instead of a list.
#
# Rerunnable after a failure: every run starts again from the wipe.  Stopped
# by TERM, HUP or INT (a detached run: kill $(cat /run/bko-mageia/pid); it
# ignores the other two), it ends the install first, then cleans up, and
# exits 128 and the signal's number.
# Prints BKO-MAGEIA-INSTALL-OK.  mageia-bootstrap-qemu.sh [--luks]
# rehearses it in QEMU.

set -euo pipefail
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
export LC_ALL=C

USAGE="usage: mageia-bootstrap.sh [--luks] [--detach] SERIAL INPUTS_DIR KEYS_DIR HOSTNAME"
ISO=Mageia-10-Live-Xfce-x86_64.iso
# Its .sha512, checked against Mageia's signed .sha512.gpg (What M1 found).
ISO_SHA512=11ffc1b21ca684fbd0ab42b6da69aee92c1fff65f89f317d9202d7d0f590aabd2b48e65ae6551f0e8009261e8152b3d797b47db07bbe0e865b3af58a10ca24d1
SQFS=loopbacks/distrib.sqfs
ESP_MIB=300
BOOT_MIB=1024
SWAP_MIB=4096
STATE=/run/bko-mageia
MNT=$STATE/mnt                  # a private tmpfs: nothing under it reaches other namespaces
MAP=crypt_root
BOOT_LABEL=mageia
BOOT_LOADER='\EFI\mageia\grubx64.efi'
SECURE_BOOT_VAR=/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c
MIRRORLIST_DEFAULT=https://mirrors.mageia.org/api/mageia.10.x86_64.list
PACKAGES="basesystem urpmi kernel-desktop-latest dracut grub2-efi grub2-common efibootmgr cryptsetup
          openssh-server openssh-clients avahi lib64nss-mdns2 shorewall msec python3 initscripts dhcpcd
          drakx-net drakxtools-backend harddrake rootfiles locales-en dosfstools e2fsprogs task-xfce"
SYSTEMD_DROPIN=/etc/dracut.conf.d/99-bko-mageia-systemd.conf

die() { echo "mageia-bootstrap: $*" >&2; exit 1; }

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

# check_passphrase FILE: its shape, never its bytes: 8 to 512 of them,
# printable ASCII (typed at the first boot's prompt), no newline.
check_passphrase() {
    local n
    n=$(wc -c <"$1" | tr -d ' ')
    (( n >= 8 && n <= 512 )) || die "$1 is $n bytes: 8 to 512, please"
    [[ $(tail -c 1 "$1" | od -An -tx1 | tr -d ' ') != 0a ]] || die "$1 ends with a newline: it must be printf '%s' PASSPHRASE"
    [[ $(tr -dc '\r\n' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a newline or CR in it"
    [[ $(LC_ALL=C tr -d ' -~' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a character that isn't printable ASCII: it must be typeable at the boot prompt"
}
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

# --- Arguments ------------------------------------------------------------------------
luks=no detach=no
pos=()
args=()       # the arguments but --detach, for the detached run
while [[ $# -gt 0 ]]; do
    case $1 in
        --luks) luks=yes; args+=("$1"); shift ;;
        --detach) detach=yes; shift ;;
        -*) die "$USAGE" ;;
        *) pos+=("$1"); args+=("$1"); shift ;;
    esac
done
[[ ${#pos[@]} -eq 4 ]] || die "$USAGE"
SERIAL=${pos[0]} INPUTS=${pos[1]} KEYS=${pos[2]} HOSTNAME_=${pos[3]}
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOSTNAME_ =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOSTNAME_\" isn't a plain host name"
[[ $INPUTS == /* && $KEYS == /* ]] || die "INPUTS_DIR and KEYS_DIR take absolute paths"
CMDLINE=${BKO_MAGEIA_KERNEL_ARGUMENTS:-}
[[ $CMDLINE =~ ^[A-Za-z0-9=,._:/\ -]*$ ]] || die "BKO_MAGEIA_KERNEL_ARGUMENTS has characters a kernel argument here can't"
MIRRORLIST=${BKO_MAGEIA_MIRRORLIST:-$MIRRORLIST_DEFAULT}
MIRROR=${BKO_MAGEIA_MIRROR:-}
for u in "$MIRRORLIST" "$MIRROR"; do
    [[ -z $u || $u =~ ^https?://[A-Za-z0-9._~:/%+-]+$ ]] || die "\"$u\" isn't a plain http(s) URL"
done
SELF=$(readlink -f "$0")
# Not the caller's directory: on the drive, it would keep it busy all run.
cd /

# take_lock: $STATE/lock, flock'd on fd 9 for the whole run: one install at
# a time, and no second one truncates a running one's log.  The detached
# run inherits its parent's fd 9 (the same lock) and takes it again.
take_lock() {
    command -v flock >/dev/null || die "the stick has no flock"
    [[ /proc/$$/fd/9 -ef $STATE/lock ]] || exec 9>"$STATE/lock"
    flock -n 9 || die "already running as pid $(cat "$STATE/pid" 2>/dev/null || echo '?') ($STATE/lock is held)"
}

# --- Detaching ------------------------------------------------------------------------
if [[ $detach == yes ]]; then
    [[ $EUID -eq 0 ]] || die "run it as root"
    mkdir -p "$STATE"
    take_lock
    rm -f "$STATE/exit" "$STATE/pid"
    # A copy in RAM, so the run doesn't read a script replaced under it.
    cp "$SELF" "$STATE/mageia-bootstrap.sh"
    BKO_MAGEIA_LOGGED=1 setsid nohup bash "$STATE/mageia-bootstrap.sh" "${args[@]}" >"$STATE/install.log" 2>&1 </dev/null &
    sleep 2      # the run writes its own pid
    echo "detached: pid $(cat "$STATE/pid" 2>/dev/null || echo '?'), log $STATE/install.log, exit status in $STATE/exit"
    exit 0
fi

[[ $EUID -eq 0 ]] || die "run it as root"
mkdir -p "$STATE"
take_lock      # before the trap: a refused run cleans up nothing of the other's
echo $$ >"$STATE/pid"
rm -f "$STATE/exit"
if [[ -z ${BKO_MAGEIA_LOGGED:-} ]]; then
    : >"$STATE/install.log"
    # tee lives on past a dropped SSH connection or Ctrl-C, so on_exit's
    # cleanup isn't cut short by a SIGPIPE, and the log keeps all of it.
    exec > >(trap '' HUP INT PIPE TERM; exec tee --output-error=warn -a "$STATE/install.log") 2>&1
fi
unset BKO_MAGEIA_LOGGED

# --- Cleanup: what a failed run leaves, undone; also the first thing a rerun does ------
DISK="" R=$MNT/root T=$MNT/root/target STEPS_PID=""
# run_steps: install_steps (below: everything that writes), in a process group
# of its own (STEPS_PID), in the background: bash runs a trap while it waits
# for it, but not while a foreground command runs.  Exits as it does, if it
# fails.
run_steps() {
    set -m
    install_steps </dev/null &
    STEPS_PID=$!
    set +m
    wait "$STEPS_PID" || exit $?
    STEPS_PID=""
}
steps_alive() { kill -0 -- "-$STEPS_PID" 2>/dev/null; }
# stop_steps: steps that haven't ended well, and all they started, stopped
# and gone (killed after a minute): until then they may write to the disk,
# and read the ISO.  (What a package's scripts put in a session of its own is
# unmount_all's.)
stop_steps() {
    local i=0
    [[ -n $STEPS_PID ]] || return 0
    if steps_alive; then
        echo "mageia-bootstrap: stopping the install" >&2
        kill -TERM -- "-$STEPS_PID" 2>/dev/null
    fi
    while steps_alive; do
        if ((++i % 60 == 0)); then
            echo "mageia-bootstrap: the install still runs after $i s: killing it" >&2
            kill -KILL -- "-$STEPS_PID" 2>/dev/null
        fi
        sleep 1
    done
    STEPS_PID=""
}
# in_chroot_procs: processes whose root is the live root or the target
# (urpmi's, a scriptlet's daemon): ours, by where they are, never by name.
in_chroot_procs() {
    local p r
    for p in /proc/[0-9]*; do
        r=$(readlink "$p/root" 2>/dev/null) || continue
        [[ $r == "$R" || $r == "$T" ]] && echo "${p#/proc/}"
    done
    return 0
}
unmount_all() {
    local pids i
    findmnt -rn "$MNT" >/dev/null || return 0
    pids=$(in_chroot_procs)
    if [[ -n $pids ]]; then
        echo "stopping $(wc -w <<<"$pids") processes left running in the chroot"
        # shellcheck disable=SC2086
        kill $pids 2>/dev/null || true
        sleep 2
        pids=$(in_chroot_procs)
        # shellcheck disable=SC2086
        [[ -z $pids ]] || kill -9 $pids 2>/dev/null || true
        for ((i = 0; i < 10; i++)); do
            [[ -n $(in_chroot_procs) ]] || break
            sleep 1
        done
    fi
    umount -R "$MNT" 2>/dev/null || umount -R -l "$MNT" || true
}
# release_disk: swap and crypt mappings on DISK off and closed.
release_disk() {
    local n t
    [[ -n $DISK ]] || return 0
    while read -r n t; do
        [[ $t == crypt || $t == part ]] || continue
        swapoff "$n" 2>/dev/null || true
    done < <(lsblk -lnpo NAME,TYPE "$DISK")
    for n in $(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 == "crypt" { print $1 }' | sort -r); do
        cryptsetup close "$n" || return 1
    done
}
on_exit() {
    local rc=$? i
    set +e
    trap '' HUP PIPE INT TERM
    stop_steps
    unmount_all
    # The ISO's loop device goes a moment after a lazy unmount.
    for ((i = 0; i < 10; i++)); do
        [[ -n $(losetup -j "$INPUTS/$ISO" 2>/dev/null) ]] || break
        sleep 1
    done
    release_disk
    rmdir "$MNT" 2>/dev/null
    if [[ $rc -ne 0 ]]; then echo "mageia-bootstrap: FAILED (exit $rc)" >&2; fi
    # The log into INPUTS_DIR too: /run is gone at the next boot.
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

# --- Where we are ---------------------------------------------------------------------
[[ -f /cdrom/.disk/backotter.json ]] || die "this isn't the BackOtter rescue stick (no /cdrom/.disk/backotter.json)"
[[ -d /sys/firmware/efi ]] || die "this system wasn't booted by UEFI"
findmnt -rn /sys/firmware/efi/efivars >/dev/null || mount -t efivarfs efivarfs /sys/firmware/efi/efivars
if secure_boot_on "$SECURE_BOOT_VAR"; then
    die "Secure Boot is on: turn it off in the firmware's setup for Mageia (docs/design/mageia.md)"
fi
for t in sha512sum cryptsetup sfdisk wipefs blockdev blkid lsblk findmnt efibootmgr chroot udevadm getent swapoff losetup; do
    command -v "$t" >/dev/null || die "the stick has no $t"
done
grep -qw overlay /proc/filesystems || modprobe overlay || die "this stick has no overlayfs"
grep -qw squashfs /proc/filesystems || modprobe squashfs || die "this stick has no squashfs"
say "stick: kernel $(uname -r)"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do [[ -s $KEYS/$f ]] || die "no $KEYS/$f"; done
KEY=$KEYS/disk-passphrase
if [[ $luks == yes ]]; then
    [[ -s $KEY ]] || die "--luks needs the passphrase in $KEY (printf '%s' PASSPHRASE, no final newline)"
    check_passphrase "$KEY"
fi
[[ -s $INPUTS/$ISO ]] || die "no $INPUTS/$ISO"
mapfile -t IFACES < <(wired_ifaces /sys/class/net)
[[ ${#IFACES[@]} -gt 0 ]] || die "the stick sees no wired network interface: the install needs one (and so does the installed system)"
host=${MIRROR:-$MIRRORLIST}; host=${host#*://}; host=${host%%[:/]*}
getent ahosts "$host" >/dev/null || die "$host doesn't resolve: the install needs the stick's wired network"
say "the ISO's SHA-512"
sum=$(sha512sum <"$INPUTS/$ISO" | cut -d' ' -f1)
[[ $sum == "$ISO_SHA512" ]] || die "$INPUTS/$ISO's SHA-512 is $sum, not the pinned $ISO_SHA512"
mkdir -p "$INPUTS/urpmi-cache"

DISK=$(find_disk "$SERIAL" "$INPUTS" "$KEYS") || exit 1
ESP=$(part 1)
if [[ $luks == yes ]]; then BOOTP=$(part 2) ROOTP=$(part 3) SWAPP=$(part 4); else BOOTP="" ROOTP=$(part 2) SWAPP=$(part 3); fi
say "target: $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' ')), $([[ $luks == yes ]] && echo 'LUKS2 /' || echo 'plain'), host name $HOSTNAME_, wired: ${IFACES[*]}"

# --- The install: all of it from here on, run by run_steps (not indented) ---------------
install_steps() {
# --- The live root --------------------------------------------------------------------
unmount_all
release_disk || die "can't release what's open on $DISK"
! [[ -e /dev/mapper/$MAP ]] || die "/dev/mapper/$MAP is open, and not on $DISK"
mkdir -p "$MNT"
mount -t tmpfs -o size=2G,mode=0755 bko-mageia "$MNT"
# Private: /run is shared, and the mounts below would otherwise be copied
# into every service's own mount namespace (pika-bootstrap.sh's first run).
mount --make-private "$MNT"
mkdir -p "$MNT"/{iso,lower,upper,work,root}
mount -o loop,ro "$INPUTS/$ISO" "$MNT/iso"
[[ -s $MNT/iso/$SQFS ]] || die "the ISO has no $SQFS"
mount -o loop,ro -t squashfs "$MNT/iso/$SQFS" "$MNT/lower"
mount -t overlay overlay -o "lowerdir=$MNT/lower,upperdir=$MNT/upper,workdir=$MNT/work" "$R"
grep -qx 'ID=mageia' "$R/etc/os-release" || die "the ISO's live root isn't Mageia"
# chroot_mounts ROOT: /dev, /proc and /sys from the stick, a /run and /tmp of its own.
chroot_mounts() {
    mkdir -p "$1"/{dev,proc,sys,run,tmp}
    mount --rbind /dev "$1/dev"; mount --make-rslave "$1/dev"
    mount -t proc proc "$1/proc"
    mount --rbind /sys "$1/sys"; mount --make-rslave "$1/sys"
    mount -t tmpfs -o mode=0755 run "$1/run"
    if [[ -d /run/udev ]]; then mkdir -p "$1/run/udev"; mount --bind /run/udev "$1/run/udev"; fi
    mount -t tmpfs -o mode=1777 tmp "$1/tmp"
}
chroot_mounts "$R"
rm -f "$R/etc/resolv.conf"
cat /etc/resolv.conf >"$R/etc/resolv.conf"
live() { chroot "$R" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
for t in urpmi urpmi.addmedia mkfs.ext4 mkfs.fat mkswap; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done

# --- Wipe and lay out -----------------------------------------------------------------
mounted=$(lsblk -lnpo NAME,MOUNTPOINTS "$DISK" | awk 'NF > 1' || true)
[[ -z $mounted ]] || die "something on $DISK is still mounted: $(paste -sd ';' - <<<"$mounted")"
say "erasing $DISK"
lsblk -o NAME,SIZE,TYPE,FSTYPE,LABEL "$DISK"
# The old partitions' GUIDs: firmware entries that name them go below.  In
# INPUTS_DIR, added to and synced before the wipe: a run that wiped the
# disk and failed has recorded the earlier system's for the next.
ledger=$INPUTS/old-partuuids
lsblk -rno PARTUUID "$DISK" | awk 'NF' | tr 'A-F' 'a-f' >>"$ledger" || die "can't record $DISK's partition GUIDs in $ledger"
sync "$ledger" || die "can't sync $ledger"
old_partuuids=$(grep -E '^[0-9a-f-]+$' "$ledger" | sort -u | paste -sd ' ' - || true)
lsblk -lnpo NAME "$DISK" | sort -r | xargs -r wipefs -aq
sectors=$(blockdev --getsz "$DISK")
dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none
blockdev --rereadpt "$DISK" 2>/dev/null || true
udevadm settle

total=$((sectors / 2048))
root_mib=$((total - 1 - ESP_MIB - SWAP_MIB - 2))
[[ $luks == no ]] || root_mib=$((root_mib - BOOT_MIB))
((root_mib >= 16384)) || die "$DISK is too small: / would be $root_mib MiB"
say "partitioning: ESP $ESP_MIB MiB$([[ $luks == yes ]] && echo ", /boot $BOOT_MIB MiB, LUKS2 /" || echo ", /") $root_mib MiB, swap $SWAP_MIB MiB"
{
    echo "label: gpt"
    echo "size=${ESP_MIB}MiB, type=uefi"
    [[ $luks == no ]] || echo "size=${BOOT_MIB}MiB, type=linux"
    echo "size=${root_mib}MiB, type=linux"
    echo "type=swap"
} | sfdisk -q "$DISK"
udevadm settle
for _ in $(seq 20); do [[ -b $ESP && -b $ROOTP && -b $SWAPP ]] && break; sleep 1; udevadm settle; done
[[ -b $ESP && -b $ROOTP && -b $SWAPP ]] || die "no $ESP, $ROOTP and $SWAPP after partitioning"
for p in "$ESP" $BOOTP "$ROOTP" "$SWAPP"; do dd if=/dev/zero of="$p" bs=1M count=4 conv=fsync status=none; done

ROOTDEV=$ROOTP
if [[ $luks == yes ]]; then
    say "LUKS2 on $ROOTP (the drive's passphrase), $MAP"
    cryptsetup -q luksFormat --type luks2 --key-file "$KEY" "$ROOTP"
    cryptsetup open --key-file "$KEY" "$ROOTP" "$MAP"
    cryptsetup luksDump "$ROOTP" | grep -E '^(Version|UUID):'
    ROOTDEV=/dev/mapper/$MAP
fi
say "file systems, with the live root's mkfs"
live mkfs.fat -F 32 "$ESP" >/dev/null
live mkfs.ext4 -q -F "$ROOTDEV"
[[ -z $BOOTP ]] || live mkfs.ext4 -q -F "$BOOTP"
live mkswap "$SWAPP" >/dev/null
udevadm settle
esp_uuid=$(blkid -s UUID -o value "$ESP")
root_uuid=$(blkid -s UUID -o value "$ROOTDEV")
swap_uuid=$(blkid -s UUID -o value "$SWAPP")
boot_uuid=""; [[ -z $BOOTP ]] || boot_uuid=$(blkid -s UUID -o value "$BOOTP")
luks_uuid=""; [[ $luks == no ]] || luks_uuid=$(cryptsetup luksUUID "$ROOTP")
mkdir -p "$T"
mount "$ROOTDEV" "$T"
if [[ -n $BOOTP ]]; then mkdir -p "$T/boot"; mount "$BOOTP" "$T/boot"; fi
mkdir -p "$T/boot/EFI"
mount -o iocharset=utf8 "$ESP" "$T/boot/EFI"
chroot_mounts "$T"

# --- The packages ---------------------------------------------------------------------
# urpmi's downloads kept on the drive: a rerun takes them from there.
mkdir -p "$T/var/cache/urpmi/rpms"
mount --bind "$INPUTS/urpmi-cache" "$T/var/cache/urpmi/rpms"
if [[ -n $MIRROR ]]; then
    say "urpmi's media: $MIRROR"
    live urpmi.addmedia --urpmi-root /target --distrib "$MIRROR"
else
    say "urpmi's media: the mirror list $MIRRORLIST"
    live urpmi.addmedia --urpmi-root /target --distrib --mirrorlist "$MIRRORLIST"
fi
live urpmq --urpmi-root /target --list-media active
live rpm --root /target -q gpg-pubkey >/dev/null || die "urpmi.addmedia imported no package key into the target: GPG checks need Mageia's"
say "urpmi --urpmi-root /target: $(echo $PACKAGES)"
t0=$SECONDS
# shellcheck disable=SC2086
live urpmi --urpmi-root /target --auto --noclean $PACKAGES
say "urpmi took $((SECONDS - t0)) s; $(live rpm --root /target -qa | wc -l) packages"
umount "$T/var/cache/urpmi/rpms"
in_target() { chroot "$T" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
mapfile -t KVERS < <(ls "$T/lib/modules")
[[ ${#KVERS[@]} -gt 0 && -n ${KVERS[0]} ]] || die "no kernel in $T/lib/modules"
grep -qx 'ID=mageia' "$T/etc/os-release" || die "the target's os-release isn't Mageia's"

# --- The system, as DrakX leaves it -------------------------------------------------
say "fstab, crypttab, host name, network, locale"
{
    echo "# Entry for ${ROOTDEV#/dev/} :"
    echo "UUID=$root_uuid / ext4 relatime,acl 1 1"
    if [[ -n $BOOTP ]]; then
        echo "# Entry for ${BOOTP#/dev/} :"
        echo "UUID=$boot_uuid /boot ext4 relatime,acl 1 2"
    fi
    echo "# Entry for ${ESP#/dev/} :"
    echo "UUID=$esp_uuid /boot/EFI vfat iocharset=utf8 0 0"
    echo "# Entry for ${SWAPP#/dev/} :"
    echo "UUID=$swap_uuid swap swap defaults 0 0"
    echo "none /proc proc defaults 0 0"
} >"$T/etc/fstab"
if [[ $luks == yes ]]; then
    echo "$MAP UUID=$luks_uuid none luks" >"$T/etc/crypttab"
    chmod 600 "$T/etc/crypttab"
fi
printf '%s' "$HOSTNAME_" >"$T/etc/hostname"
echo "LANG=en_US.UTF-8" >"$T/etc/locale.conf"
echo "KEYMAP=us" >"$T/etc/vconsole.conf"
ln -sfn ../usr/share/zoneinfo/UTC "$T/etc/localtime"
[[ -s $T/etc/machine-id ]] || in_target systemd-machine-id-setup >/dev/null
mkdir -p "$T/etc/sysconfig/network-scripts"
for i in "${IFACES[@]}"; do
    printf 'DEVICE=%s\nBOOTPROTO=dhcp\nONBOOT=yes\nMETRIC=10\n' "$i" >"$T/etc/sysconfig/network-scripts/ifcfg-$i"
done

say "root's login, the fixed host key, sshd_config"
in_target usermod -p '*' root
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -m 600 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
# The other host keys now, as DrakX's install has them: left to the first
# boot, sshd-keygen@rsa and @ecdsa start at once, and Mageia's sshd-keygen
# makes every missing type in each, so one of them fails (rehearsed
# 2026-12-01: sshd-keygen@rsa.service failed).
in_target ssh-keygen -A >/dev/null
conf=$T/etc/ssh/sshd_config
if ! grep -q 'BackShot1' "$conf"; then
    { printf '# BackShot1\nPermitRootLogin without-password\n'; cat "$conf"; } >"$conf.bko"
    cat "$conf.bko" >"$conf"
    rm -f "$conf.bko"
fi

say "shorewall, as drakx-net writes it (22/tcp and 5353/udp from net)"
sw=$T/etc/shorewall
[[ -d $sw ]] || die "no $sw: shorewall isn't installed"
printf '#ZONE\tTYPE\nfw\tfirewall\nnet\tipv4\n' >"$sw/zones"
{ echo "#ZONE INTERFACE BROADCAST OPTIONS"; for i in "${IFACES[@]}"; do echo "net $i detect"; done; } >"$sw/interfaces"
printf '#SOURCE\tDEST\tPOLICY\tLOGLEVEL\nfw\tnet\tACCEPT\nnet\tall\tDROP\tinfo\nall\tall\tREJECT\tinfo\n' >"$sw/policy"
grep -qE '^[[:space:]]*INCLUDE[[:space:]]+rules\.drakx' "$sw/rules" 2>/dev/null || echo "INCLUDE rules.drakx" >>"$sw/rules"
(umask 077 && printf 'ACCEPT net fw tcp 22 -\nACCEPT net fw udp 5353 -\n' >"$sw/rules.drakx")
if grep -q '^STARTUP_ENABLED=' "$sw/shorewall.conf" 2>/dev/null; then
    sed -i 's/^STARTUP_ENABLED=.*/STARTUP_ENABLED=Yes/' "$sw/shorewall.conf"
fi
# (In the chroot it probes the stick's kernel, not Mageia's: a failure is
# named, and the first boot's shorewall.service is what counts.)
in_target shorewall check >"$MNT/shorewall-check.log" 2>&1 ||
    { echo "mageia-bootstrap: note: shorewall check fails in the chroot:" >&2; tail -n 5 "$MNT/shorewall-check.log" >&2; }

say "services"
in_target systemctl enable sshd.service avahi-daemon.service shorewall.service
in_target systemctl enable network.service 2>/dev/null || in_target chkconfig network on
if [[ -e $T/usr/lib/systemd/system/lightdm.service ]]; then
    in_target systemctl enable lightdm.service
    in_target systemctl set-default graphical.target
fi

say "dracut"
echo "add_device+=\" UUID=$swap_uuid \"" >"$T/etc/dracut.conf.d/51-mageia-resume.conf"
if [[ $luks == yes ]]; then
    cat >"$T$SYSTEMD_DROPIN" <<'EOF'
# mageia-bootstrap.sh --luks: systemd in the initramfs, which Mageia's dracut
# configuration omits, so that systemd-cryptsetup opens / and BackShot1's
# family S (crypttab's key field) can unlock it from the backup drive.
# Mageia's dracut isn't host-only, so crypttab goes in by name: without it
# rd.luks.uuid opens / as luks-UUID, and crypt_root's unit fails after.
omit_dracutmodules=" ${omit_dracutmodules//systemd/} "
add_dracutmodules+=" systemd crypt "
install_items+=" /etc/crypttab "
EOF
fi
for k in "${KVERS[@]}"; do
    in_target dracut -f --kver "$k"
    [[ -s $T/boot/initrd-$k.img ]] || die "dracut made no /boot/initrd-$k.img"
    # lsinitrd -m: a header, then one module a line.
    mods=$(in_target lsinitrd -m "/boot/initrd-$k.img" | grep -xE '[A-Za-z0-9_.-]+' | paste -sd ' ' - || true)
    echo "initrd-$k.img: $mods"
    if [[ $luks == yes ]]; then
        [[ " $mods " == *" systemd "* && " $mods " == *" crypt "* ]] || die "initrd-$k.img lacks dracut's systemd or crypt module"
        ct=$(in_target lsinitrd -f etc/crypttab "/boot/initrd-$k.img" || true)
        awk '{ print "  its crypttab: " $0 }' <<<"$ct"
        grep -qE "^${MAP}[[:space:]]+UUID=${luks_uuid}[[:space:]]" <<<"$ct" || die "initrd-$k.img has no crypttab line for $MAP"
    fi
done

say "GRUB"
kargs="noiswmd resume=UUID=$swap_uuid audit=0${CMDLINE:+ $CMDLINE}"
linux_args=""; [[ $luks == no ]] || linux_args="rd.luks.uuid=$luks_uuid"
cat >"$T/etc/default/grub" <<EOF
GRUB_CMDLINE_LINUX_DEFAULT="$kargs"
GRUB_DEFAULT=saved
GRUB_DISABLE_OS_PROBER=true
GRUB_DISABLE_RECOVERY=false
GRUB_DISABLE_SUBMENU=n
GRUB_DISTRIBUTOR=Mageia
GRUB_ENABLE_CRYPTODISK=y
GRUB_GFXMODE=1024x768x32
GRUB_GFXPAYLOAD_LINUX=auto
GRUB_SAVEDEFAULT=true
GRUB_TIMEOUT=10
GRUB_CMDLINE_LINUX="$linux_args"
EOF
in_target grub2-install --target=x86_64-efi --efi-directory=/boot/EFI --bootloader-id=mageia --no-nvram
[[ -s $T/boot/EFI/EFI/mageia/grubx64.efi ]] || die "grub2-install wrote no EFI/mageia/grubx64.efi"
printf 'grub2-install' >"$T/boot/grub2/install.sh"
[[ -s $T/boot/grub2/grubenv ]] || in_target grub2-editenv /boot/grub2/grubenv create
in_target grub2-mkconfig -o /boot/grub2/grub.cfg
[[ -e $T/boot/efi ]] || ln -s EFI "$T/boot/efi"

say "urpmi's media, as the guest's first boot leaves them"
cp -a "$T/etc/resolv.conf" "$MNT/resolv.conf.target" 2>/dev/null || true
rm -f "$T/etc/resolv.conf"
cat /etc/resolv.conf >"$T/etc/resolv.conf"
# shellcheck disable=SC2016  # urpmi's own variable, kept literal
if in_target urpmi.removemedia -a >"$MNT/media.log" 2>&1 &&
   in_target urpmi.addmedia --distrib --mirrorlist '$MIRRORLIST' >>"$MNT/media.log" 2>&1; then
    echo "media: $(in_target urpmq --list-media active | paste -sd ',' -)"
else
    echo "mageia-bootstrap: urpmi.addmedia --mirrorlist '\$MIRRORLIST' failed in the target; adding the install's media back" >&2
    tail -n 5 "$MNT/media.log" >&2
    if [[ -n $MIRROR ]]; then in_target urpmi.addmedia --distrib "$MIRROR"
    else in_target urpmi.addmedia --distrib --mirrorlist "$MIRRORLIST"
    fi
fi
rm -f "$T/etc/resolv.conf"
[[ ! -e $MNT/resolv.conf.target && ! -L $MNT/resolv.conf.target ]] || cp -a "$MNT/resolv.conf.target" "$T/etc/resolv.conf"

# --- What it made, then the target closed -------------------------------------------
say "the installed system"
sed 's/^/fstab: /' "$T/etc/fstab"
[[ $luks == no ]] || echo "crypttab: $(cat "$T/etc/crypttab")"
grep -m1 -E '^[[:space:]]*linux[[:space:]]' "$T/boot/grub2/grub.cfg" | sed 's/^[[:space:]]*/grub.cfg: /'
prefix=$(LC_ALL=C grep -aoE '\(,gpt[0-9]+\)/[!-~]*grub2' "$T/boot/EFI/EFI/mageia/grubx64.efi" | head -n 1 || true)
echo "GRUB's prefix: ${prefix:-none found}"
(cd "$T/boot/EFI" && find . -type f | sed 's|^\./|ESP: |')
ls -l "$T/boot"
echo "hostname: $(cat "$T/etc/hostname")"
echo "sshd_config: $(grep -m1 '^PermitRootLogin' "$conf")"
[[ ! -e $T/boot/EFI/EFI/BOOT/BOOTX64.EFI ]] || die "the ESP has EFI/BOOT/BOOTX64.EFI: DrakX writes none"
if [[ $luks == yes ]]; then
    # The passphrase in no file of the new system's (read by grep from the
    # key file: never a command line).
    leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" 2>/dev/null || true)
    [[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"
fi
sync
unmount_all
release_disk || die "can't close $MAP"
rmdir "$MNT"

# --- NVRAM ----------------------------------------------------------------------------
# entries: "NUM<tab>LABEL<tab>REST" for each Boot#### (efibootmgr -v's first lines).
entries() {
    local out
    out=$(efibootmgr -v) || return 1
    awk '/^Boot[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f]/ {
        n = substr($1, 5, 4); line = $0
        sub(/^Boot[0-9A-Fa-f]+\*? ?/, "", line)
        t = index(line, "\t"); if (t) { lbl = substr(line, 1, t - 1); rest = substr(line, t + 1) } else { lbl = line; rest = "" }
        printf "%s\t%s\t%s\n", n, lbl, rest }' <<<"$out"
}
say "NVRAM: stale entries for the old partitions (${old_partuuids:-none}), and earlier $BOOT_LABEL ones"
while IFS=$'\t' read -r n lbl rest; do
    low=${rest,,}
    del=no
    [[ $lbl != "$BOOT_LABEL" ]] || del=yes
    for u in $old_partuuids; do [[ $low != *"$u"* ]] || del=yes; done
    if [[ $del == yes ]]; then
        echo "deleting Boot$n ($lbl)"
        efibootmgr -q -b "$n" -B || die "can't delete Boot$n"
    fi
done < <(entries)
efibootmgr -q -c -d "$DISK" -p 1 -L "$BOOT_LABEL" -l "$BOOT_LOADER" || die "efibootmgr -c failed"
list=$(entries) || die "efibootmgr -v failed"
main=$(awk -F'\t' -v l="$BOOT_LABEL" '$2 == l && !m { m = $1 } END { print m }' <<<"$list")
[[ -n $main ]] || die "the firmware didn't keep the $BOOT_LABEL entry"
order=$(efibootmgr | awk '/^BootOrder:/ { print $2 }')
rest=$(tr ',' '\n' <<<"$order" | awk -v a="$main" 'NF && toupper($1) != toupper(a)' | paste -sd ',' -)
efibootmgr -q -o "$main${rest:+,$rest}" || die "can't set BootOrder"
ev=$(efibootmgr -v) || die "efibootmgr -v failed"
grep -E "^(BootCurrent|BootNext|BootOrder|Boot$main)" <<<"$ev" || true
esp_guid=$(lsblk -no PARTUUID "$ESP" | tr 'A-F' 'a-f')
mline=$(grep -E "^Boot$main" <<<"$ev" | tr 'A-F' 'a-f' || true)
[[ -n $esp_guid && $mline == *"$esp_guid"* ]] || die "Boot$main doesn't name the ESP ($esp_guid)"
[[ $(awk '/^BootOrder:/ { print $2 }' <<<"$ev") == "$main"* ]] || die "BootOrder doesn't start with $main"
# Their entries are gone: the next run records this disk's own.
rm -f "$ledger"
sync

say "Mageia is on $DISK: $BOOT_LABEL is Boot$main, first in BootOrder"
if [[ $luks == yes ]]; then
    echo "At the first boot, systemd asks for $MAP's passphrase on the screen (the US layout);"
    echo "then bs1-adopt (family S) makes the next ones unlock from the backup drive."
fi
echo "BKO-MAGEIA-INSTALL-OK"
}

run_steps
