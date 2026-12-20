#!/bin/bash
# Install SteamOS 3 on a real machine (a BackShot1 testbed) from the
# BackOtter rescue stick: Valve's own system image written onto the disk by
# serial, then the seed made offline and the NVRAM entry steamcl-install
# makes.  docs/design/steamos.md, "Installing it from the BackOtter stick"
# (Decision 9; Decision 2's path 2).  Only our code and the stick's tools run;
# no SteamOS program runs on the stick.  As root, on the rescue, from the
# drive (`backshot1 bootstrap` runs it so, with no --detach of its own):
#
#   steamos-bootstrap.sh [--detach] [--inputs DIR] [--keys DIR] [--desktop-session] SERIAL [HOSTNAME]
#
#   SERIAL     the one disk to OVERWRITE, by serial number (lsblk -dno SERIAL):
#              exactly one whole internal disk, not the drive's or the stick's
#   HOSTNAME   default a100
#   --detach   in the background, past a dropped SSH connection: the log,
#              pid and exit status in /run/bko-steamos/ (install.log, pid, exit)
#   --inputs   where the image is (default: this script's directory)
#   --keys     where the keys are (default: ../keys beside the inputs, so
#              <drive>/backshot1/keys for <drive>/backshot1/steamos/; backshot1
#              bootstrap's inputs are in backshot1/bootstrap/ROWID/, and its
#              {KEYS} names the directory)
#   --desktop-session   also the test guest's session seed (testvm/steamos/
#              install.sh): sddm's autologin of the image user into Plasma, and
#              the Steam client's autostart entry hidden, both keep-listed.  For
#              the QEMU rehearsal only, where Game Mode's screen stays black; a
#              testbed keeps what Valve's first boot does (Decision 12)
#
# Inputs: DIR/steamdeck-oobe-system-image-20260707.10-3.8.14.img.zst (its
# pinned SHA-256 checked); in the keys' directory authorized_keys (root's login),
# ssh_host_ed25519_key{,.pub} (the fixed host key) and, if there,
# deck-password-hash (a crypt(3) hash for the image user, `openssl passwd
# -6`; without it the user keeps the image's).
#
# Steps:
#  1. The old disk's signatures wiped (each partition's, then the disk's
#     first 4 MiB and last 1 MiB), then `zstd -dc IMG | dd` onto the disk by
#     its /dev/disk/by-id name.  A plain write: no NVMe sanitize as Valve's
#     installer does; the old data beyond the image stays until home grows
#     over it.
#  2. `sgdisk -e`: the backup GPT to the disk's end, so systemd-repart grows
#     home at the first boot.  The eight partlabels are checked by number.
#  3. The two rootfs fsids are read: the system image's rootfs-B has no
#     filesystem (S1), so the first update gives B its own; BackShot1 can't
#     run before that update (load refuses a slot without one).
#  4. Offline, into var-A's /etc upper (lib/overlays/etc/upper), the seed the
#     test guest gets (testvm/steamos/install.sh), minus its tester and serial
#     console: sshd enabled; sshd_config.d/50-bko.conf (root by key only, keys
#     also read from /etc/ssh/bko_authorized_keys/%u: root's home is an
#     offload bind made at the first boot); the fixed host key; the hostname;
#     the image user's password hash (if given); sleep.conf.d's drop-ins (the
#     machine never suspends) and udev's 98-backshot1.rules (SteamOS's
#     automounter keeps off partitions labelled bs1-*); the keep file
#     atomic-update.conf.d/bko.conf, so all of it survives updates (its
#     directory opaque, with the lower's entries: see there); and
#     bko-slot "a" (never keep-listed: each slot has its own letter).
#     A.conf's boot-requested-at on the ESP, so the first boot is A, as the
#     guest's install.sh does (B has no GRUB in the system image, so steamcl
#     would take A anyway).
#  5. The NVRAM entry: `efibootmgr -c -d DISK -p 1 -L SteamOS -l
#     '\EFI\steamos\steamcl.efi'`, steamcl-install's own command.  Entries
#     labelled SteamOS or naming the old disk's partitions are deleted first;
#     SteamOS is left first in BootOrder.
#  6. With --detach, logs to /run/bko-steamos/install.log, copied to
#     INPUTS/install-DATE-exitRC.log.  The last line is
#     BKO-STEAMOS-INSTALL-OK.
#
# Then the first boot, `backshot1 wait-host`, the update into B, adopt
# (backshot1/README.md, "SteamOS").

set -euo pipefail
USAGE="usage: steamos-bootstrap.sh [--detach] [--inputs DIR] [--keys DIR] [--desktop-session] SERIAL [HOSTNAME]"
IMAGE=steamdeck-oobe-system-image-20260707.10-3.8.14.img.zst
IMAGE_SHA256=e55d074791398954a22193013028fdf3aa00b44c87a373a1608aa6b577af81d3
STATE=/run/bko-steamos
SEED=/run/bko-steamos-seed      # the target's partitions while the seed is made
SB_VAR=/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c

die() { echo "steamos-bootstrap: $*" >&2; exit 1; }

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

# --- Arguments ------------------------------------------------------------------------
detach=no
inputs=""
keys=""
desktop=no
pos=()
while [[ $# -gt 0 ]]; do
    case $1 in
        --detach) detach=yes; shift ;;
        --inputs) inputs=${2:?--inputs DIR}; shift 2 ;;
        --keys) keys=${2:?--keys DIR}; shift 2 ;;
        --desktop-session) desktop=yes; shift ;;
        -*) die "$USAGE" ;;
        *) pos+=("$1"); shift ;;
    esac
done
[[ ${#pos[@]} -ge 1 && ${#pos[@]} -le 2 ]] || die "$USAGE"
SERIAL=${pos[0]}
HOSTNAME_=${pos[1]:-a100}
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOSTNAME_ =~ ^[a-z0-9][a-z0-9-]*$ ]] || die "HOSTNAME \"$HOSTNAME_\" isn't a plain host name"
# By default the image is beside the script, which the detached run reads
# from a copy in /run: so the directory is settled here, before that.
[[ -n $inputs ]] || inputs=$(dirname "$(readlink -f "$0")")
inputs=$(cd "$inputs" && pwd) || die "no directory $inputs"
if [[ -n $keys ]]; then
    k=$(cd "$keys" && pwd) || die "no directory $keys"
    keys=$k
else
    keys=$(dirname "$inputs")/keys
fi
args=(--inputs "$inputs" --keys "$keys")
[[ $desktop == no ]] || args+=(--desktop-session)
args+=("$SERIAL" "$HOSTNAME_")

# --- Detaching ------------------------------------------------------------------------
if [[ $detach == yes ]]; then
    [[ $EUID -eq 0 ]] || die "must run as root"
    mkdir -p "$STATE"
    if [[ -s $STATE/pid ]] && kill -0 "$(cat "$STATE/pid")" 2>/dev/null; then
        die "already running as pid $(cat "$STATE/pid")"
    fi
    rm -f "$STATE/exit" "$STATE/pid"
    # A copy in RAM, so the run doesn't read a script that is replaced under it.
    cp "$(readlink -f "$0")" "$STATE/steamos-bootstrap.sh"
    BKO_STEAMOS_DETACHED=1 setsid nohup bash "$STATE/steamos-bootstrap.sh" "${args[@]}" >"$STATE/install.log" 2>&1 </dev/null &
    sleep 2      # the run writes its own pid
    echo "detached: pid $(cat "$STATE/pid" 2>/dev/null || echo '?'), log $STATE/install.log, exit status in $STATE/exit"
    exit 0
fi

[[ $EUID -eq 0 ]] || die "must run as root"
mkdir -p "$STATE"
echo $$ >"$STATE/pid"
rm -f "$STATE/exit"

# --- Cleanup: the seed's mounts, the exit status and the log --------------------------
unmount_seed() {
    local m
    [[ -d $SEED ]] || return 0
    while read -r m; do
        umount "$m" 2>/dev/null || umount -l "$m" 2>/dev/null || true
    done < <(findmnt -rn -o TARGET | awk -v r="$SEED" 'index($0, r "/") == 1' | sort -r)
}
finish() {
    local rc=$?
    set +e
    unmount_seed
    if [[ -d $SEED ]] && ! findmnt -rn -o TARGET | grep -q "^$SEED/"; then rm -rf "$SEED"; fi
    echo "$rc" >"$STATE/exit"
    # The detached run's log onto the drive too: /run is gone at the next boot.
    if [[ -n ${BKO_STEAMOS_DETACHED:-} && -d $inputs && -f $STATE/install.log ]]; then
        cp "$STATE/install.log" "$inputs/install-$(date -u +%Y%m%d-%H%M%S)-exit$rc.log" 2>/dev/null
        sync
    fi
    if [[ $rc -ne 0 ]]; then echo "steamos-bootstrap: FAILED (exit $rc)" >&2; fi
}
trap finish EXIT

# --- Where we are ---------------------------------------------------------------------
[[ -f /cdrom/.disk/backotter.json ]] || die "this isn't the BackOtter rescue stick (no /cdrom/.disk/backotter.json)"
[[ -d /sys/firmware/efi ]] || die "not booted by UEFI"
findmnt -rn /sys/firmware/efi/efivars >/dev/null || mount -t efivarfs efivarfs /sys/firmware/efi/efivars
if secure_boot_on "$SB_VAR"; then
    die "Secure Boot is on: steamcl isn't signed; turn it off in the firmware's setup first"
fi
for t in sgdisk wipefs blkid lsblk findmnt efibootmgr sha256sum dd udevadm blockdev partx install \
    mountpoint ssh-keygen od awk python3; do
    command -v "$t" >/dev/null || die "the stick has no $t"
done
# The image's decompressor: zstd, or Python's own (3.14's compression.zstd).
if command -v zstd >/dev/null; then
    unzst() { zstd -dc -- "$1"; }
elif python3 -c 'import compression.zstd' 2>/dev/null; then
    unzst() {
        python3 -c 'import shutil, sys
from compression import zstd
with zstd.open(sys.argv[1], "rb") as f:
    shutil.copyfileobj(f, sys.stdout.buffer, 4 << 20)' "$1"
    }
else
    die "the stick has no zstd and its python3 no compression.zstd"
fi
say "stick: kernel $(uname -r); inputs in $inputs"

for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do
    [[ -s $keys/$f ]] || die "no $keys/$f"
done
ssh-keygen -y -f "$keys/ssh_host_ed25519_key" >/dev/null || die "$keys/ssh_host_ed25519_key isn't a private key"
user_hash=""
if [[ -s $keys/deck-password-hash ]]; then
    user_hash=$(head -n 1 "$keys/deck-password-hash")
    [[ $user_hash =~ ^\$[0-9a-z]+\$[^:[:space:]]+$ ]] || die "$keys/deck-password-hash isn't a crypt(3) hash on one line"
fi
img=$inputs/$IMAGE
[[ -f $img ]] || die "no $img"
say "checking $IMAGE"
sum=$(sha256sum <"$img" | cut -d' ' -f1)
[[ $sum == "$IMAGE_SHA256" ]] || die "$img's SHA-256 is $sum, not the pinned $IMAGE_SHA256"

# The disk: exactly one whole disk with the serial, internal, not the stick's
# or the drive's.
disk=$(lsblk -dnro NAME,SERIAL,TYPE | awk -v s="$SERIAL" '$2 == s && $3 == "disk" { print $1 }')
[[ -n $disk && $(wc -l <<<"$disk") -eq 1 ]] || die "not exactly one disk has serial $SERIAL (found: ${disk:-none})"
DEV=/dev/$disk
tran=$(lsblk -dno TRAN "$DEV" | tr -d ' ')
[[ $tran != usb ]] || die "$DEV (serial $SERIAL) is a USB disk"
[[ $(lsblk -dno RM "$DEV" | tr -d ' ') == 0 ]] || die "$DEV (serial $SERIAL) is removable"
holder() { lsblk -no PKNAME "$(findmnt -nro SOURCE --target "$1")" 2>/dev/null | awk 'NF { print; exit }'; }
drive_disk=$(holder "$inputs")
[[ $drive_disk != "$disk" ]] || die "the drive holding $inputs is on $DEV"
stick_disk=$(holder /cdrom)
[[ -z $stick_disk || $stick_disk != "$disk" ]] || die "the stick is $DEV"
if lsblk -nro MOUNTPOINTS "$DEV" | grep -q .; then die "something on $DEV is mounted"; fi
byid=$(find /dev/disk/by-id -maxdepth 1 -name "*_$SERIAL" ! -name '*-part*' | sort | while read -r l; do
    [[ $(readlink -f "$l") == "$DEV" ]] && { echo "$l"; break; }; done)
[[ -n $byid ]] || die "no /dev/disk/by-id/*_$SERIAL for $DEV"
part() { case $DEV in *[0-9]) echo "${DEV}p$1" ;; *) echo "$DEV$1" ;; esac; }
# The old partitions' GUIDs, for their NVRAM entries.
old_partuuids=$(lsblk -nro PARTUUID "$DEV" | awk 'NF' | tr 'A-F' 'a-f' | paste -sd ' ' -)
say "target: $DEV ($byid, ${tran:-?}), $(lsblk -dno SIZE,MODEL "$DEV" | tr -s ' ')"
lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL "$DEV"

# --- 1. The image ---------------------------------------------------------------------
say "wiping $DEV's signatures"
for m in $(lsblk -lnpo NAME,TYPE "$DEV" | awk '$2 == "crypt" { print $1 }'); do cryptsetup close "$m"; done
swapoff -a 2>/dev/null || true
mapfile -t nodes < <(lsblk -lnpo NAME "$DEV" | sort -r)
wipefs -a "${nodes[@]}" >/dev/null
sectors=$(blockdev --getsz "$DEV")
dd if=/dev/zero of="$DEV" bs=1M count=4 conv=fsync status=none
dd if=/dev/zero of="$DEV" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none
say "writing $IMAGE onto $byid"
t0=$SECONDS
unzst "$img" | dd of="$byid" bs=4M iflag=fullblock conv=fsync status=none
say "written in $((SECONDS - t0)) s"

# --- 2. The table ---------------------------------------------------------------------
sgdisk -e "$DEV" >/dev/null || die "sgdisk -e $DEV failed"
blockdev --rereadpt "$DEV" 2>/dev/null || { partx -a "$DEV" 2>/dev/null; partx -u "$DEV"; } ||
    die "the kernel didn't take $DEV's new table"
udevadm settle
sgdisk -v "$DEV" | tail -n 2 || true
declare -A want=([1]=esp [2]=efi-A [3]=efi-B [4]=rootfs-A [5]=rootfs-B [6]=var-A [7]=var-B [8]=home)
for n in 1 2 3 4 5 6 7 8; do
    l=$(blkid -p -o value -s PART_ENTRY_NAME "$(part "$n")" 2>/dev/null || true)
    [[ $l == "${want[$n]}" ]] || die "$(part "$n") is \"$l\", not ${want[$n]}"
done
lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL,UUID,PARTUUID "$DEV"

# --- 3. The rootfs fsids --------------------------------------------------------------
fsa=$(blkid -p -o value -s UUID "$(part 4)" 2>/dev/null || true)
fsb=$(blkid -p -o value -s UUID "$(part 5)" 2>/dev/null || true)
say "rootfs-A fsid ${fsa:-none}, rootfs-B fsid ${fsb:-none}"
[[ -n $fsa ]] || die "rootfs-A has no filesystem"
if [[ -z $fsb ]]; then
    echo "rootfs-B holds no filesystem (the system image's): the first update gives B its own; BackShot1 can't run before it"
elif [[ $fsa == "$fsb" ]]; then
    echo "both rootfs have fsid $fsa: the first update gives B its own; BackShot1 can't run before it (load refuses equal fsids)"
fi

# --- 4. The seed, offline -------------------------------------------------------------
say "the seed, into var-A's /etc upper"
mkdir -p "$SEED/root" "$SEED/var" "$SEED/esp"
mount -o ro "$(part 4)" "$SEED/root" || die "can't mount rootfs-A"
mount "$(part 6)" "$SEED/var" || die "can't mount var-A"
mount "$(part 1)" "$SEED/esp" || die "can't mount the ESP"
L=$SEED/root/etc
U=$SEED/var/lib/overlays/etc/upper
# shellcheck disable=SC1091  # the image's
echo "image: $(. "$SEED/root/usr/lib/os-release" && echo "$PRETTY_NAME ${VERSION_ID:-} ${VARIANT_ID:-} ${BUILD_ID:-}")"
grep -qx 'ID=steamos' "$SEED/root/usr/lib/os-release" || die "rootfs-A's os-release doesn't say ID=steamos"
user=$(awk -F: '$3 == 1000 { print $1; exit }' "$L/passwd")
[[ -n $user ]] || die "no UID 1000 in the image's passwd"
echo "the image's user: $user"
find "$SEED/var" -maxdepth 3 | sed "s|^$SEED/var|var-A:|"
install -d -m 755 "$SEED/var/lib" "$SEED/var/lib/overlays" "$SEED/var/lib/overlays/etc" "$U"

# sshd, root by key.
unit=/usr/lib/systemd/system/sshd.service
[[ -e $SEED/root$unit ]] || die "no $unit in the image"
install -d -m 755 "$U/systemd" "$U/systemd/system" "$U/systemd/system/multi-user.target.wants"
ln -sfn "$unit" "$U/systemd/system/multi-user.target.wants/sshd.service"
grep -qE '^[[:space:]]*Include[[:space:]]+/etc/ssh/sshd_config.d/' "$L/ssh/sshd_config" ||
    die "the image's sshd_config doesn't include sshd_config.d"
install -d -m 755 "$U/ssh" "$U/ssh/sshd_config.d" "$U/ssh/bko_authorized_keys"
cat >"$U/ssh/sshd_config.d/50-bko.conf" <<'EOF'
# BackShot1 (steamos-bootstrap.sh): root by key only; keys also from /etc,
# since root's home is an offload bind made at the first boot.
PermitRootLogin prohibit-password
AuthorizedKeysFile .ssh/authorized_keys /etc/ssh/bko_authorized_keys/%u
EOF
chmod 644 "$U/ssh/sshd_config.d/50-bko.conf"
install -m 644 "$keys/authorized_keys" "$U/ssh/bko_authorized_keys/root"
install -m 600 "$keys/ssh_host_ed25519_key" "$U/ssh/ssh_host_ed25519_key"
install -m 644 "$keys/ssh_host_ed25519_key.pub" "$U/ssh/ssh_host_ed25519_key.pub"
echo "$HOSTNAME_" >"$U/hostname"

# Never asleep: Game Mode's Steam client and the idle desktop suspend through
# logind, which refuses what sleep.conf disallows.  bs1-adopt's no_sleep
# writes the same two files (and then says "unchanged"); this covers the first
# boot and the update before it.  The second is for its name: 3.9's own
# /usr/lib/systemd/sleep.conf.d/steamos-suspend-then-hibernate.conf allows
# hibernation, sorts after 90-backshot1.conf, and the last one wins.
#
# Safe from 3.8's frozen-/var trap (atomic-update.conf.d, below): it needs a
# directory that is in the upper and the lower, without an origin yet.
# Neither build's /etc has a systemd/sleep.conf.d, so this one is the upper's
# alone: nothing to merge, no origin ever written.  Checked here; its parent,
# /etc/systemd, is looked up by PID 1 at every boot.
[[ ! -e $L/systemd/sleep.conf.d ]] ||
    die "the image's /etc has a systemd/sleep.conf.d: the seed's would be merged with it, and 3.8's post-install could hang on it"
install -d -m 755 "$U/systemd/sleep.conf.d"
cat >"$U/systemd/sleep.conf.d/90-backshot1.conf" <<'EOF'
# BackShot1 (bs1-adopt): this testbed never sleeps, so that no idle desktop suspends it under a
# backup or a check.  bs1-adopt --sleep-on removes this file.
[Sleep]
AllowSuspend=no
AllowHibernation=no
AllowSuspendThenHibernate=no
AllowHybridSleep=no
EOF
cp "$U/systemd/sleep.conf.d/90-backshot1.conf" "$U/systemd/sleep.conf.d/zz-backshot1.conf"
chmod 644 "$U/systemd/sleep.conf.d/90-backshot1.conf" "$U/systemd/sleep.conf.d/zz-backshot1.conf"

# SteamOS's automounter (udev's 99-steamos-automount.rules, 3.9's
# 99-holo-automount.rules) takes every filesystem on an sd* disk at boot:
# fsck.ext4 -y, a mount under /run/media and, where the user can't write,
# chmod 777 of its root.  It skips what has no ID_FS_USAGE=filesystem, so
# this rule, in name order after 60-persistent-storage.rules (which makes the
# by-label links) and before either, drops that property from BackShot1's
# drives (bs1-*).  bs1-adopt's steamos_no_automount writes the same file.
#
# /etc/udev and /etc/udev/rules.d are in the lower too (rules.d empty), so
# they are merged, and overlayfs writes their origins at their first lookup.
# That is at every boot, long before any update: the initrd has mounted the
# /etc overlay by then, and systemd-udevd reads udev.conf and lists rules.d
# as it starts.
install -d -m 755 "$U/udev" "$U/udev/rules.d"
cat >"$U/udev/rules.d/98-backshot1.rules" <<'EOF'
# BackShot1 (bs1-adopt): SteamOS's automounter (99-steamos-automount.rules,
# 99-holo-automount.rules) keeps off BackShot1's drives.
SUBSYSTEM=="block", KERNEL=="mmcblk*|sd*", ENV{ID_FS_LABEL}=="bs1-*", ENV{ID_FS_USAGE}=""
EOF
chmod 644 "$U/udev/rules.d/98-backshot1.rules"

# The keep list's lines are rsync patterns, quoted: unquoted, bash expands a
# glob here against the stick's own /etc (S9's second rehearsal kept the
# stick's sshd_config.d/50-backotter.conf, and B's sshd refused root's key).
keep=(
    /etc/hostname
    '/etc/ssh/sshd_config.d/*'
    '/etc/ssh/bko_authorized_keys/*'
    /etc/ssh/ssh_host_ed25519_key
    /etc/ssh/ssh_host_ed25519_key.pub
    /etc/systemd/system/multi-user.target.wants/sshd.service
    /etc/systemd/sleep.conf.d/90-backshot1.conf
    /etc/systemd/sleep.conf.d/zz-backshot1.conf
    /etc/udev/rules.d/98-backshot1.rules
)
if [[ -n $user_hash ]]; then
    for f in passwd group shadow gshadow; do cp -a "$L/$f" "$U/$f"; done
    awk -F: -v OFS=: -v u="$user" -v h="$user_hash" '$1 == u { $2 = h } { print }' "$L/shadow" >"$U/shadow"
    grep -q "^$user:\\\$" "$U/shadow" || die "$user's hash didn't go into shadow"
    keep+=(/etc/passwd /etc/group /etc/shadow /etc/gshadow)
    echo "$user's password: the hash from keys/deck-password-hash"
else
    echo "no keys/deck-password-hash: $user keeps the image's password"
fi
if [[ $desktop == yes ]]; then
    session=plasma
    [[ -e $SEED/root/usr/share/wayland-sessions/plasma.desktop || -e $SEED/root/usr/share/xsessions/plasma.desktop ]] ||
        die "no plasma.desktop session in the image"
    install -d -m 755 "$U/sddm.conf.d"
    cat >"$U/sddm.conf.d/zz-steamos-autologin.conf" <<EOF
# steamos-bootstrap.sh --desktop-session: Plasma, not Game Mode
[Autologin]
User=$user
Session=$session
Relogin=true
EOF
    f=xdg/autostart/steam.desktop
    [[ -f $L/$f ]] || die "no $f in the image"
    install -d -m 755 "$U/xdg" "$U/xdg/autostart"
    sed 's/^\[Desktop Entry\]$/&\nHidden=true/' "$L/$f" >"$U/$f"
    [[ $(grep -c '^Hidden=true$' "$U/$f") == 1 ]] || die "$f: not hidden"
    keep+=(/etc/sddm.conf.d/zz-steamos-autologin.conf /etc/xdg/autostart/steam.desktop)
    echo "the desktop session: $user into Plasma, the Steam client's autostart hidden"
fi
# The keep list's own extension point: post-install copies these into the
# updated slot's upper.  bs1-adopt adds its own lines to the same file.
# The directory is in the lower too (Valve's example list), so overlayfs
# would merge the two, and a merged directory made offline has no
# trusted.overlay.origin: overlayfs writes one onto the upper (var-A) at the
# directory's first lookup.  Nothing looks this one up at boot; 3.8's
# post-install.sh does first, in its glob over /etc/atomic-update.conf.d/
# *.conf, while it holds /var frozen (fsfreeze -f /var around its var sync).
# That lookup then waits for a thaw its own script holds: the update never
# ends, and every writer of /var (an SSH login's pam_lastlog2, logind) hangs
# with it until a power-off (S9's rehearsal, 2026-12-09).  So the upper's
# directory is opaque (trusted.overlay.opaque y: nothing merged, nothing
# written at a lookup) and holds the lower's entries itself: /etc lists the
# same files.  Only var-A's: an update's var sync copies no xattrs, and 3.9's
# post-install freezes nothing.
d=$U/atomic-update.conf.d
install -d -m 755 "$d"
[[ ! -d $L/atomic-update.conf.d ]] || cp -a "$L/atomic-update.conf.d/." "$d/"
python3 -c 'import os, sys; os.setxattr(sys.argv[1], "trusted.overlay.opaque", b"y")' "$d" ||
    die "can't make $d opaque (trusted.overlay.opaque)"
[[ $(python3 -c 'import os, sys; print(os.getxattr(sys.argv[1], "trusted.overlay.opaque").decode())' "$d") == y ]] ||
    die "$d isn't opaque"
{
    echo "# BackShot1 (steamos-bootstrap.sh): the seed, kept across updates."
    printf '%s\n' "${keep[@]}"
} >"$U/atomic-update.conf.d/bko.conf"
for k in '/etc/ssh/sshd_config.d/*' '/etc/ssh/bko_authorized_keys/*' /etc/ssh/ssh_host_ed25519_key \
    /etc/systemd/system/multi-user.target.wants/sshd.service /etc/systemd/sleep.conf.d/90-backshot1.conf \
    /etc/systemd/sleep.conf.d/zz-backshot1.conf /etc/udev/rules.d/98-backshot1.rules; do
    grep -qxF -- "$k" "$U/atomic-update.conf.d/bko.conf" || die "the keep file lacks the line $k"
done
chmod 644 "$U/atomic-update.conf.d/bko.conf"
echo a >"$U/bko-slot"
chmod 644 "$U/bko-slot" "$U/hostname"
find "$U" -printf '%M %u %p\n' | sed "s|$U|upper:|"

# The first boot is A, as install.sh makes it on the guest.
c=$(find "$SEED/esp" -maxdepth 3 -ipath "$SEED/esp/steamos/conf/a.conf" | head -n 1)
[[ -n $c ]] || die "no SteamOS/conf/A.conf on the ESP"
sed -n '1,8p' "$c"
if grep -q '^boot-requested-at: 0$' "$c"; then
    sed -i "s/^boot-requested-at: 0\$/boot-requested-at: $(date -u +%Y%m%d%H%M%S)/" "$c"
fi
grep -q '^boot-requested-at: [1-9]' "$c" || die "A.conf's boot-requested-at isn't set"
steamcl=$(find "$SEED/esp" -maxdepth 3 -ipath "$SEED/esp/efi/steamos/steamcl.efi" | head -n 1)
[[ -n $steamcl ]] || die "no EFI/steamos/steamcl.efi on the ESP"
sync
unmount_seed
rm -rf "$SEED"

# --- 5. NVRAM -------------------------------------------------------------------------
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
say "NVRAM: SteamOS entries and the old partitions' (${old_partuuids:-none})"
while IFS=$'\t' read -r n lbl rest; do
    low=${rest,,}
    del=no
    [[ $lbl != SteamOS ]] || del=yes
    for u in $old_partuuids; do [[ $low != *"$u"* ]] || del=yes; done
    if [[ $del == yes ]]; then
        say "deleting Boot$n ($lbl)"
        efibootmgr -q -b "$n" -B || die "can't delete Boot$n"
    fi
done < <(entries)
efibootmgr -q -c -d "$DEV" -p 1 -L SteamOS -l '\EFI\steamos\steamcl.efi' || die "efibootmgr -c failed"
list=$(entries) || die "efibootmgr -v failed"
main=$(awk -F'\t' '$2 == "SteamOS" && !m { m = $1 } END { print m }' <<<"$list")
[[ -n $main ]] || die "the firmware didn't keep the SteamOS entry"
order=$(efibootmgr | awk '/^BootOrder:/ { print $2 }')
rest=$(tr ',' '\n' <<<"$order" | awk -v a="$main" 'NF && toupper($1) != toupper(a)' | paste -sd ',' -)
efibootmgr -q -o "$main${rest:+,$rest}" || die "can't set BootOrder"
ev=$(efibootmgr -v) || die "efibootmgr -v failed"
grep -E "^(BootCurrent|BootNext|BootOrder|Boot$main)" <<<"$ev" || true
esp_guid=$(blkid -p -o value -s PART_ENTRY_UUID "$(part 1)" | tr 'A-F' 'a-f')
mline=$(grep -E "^Boot$main" <<<"$ev" | tr 'A-F' 'a-f' || true)
[[ -n $esp_guid && $mline == *"$esp_guid"* ]] || die "Boot$main doesn't name the ESP ($esp_guid)"
[[ $mline == *steamcl.efi* ]] || die "Boot$main doesn't name steamcl.efi"
[[ $(awk '/^BootOrder:/ { print $2 }' <<<"$ev") == "$main"* ]] || die "BootOrder doesn't start with $main"
echo "STEAMOS_ENTRY=$main" >"$STATE/steamos-entry"

say "SteamOS 3.8.14 is on $DEV ($SERIAL), slot A seeded for $HOSTNAME_; steamcl is Boot$main, first in BootOrder"
echo "BKO-STEAMOS-INSTALL-OK"
