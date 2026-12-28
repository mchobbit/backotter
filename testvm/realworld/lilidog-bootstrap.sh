#!/bin/bash
# Install Lilidog 26.12.08 (Debian 13 underneath) on a real machine from the
# BackOtter rescue system, with Lilidog's own installer: Debian's d-i with
# live-installer, from the image, kexec'd from the rescue system with the
# answers in its initrd, for BackShot1 (docs/design/lilidog.md).  Nobody is
# needed at the keyboard until the new system's first boot asks for its
# passphrase.  As root, on the rescue:
#
#   lilidog-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             rescue system's
#   ISO       Lilidog-Trixie-26.12.08-amd64.hybrid.iso; its sha256 is checked
#             here (our own sum: the project signs nothing, and its MD5 is in
#             the design document)
#   KEYS_DIR  BackShot1's keys/ on the rescue stick's ext4 partition, on the
#             same file system as ISO (the installer reads both from there):
#             authorized_keys (root's login), ssh_host_ed25519_key{,.pub} (the
#             fixed host key) and disk-passphrase, the volume's passphrase
#             (printf '%s', no final newline, printable ASCII: the one a
#             person types at the installer's "Encryption passphrase" and at
#             each boot until bs1-adopt)
#
# How: the image's /install/vmlinuz and /install/initrd.gz (its "text"
# installer), the initrd with a cpio appended, loaded with
# kexec_file_load(2) and started by reboot(LINUX_REBOOT_CMD_KEXEC), with the
# words of the image's "Automated install" entry.  The cpio holds /preseed.cfg
# (the image's own answers, then preseed_text's) and /bko/, the scripts that
# d-i runs at its own hooks:
#
#   early.sh  preseed/early_command: the installer's medium, below; starts
#             watch.sh, which ends a stuck install
#   disk.sh   partman/early_command: the disk by its serial (NVMe names can
#             change between boots), and the passphrase
#   late.sh   preseed/late_command, after the image's own: what BackShot1
#             needs in the new system
#   94zbko-result  the last of finish-install's scripts before the file
#             systems are unmounted: checks the new system, then writes the
#             logs and RESULT (BKO-LILIDOG-INSTALL-OK or FAILED) to the
#             stick, next to the ISO, in install-<time>/
#
# The medium: there is no CD after a kexec.  d-i's cdrom-detect takes what is
# mounted on /cdrom already, so early.sh copies the ISO from the stick into
# the installer's RAM (a tmpfs, 2.1 GiB), checks its sha256 there and
# loop-mounts it on /cdrom, as d-i's own iso-scan does with an ISO on a disk.
# The initrd lacks ext4 and loop: the cpio adds those modules from the udebs in
# the image's own pool.  Then every USB disk is switched off (its device's
# "authorized" in sysfs), so for partman, os-prober, GRUB and fstab the stick
# isn't there at all; it's switched on again only to write the logs, once
# GRUB and the initramfs are done.  (An ISO inside the initrd would be in RAM
# twice while the kernel unpacks it, and kernels before 6.0 refuse an initrd
# that big; reading it from the stick all along would leave the stick in sight.)
#
# What the installer makes: as testvm/make-lilidog.sh's guest, "Guided - use
# entire disk and set up encrypted LVM", "All files in one partition":
#   p1  EFI System Partition, vfat, /boot/efi
#   p2  ext4, /boot, not encrypted
#   p3  LUKS2, opened as <partition>_crypt, holding VG HOSTNAME-vg: root (ext4,
#       /) and swap_1
# GRUB without shim in EFI/lilidog, its copy in EFI/BOOT, the NVRAM entry
# "lilidog" first; en_US.UTF-8, the US keyboard, Europe/Paris; root locked; the
# user "tester" in sudo, a random password in /root/tester-password (mode 600,
# printed nowhere).  For BackShot1: openssh-server and avahi-daemon from
# Debian's mirror (the image has neither, so this needs the wired network),
# root by key only, the fixed host key.
#
# Where this differs from an install from a CD or a stick by hand: fstab has
# no /media/cdrom0 line unless the machine has an optical drive; no pass of
# random data over the disk first (partman-auto-crypto/erase_disks: a person
# presses Cancel there); sources.list's note says the medium's entries were
# disabled "by preseed", which is the image's own answer.
#
# The network: the card that the rescue's own default route goes by, by its MAC
# address, which netcfg takes in place of a name.  With "auto" it takes the
# first card with a link within 3 s, or else a Wi-Fi card, and the A100 has one
# (netcfg 1.197, netcfg.c, GET_INTERFACE).  Before DHCP it waits for the link
# again, from nothing: up to LINK_WAIT seconds here.
#
# A failure: the reason, the logs and RESULT FAILED go to the stick, and the
# machine restarts into it.  watch.sh does so when d-i's menu says that a step
# failed, when the installer's log stands still for STALL_LIMIT minutes (d-i
# waits at a dialog), or after INSTALL_LIMIT minutes.  BootNext is the entry
# that the stick was booted by from early.sh on, until RESULT says OK: a kernel
# panic (panic=60 restarts the machine) or a power cycle after a hang also ends
# on the stick, with no RESULT, not on a half-written disk.
#
# The passphrase: read on the stick by early.sh into the installer's RAM,
# given to partman through debconf (its password type, which partman-crypto
# clears once read), then checked against the new volume, looked for in the
# new system's /etc, /root, /boot and /var/log (the install fails if it's
# there), and deleted.  Never in the initrd, on a command line or in a log.
#
# Prints BKO-LILIDOG-KEXEC, then the machine boots the installer (SSH drops).
# LILIDOG_NO_EXEC=1: everything up to the kexec load, then the loaded kernel
# unloaded again and nothing booted (BKO-LILIDOG-KEXEC-DRY).
# LILIDOG_LOG_TTY=ttyS0 (the QEMU rehearsal): the installer's syslog also goes
# to that serial port; nothing of it stays in the new system.

set -euo pipefail
USAGE="usage: lilidog-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_NAME=Lilidog-Trixie-26.12.08-amd64.hybrid.iso
ISO_SHA256=c8a00c425f493a726182c98d5680b6f3671a43e09d493976b75655bf638b6d95
ISO_BYTES=2174648320
# What a person picks in the installer's pages.
TZONE=Europe/Paris
LOCALE=en_US.UTF-8
KEYMAP=us
USERNAME=tester
# shellcheck disable=SC2034  # (conf_text's)
INSTALL_LIMIT=90    # minutes for the installer, then it's given up
# shellcheck disable=SC2034  # (conf_text's)
STALL_LIMIT=15      # and minutes without a line in its log
LINK_WAIT=30        # seconds for the network card's link
MIN_FREE_MIB=64     # on the stick, for the installer's logs (about 1 MiB)
MIN_RAM_MIB=5500    # the ISO in RAM, the installer, and cryptsetup's argon2id
W=/run/bko-lilidog
umask 022

die() { echo "lilidog-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# --- Rules, as functions (the unit tests run them) -----------------------------------------

# check_passphrase FILE: its shape, never its bytes: 8 to 512 of them,
# printable ASCII (typed at the boot prompt), no newline, no space at an end
# (debconf would drop it).
check_passphrase() {
    local n
    n=$(wc -c <"$1" | tr -d ' ')
    (( n >= 8 && n <= 512 )) || die "$1 is $n bytes: 8 to 512, please"
    [[ $(tail -c 1 "$1" | od -An -tx1 | tr -d ' ') != 0a ]] || die "$1 ends with a newline: it must be printf '%s' PASSPHRASE"
    [[ $(tr -dc '\r\n' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a newline or CR in it"
    ! LC_ALL=C grep -q '[^ -~]' "$1" || die "$1 has a character that isn't printable ASCII: it must be typeable at the boot prompt"
    ! LC_ALL=C grep -qE '^ | $' "$1" || die "$1 starts or ends with a space, which the installer would drop"
}

# plain_path PATH: a path that the installer's scripts can carry as it is.
plain_path() { [[ $1 =~ ^/[A-Za-z0-9._/+-]*$ && $1 != *..* ]]; }

# installer_cmdline: the words of the image's "Automated install" entry; what
# follows "---" stays on the new system's command line.  panic: the seconds
# after which a kernel panic restarts the machine.
installer_cmdline() { echo "auto=true priority=critical panic=60 --- quiet"; }

# image_late FILE: the one late_command in the image's own answers.
image_late() {
    local late
    late=$(sed -n 's/^d-i preseed\/late_command string //p' "$1")
    [[ -n $late && $late != *$'\n'* && $late != *\\ ]] || die "the image's preseed.cfg hasn't one late_command on one line"
    printf '%s\n' "$late"
}

# preseed_text HOSTNAME IMAGE_LATE MAC: our answers, which go after the image's
# own (d-i keeps the last answer to each question).  Those of
# testvm/lilidog/preseed.cfg, where the reasons are, but for the disk and the
# passphrase (disk.sh gives them), the hooks, and what a BackShot1 testbed
# has otherwise (the unit test compares the two).
preseed_text() {
    cat <<CFG
# --- BackOtter's BackShot1 (testvm/realworld/lilidog-bootstrap.sh) ---
d-i preseed/early_command string sh /bko/early.sh
d-i debian-installer/locale string $LOCALE
d-i keyboard-configuration/xkb-keymap select $KEYMAP
d-i netcfg/choose_interface select $3
d-i netcfg/link_wait_timeout string $LINK_WAIT
d-i netcfg/get_hostname string $1
d-i netcfg/get_domain string
d-i netcfg/hostname string $1
d-i time/zone string $TZONE
d-i passwd/make-user boolean true
d-i passwd/user-fullname string $USERNAME
d-i passwd/username string $USERNAME
d-i passwd/user-password-crypted password !
d-i partman/early_command string sh /bko/disk.sh
d-i partman-auto/method string crypto
d-i partman-auto/choose_recipe select atomic
d-i partman-partitioning/confirm_write_new_label boolean true
d-i partman-lvm/device_remove_lvm boolean true
d-i partman-md/device_remove_md boolean true
d-i partman-lvm/confirm boolean true
d-i partman-lvm/confirm_nooverwrite boolean true
d-i partman/choose_partition select finish
d-i partman/confirm boolean true
d-i partman/confirm_nooverwrite boolean true
d-i partman-auto-crypto/erase_disks boolean false
d-i pkgsel/run_tasksel boolean false
popularity-contest popularity-contest/participate boolean false
d-i preseed/late_command string $2; sh /bko/late.sh
d-i finish-install/reboot_in_progress note
d-i cdrom-detect/eject boolean false
CFG
}

# conf_text: /bko/conf, from the variables below (all of plain characters).
conf_text() {
    local v
    for v in SERIAL HOST USERNAME DRIVE_UUID ISO_PATH ISO_SHA256 KEYS_PATH OUT_PATH STICK_BOOT INSTALL_LIMIT STALL_LIMIT LOG_TTY; do
        [[ ${!v} =~ ^[A-Za-z0-9._/+-]*$ ]] || die "$v \"${!v}\" has characters the installer's scripts can't carry"
        printf '%s=%s\n' "$v" "${!v}"
    done
}

# The installer's scripts, for its busybox sh.  lib.sh: what they share.
lib_sh() {
    cat <<'SH'
. /bko/conf
stick=/bko/stick                # where the stick's partition is mounted
pass=/bko/disk-passphrase       # in RAM, mode 600
say() { logger -t bko-lilidog "$*"; }

# usb_off: every USB disk off, so that nothing here sees one: "authorized" 0 on
# its USB device, which unbinds the driver.  The devices are in /bko/usb.
usb_off() {
    for b in /sys/class/block/sd*; do
        [ -e "$b/device" ] || continue
        p=$(readlink -f "$b/device")
        while [ -n "$p" ] && ! { [ -e "$p/authorized" ] && [ -e "$p/idVendor" ]; }; do p=${p%/*}; done
        [ -n "$p" ] || continue
        grep -qxF "$p" /bko/usb 2>/dev/null || echo "$p" >>/bko/usb
        echo 0 >"$p/authorized"
        say "USB disk ${b##*/} is off ($p)"
    done
    udevadm settle || true
}
usb_on() { while read -r p; do echo 1 >"$p/authorized"; done </bko/usb; }

# stick_mount ro|rw: the stick's partition, by its UUID, within a minute.
stick_mount() {
    n=0
    until [ -e "/dev/disk/by-uuid/$DRIVE_UUID" ]; do
        n=$((n + 1))
        [ "$n" -le 60 ] || return 1
        sleep 1
    done
    mkdir -p $stick
    mount -t ext4 -o "$1" "/dev/disk/by-uuid/$DRIVE_UUID" $stick
}

# save RESULT [REASON]: the logs and RESULT to the stick.  A log with the
# passphrase in it isn't copied.  Fails unless RESULT can be read again from
# the stick, mounted anew.
save() {
    umount $stick 2>/dev/null
    [ ! -s /bko/usb ] || usb_on
    stick_mount rw || { say "the stick can't be mounted: no RESULT on it"; return 1; }
    o=$stick$OUT_PATH
    mkdir -p "$o"
    cat /proc/partitions >/bko/partitions
    for f in /var/log/syslog /var/log/partman /bko/partitions; do
        [ -e "$f" ] || continue
        if [ -s $pass ] && grep -qF -f $pass "$f"; then echo "$f had the passphrase in it: not copied" >>"$o/not-copied"; continue; fi
        cp "$f" "$o/"
    done
    [ -z "${2:-}" ] || echo "$2" >"$o/reason"
    echo "$1" >"$o/RESULT"
    sync
    umount $stick
    rc=$?
    if [ $rc = 0 ]; then
        stick_mount ro && [ "$(cat "$o/RESULT" 2>/dev/null)" = "$1" ] || rc=1
        umount $stick
    fi
    [ $rc = 0 ] || say "RESULT $1 isn't on the stick"
    usb_off
    return $rc
}

# next_stick: the firmware starts the stick at the next boot (BootNext), by the
# entry that it was booted by.  next_disk: BootNext deleted again.
bootnext=/sys/firmware/efi/efivars/BootNext-8be4df61-93ca-11d2-aa0d-00e098032b8c
efivars() {
    modprobe efivarfs 2>/dev/null
    grep -q " ${bootnext%/*} efivarfs " /proc/mounts || mount -t efivarfs efivarfs "${bootnext%/*}"
}
next_stick() {
    [ -n "$STICK_BOOT" ] && efivars || return 0
    [ -e $bootnext ] || printf "\\007\\000\\000\\000\\x${STICK_BOOT#??}\\x${STICK_BOOT%??}" >$bootnext
    if [ -e $bootnext ]; then say "BootNext is the stick's Boot$STICK_BOOT"; else say "BootNext couldn't be set"; fi
}
next_disk() {
    [ -n "$STICK_BOOT" ] && efivars || return 0
    rm -f $bootnext
    if [ -e $bootnext ]; then say "BootNext couldn't be deleted: the stick starts once more"; else say "BootNext is deleted"; fi
}

# fail REASON: says so on the stick and restarts into it.  Never returns; a
# second caller waits for the first.
fail() {
    mkdir /bko/failed 2>/dev/null || while :; do sleep 60; done
    say "FAILED: $*"
    save FAILED "$*"
    next_stick
    sync
    reboot -f
    while :; do sleep 60; done
}
SH
}

early_sh() {
    cat <<'SH'
. /bko/lib.sh
say "early.sh starts"
[ -z "$LOG_TTY" ] || { tail -n +1 -f /var/log/syslog >"/dev/$LOG_TTY" 2>/dev/null </dev/null 3>&- & }
sh /bko/watch.sh </dev/null >/dev/null 2>&1 3>&- &
depmod -a
for m in usb-storage uas sd_mod ext4 loop isofs; do modprobe $m || say "no module $m"; done
next_stick
stick_mount ro || fail "the stick's partition ($DRIVE_UUID) can't be mounted"

mkdir -p /bko/ram
mount -t tmpfs -o size=2200m,mode=700 bko-iso /bko/ram || fail "no tmpfs for the ISO"
cp "$stick$ISO_PATH" /bko/ram/lilidog.iso || fail "the ISO can't be copied into RAM"
[ "$(sha256sum /bko/ram/lilidog.iso | cut -d' ' -f1)" = "$ISO_SHA256" ] || fail "the ISO's copy in RAM has the wrong sha256"
umask 077
cp "$stick$KEYS_PATH/disk-passphrase" $pass || fail "no disk-passphrase on the stick"
mkdir -p /bko/keys
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do
    cp "$stick$KEYS_PATH/$f" /bko/keys/ || fail "no $f on the stick"
done
umask 022
umount $stick || fail "the stick can't be unmounted"
usb_off
[ -s /bko/usb ] && [ ! -e "/dev/disk/by-uuid/$DRIVE_UUID" ] || fail "the stick is still in sight"

# As iso-scan: mounted on /cdrom, where cdrom-detect takes it as it is, and
# the udebs that cdrom-detect would have asked for.  "hybrid", as it says of
# the image on a USB stick: apt-setup and grub-installer then don't look for a
# CD drive.
mkdir -p /cdrom
mount -t iso9660 -o loop,ro,exec /bko/ram/lilidog.iso /cdrom || fail "the ISO can't be mounted"
[ -e /cdrom/.disk/info ] || fail "no .disk/info in the ISO"
debconf-set cdrom-detect/hybrid true || fail "debconf: cdrom-detect/hybrid"
anna-install eject-udeb apt-cdrom-setup || fail "anna-install"
say "the medium is ready: $(cat /cdrom/.disk/info)"
SH
}

disk_sh() {
    cat <<'SH'
. /bko/lib.sh
export DEBIAN_FRONTEND=noninteractive
. /usr/share/debconf/confmodule
udevadm settle || true
disk='' n=0
for b in /sys/block/*; do
    # (One path to a multipath NVMe disk, nvme0c0n1, has the serial too.)
    [ "$(cat "$b/hidden" 2>/dev/null)" != 1 ] || continue
    s=$(cat "$b/device/serial" 2>/dev/null || cat "$b/serial" 2>/dev/null) || continue
    [ "$(echo $s)" = "$SERIAL" ] || continue
    disk=/dev/${b##*/} n=$((n + 1))
done
[ "$n" = 1 ] && [ -b "$disk" ] || fail "$n disks have the serial $SERIAL, not one"
! grep -q "^$disk" /proc/mounts || fail "$disk is mounted"
say "the disk is $disk ($SERIAL)"
db_set partman-auto/disk "$disk" && db_fset partman-auto/disk seen true || fail "debconf: partman-auto/disk"
for q in partman-crypto/passphrase partman-crypto/passphrase-again; do
    db_set $q "$(cat $pass)" && db_fset $q seen true || fail "debconf: $q"
done
SH
}

late_sh() {
    cat <<'SH'
. /bko/lib.sh
T=/target
# The volume opens with the stick's passphrase, as partman was told it.
dev=$(sed -n 's/^[^# ][^ ]* *UUID=\([^ ]*\) .*/\1/p' $T/etc/crypttab)
[ -n "$dev" ] && cryptsetup open --test-passphrase --key-file $pass "/dev/disk/by-uuid/$dev" ||
    fail "the new volume (UUID ${dev:-none in crypttab}) doesn't open with the stick's passphrase"

# Neither is in the image: from the mirror, which the image's late command set.
n=0
until in-target apt-get -o Acquire::Retries=3 update &&
    in-target sh -c 'DEBIAN_FRONTEND=noninteractive apt-get -y -o Acquire::Retries=3 install openssh-server avahi-daemon'; do
    n=$((n + 1))
    [ $n -lt 5 ] || fail "openssh-server and avahi-daemon can't be installed from the mirror"
    sleep 20
done

mkdir -p $T/root/.ssh && chmod 700 $T/root/.ssh &&
    cp /bko/keys/authorized_keys $T/root/.ssh/authorized_keys && chmod 600 $T/root/.ssh/authorized_keys || fail "root's authorized_keys"
cp /bko/keys/ssh_host_ed25519_key /bko/keys/ssh_host_ed25519_key.pub $T/etc/ssh/ &&
    chmod 600 $T/etc/ssh/ssh_host_ed25519_key && chmod 644 $T/etc/ssh/ssh_host_ed25519_key.pub || fail "the fixed host key"
printf '# BackShot1: root by key only (lilidog-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
    >$T/etc/ssh/sshd_config.d/10-backshot1.conf || fail "sshd_config.d"
in-target systemctl enable ssh.service avahi-daemon.service || fail "ssh and avahi-daemon can't be enabled"

# tester's password: random, in /root/tester-password only.
(umask 077; head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20 >$T/root/tester-password)
[ "$(wc -c <$T/root/tester-password)" -ge 17 ] || fail "no password for $USERNAME"
chroot $T sh -c 'printf "%s:%s\n" "$1" "$(cat /root/tester-password)" | chpasswd' sh "$USERNAME" || fail "$USERNAME's password"
: >/bko/late-ok
say "late.sh is done"
SH
}

result_sh() {
    cat <<'SH'
#!/bin/sh
. /bko/lib.sh
T=/target
[ -e /bko/late-ok ] || fail "late.sh didn't finish"
[ -s $T/boot/efi/EFI/lilidog/grubx64.efi ] || fail "no EFI/lilidog/grubx64.efi on the ESP"
[ -s $T/boot/grub/grub.cfg ] || fail "no grub.cfg"
! grep -q osprober $T/boot/grub/grub.cfg || fail "grub.cfg lists another system"
! grep -q "$DRIVE_UUID" $T/etc/fstab $T/etc/crypttab $T/boot/grub/grub.cfg || fail "the stick is in fstab, crypttab or grub.cfg"
f=$(grep -rlF -f $pass $T/etc $T/root $T/boot $T/var/log $T/var/cache/debconf 2>/dev/null)
[ -z "$f" ] || fail "the passphrase is in the new system: $f"
rm -f $pass
rm -rf /bko/keys
save BKO-LILIDOG-INSTALL-OK || fail "RESULT can't be written to the stick"
next_disk
: >/bko/done
exit 0
SH
}

watch_sh() {
    cat <<'SH'
. /bko/lib.sh
trap '' HUP
n=0 size=0 same=0
while [ ! -e /bko/done ]; do
    sleep 10
    n=$((n + 1)) same=$((same + 1)) was=$size
    size=$(wc -c </var/log/syslog)
    [ "$size" = "$was" ] || same=0
    m=$(grep "main-menu.*Configuring '.*' failed" /var/log/syslog | tail -n 1)
    [ -z "$m" ] || fail "a step of the installer failed: $m"
    [ $same -lt $((STALL_LIMIT * 6)) ] || fail "nothing new in the installer's log for $STALL_LIMIT minutes: it waits for an answer?"
    [ $n -lt $((INSTALL_LIMIT * 6)) ] || fail "the installer hasn't finished within $INSTALL_LIMIT minutes"
done
# Only unmounting is left; a restart that hangs is ended here.
sleep 300
sync
reboot -f
SH
}

# initrd_read INITRD [NAME]: the names in INITRD, a gzipped newc cpio, or the
# file NAME (the rescue system has no cpio).
initrd_read() {
    python3 - "$@" <<'PY'
import gzip, sys
with gzip.open(sys.argv[1]) as fh:
    data = fh.read()
at, names = 0, []
while True:
    if data[at:at + 6] != b"070701":
        sys.exit("%s isn't a newc cpio at byte %d" % (sys.argv[1], at))
    size, length = int(data[at + 54:at + 62], 16), int(data[at + 94:at + 102], 16)
    name = data[at + 110:at + 109 + length].decode()
    start = (at + 110 + length + 3) & ~3
    if name == "TRAILER!!!":
        break
    if sys.argv[2:] == [name]:
        sys.stdout.buffer.write(data[start:start + size])
        sys.exit()
    names.append(name)
    at = (start + size + 3) & ~3
if sys.argv[2:]:
    sys.exit("%s has no %s" % (sys.argv[1], sys.argv[2]))
print("\n".join(names))
PY
}

# initrd_append INITRD FILE NAME MODE [FILE NAME MODE]...: a newc cpio of each
# FILE as NAME (MODE in octal, owned by root, with its directories), appended to
# INITRD after zeros to a 4-byte boundary: the kernel unpacks the archives one
# after the other, later files on top.
initrd_append() {
    python3 - "$@" <<'PY'
import sys
out, rest = sys.argv[1], sys.argv[2:]
def entry(name, mode, data=b""):
    name = name.encode() + b"\0"
    h = b"070701" + b"".join(b"%08X" % v for v in (0, mode, 0, 0, 1, 0, len(data), 0, 0, 0, 0, len(name), 0))
    pad = lambda n: b"\0" * (-n % 4)
    return h + name + pad(110 + len(name)) + data + pad(len(data))
arc, dirs = b"", set()
for f, name, mode in zip(rest[::3], rest[1::3], rest[2::3]):
    parts = name.split("/")
    for i in range(1, len(parts)):
        d = "/".join(parts[:i])
        if d not in dirs:
            dirs.add(d)
            arc += entry(d, 0o40755)
    with open(f, "rb") as fh:
        arc += entry(name, 0o100000 | int(mode, 8), fh.read())
arc += entry("TRAILER!!!", 0)
with open(out, "ab") as fh:
    fh.write(b"\0" * (-fh.tell() % 4) + arc + b"\0" * (-len(arc) % 512))
PY
}

# kexec ACTION [KERNEL INITRD CMDLINE]: kexec_file_load(2) (x86-64's syscall
# 320) with KERNEL, INITRD and CMDLINE (load), or with KEXEC_FILE_UNLOAD
# (unload); or reboot(2) into the loaded kernel (exec).
kexec() {
    python3 - "$@" <<'PY'
import ctypes, os, sys
libc = ctypes.CDLL(None, use_errno=True)
what = sys.argv[1]
if what == "exec":
    os.sync()
    libc.reboot(ctypes.c_int(0x45584543))     # LINUX_REBOOT_CMD_KEXEC
    sys.exit("reboot(LINUX_REBOOT_CMD_KEXEC): " + os.strerror(ctypes.get_errno()))
if what == "unload":
    r = libc.syscall(ctypes.c_long(320), ctypes.c_int(-1), ctypes.c_int(-1), ctypes.c_ulong(0), None, ctypes.c_ulong(1))
else:
    k, i = os.open(sys.argv[2], os.O_RDONLY), os.open(sys.argv[3], os.O_RDONLY)
    cmd = sys.argv[4].encode() + b"\0"
    r = libc.syscall(ctypes.c_long(320), ctypes.c_int(k), ctypes.c_int(i), ctypes.c_ulong(len(cmd)), ctypes.c_char_p(cmd), ctypes.c_ulong(0))
if r != 0:
    sys.exit("kexec_file_load (%s): %s" % (what, os.strerror(ctypes.get_errno())))
PY
}

# --- Arguments --------------------------------------------------------------------------
[[ $# -eq 4 ]] || die "$USAGE"
SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4 LOG_TTY=${LILIDOG_LOG_TTY:-}
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
[[ -z $LOG_TTY || $LOG_TTY =~ ^ttyS[0-9]$ ]] || die "LILIDOG_LOG_TTY \"$LOG_TTY\" isn't a serial port (ttyS0)"
[[ $EUID -eq 0 ]] || die "run it as root"
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
[[ $(uname -m) == x86_64 ]] || die "this is $(uname -m): kexec_file_load is syscall 320 on x86-64 only"
ram=$(awk '/^MemTotal:/ { print int($2 / 1024) }' /proc/meminfo)
((ram >= MIN_RAM_MIB)) || die "this machine has $ram MiB of RAM: the installer keeps the ISO in RAM and wants $MIN_RAM_MIB"
[[ -s $ISO ]] || die "no $ISO"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
check_passphrase "$KEYS/disk-passphrase"
for t in lsblk findmnt blkid sha256sum python3 mount umount dpkg-deb od ip; do
    command -v $t >/dev/null || die "this system has no $t"
done

# --- The disk, by serial and nothing else -------------------------------------------------
holder() { lsblk -snlpo NAME,TYPE "$1" 2>/dev/null | awk '$2 == "disk" { print $1 }' | tail -n 1; }
disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$SERIAL" '$2 == "disk" && $3 == s { print $1 }')
[[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] || die "not exactly one disk has serial $SERIAL (found: $(paste -sd ' ' - <<<"${disks:-none}"))"
DISK=$disks
[[ $(lsblk -dno TRAN "$DISK" | tr -d ' ') != usb ]] || die "$DISK (serial $SERIAL) is a USB disk"
for p in "$ISO" "$KEYS"; do
    [[ $(holder "$(findmnt -nro SOURCE --target "$p")") != "$DISK" ]] || die "$p is on $DISK"
done
if src=$(findmnt -nro SOURCE /cdrom 2>/dev/null) && [[ -n $src ]]; then
    [[ $(holder "$src") != "$DISK" ]] || die "the rescue system is on $DISK"
fi
if lsblk -nro MOUNTPOINTS "$DISK" | grep -q .; then die "something on $DISK is mounted"; fi
# (disk.sh finds it so, in the installer.)
b=/sys/block/${DISK#/dev/}
s=$(cat "$b/device/serial" 2>/dev/null || cat "$b/serial" 2>/dev/null || true)
[[ $(xargs <<<"$s") == "$SERIAL" ]] || die "$DISK has no serial in $b: the installer couldn't find it by that (NVMe and virtio disks only)"

# --- The stick: the ISO and the keys, one ext4 that the installer mounts -------------------
read -r DRIVE_MNT DRIVE_SRC DRIVE_FS < <(findmnt -nro TARGET,SOURCE,FSTYPE --target "$ISO")
[[ $(findmnt -nro TARGET --target "$KEYS") == "$DRIVE_MNT" ]] || die "$ISO and $KEYS aren't on one file system (the installer reads both from it)"
[[ $DRIVE_FS == ext4 ]] || die "the file system of $ISO is $DRIVE_FS: ext4, please (the installer gets no other module)"
DRIVE_DISK=$(holder "$DRIVE_SRC")
[[ $(lsblk -dno TRAN "$DRIVE_DISK" | tr -d ' ') == usb ]] || die "$ISO is on $DRIVE_DISK, which isn't a USB disk: the installer couldn't hide it"
DRIVE_UUID=$(blkid -s UUID -o value "$DRIVE_SRC")
[[ $DRIVE_UUID =~ ^[A-Za-z0-9-]+$ ]] || die "$DRIVE_SRC has no UUID that the installer could find it by"
rel() { local r; r=$(realpath "$1"); printf '%s\n' "${r#"${DRIVE_MNT%/}"}"; }
ISO_PATH=$(rel "$ISO") KEYS_PATH=$(rel "$KEYS")
OUT_PATH=$(dirname "$ISO_PATH")
OUT_PATH=${OUT_PATH%/}/install-$(date +%Y%m%d-%H%M%S)
for p in "$ISO_PATH" "$KEYS_PATH" "$OUT_PATH"; do plain_path "$p" || die "\"$p\" (on the stick) has characters the installer's scripts can't carry"; done
# The entry that the firmware booted the rescue by, for a failure's restart.
# (Four bytes of attributes first; od can't seek in efivarfs.)
STICK_BOOT=$(od -An -tx1 /sys/firmware/efi/efivars/BootCurrent-8be4df61-93ca-11d2-aa0d-00e098032b8c 2>/dev/null | awk '{ print $6 $5 }') || STICK_BOOT=
[[ $STICK_BOOT =~ ^[0-9a-f]{4}$ ]] || { STICK_BOOT=; echo "(no BootCurrent: after a failure the firmware picks what to boot)"; }
[[ $(stat -f -c '%a %S' "$DRIVE_MNT" | awk '{ print int($1 * $2 / 1048576) }') -ge $MIN_FREE_MIB ]] ||
    die "less than $MIN_FREE_MIB MiB free on the stick's $DRIVE_MNT: the installer's logs and RESULT go there"

# --- The network card: the rescue's, by the address it was made with -----------------------
NIC=$(ip -4 route show default | awk '{ for (i = 1; i < NF; i++) if ($i == "dev") { print $(i + 1); exit } }')
[[ -n $NIC ]] || die "the rescue has no IPv4 default route: the installer needs the wired network and Debian's mirror"
[[ -e /sys/class/net/$NIC/device && ! -e /sys/class/net/$NIC/phy80211 ]] || die "the rescue's default route goes by $NIC, which isn't a wired network card"
MAC=$(ip -o link show dev "$NIC" | sed -n 's/.* permaddr \([0-9a-f:]*\).*/\1/p')     # (shown when it isn't the one in use)
[[ -n $MAC ]] || MAC=$(cat "/sys/class/net/$NIC/address")
[[ $MAC =~ ^([0-9a-f]{2}:){5}[0-9a-f]{2}$ ]] || die "$NIC has no Ethernet address that the installer could find it by (\"$MAC\")"
echo "the disk: $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' ')), to be ERASED by the installer"
echo "the stick: $DRIVE_SRC (UUID $DRIVE_UUID) on $DRIVE_DISK, booted by Boot${STICK_BOOT:-?}"
echo "the network card: $NIC ($MAC)"

step "checking $(basename "$ISO")"
[[ $(stat -c %s "$ISO") == "$ISO_BYTES" ]] || die "$ISO is $(stat -c %s "$ISO") bytes, not $ISO_BYTES ($ISO_NAME)"
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256 ($ISO_NAME)"

# --- The installer: its kernel and initrd, the answers and scripts appended -----------------
cleanup() {
    set +e
    if findmnt -rn "$W/iso" >/dev/null; then umount "$W/iso"; fi
    if findmnt -rn "$W" >/dev/null; then umount "$W"; fi
    rmdir "$W" 2>/dev/null
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=512M,mode=0700 bko-lilidog "$W"
mkdir "$W/iso" "$W/add" "$W/udeb"
mount -o loop,ro "$ISO" "$W/iso"
[[ -s $W/iso/install/vmlinuz && -s $W/iso/install/initrd.gz ]] || die "$ISO has no install/vmlinuz or install/initrd.gz"
echo "image: $(cat "$W/iso/.disk/info")"
cp "$W/iso/install/vmlinuz" "$W/vmlinuz"
cp "$W/iso/install/initrd.gz" "$W/initrd.gz"
chmod u+w "$W/initrd.gz"
initrd_read "$W/initrd.gz" preseed.cfg >"$W/image-preseed.cfg" || die "the image's initrd can't be read"
[[ -s $W/image-preseed.cfg ]] || die "no preseed.cfg in the image's initrd: the installer's own answers have changed"
late=$(image_late "$W/image-preseed.cfg")
# The modules that the initrd lacks, from the image's own udebs.
args=()
for m in ext4 loop; do
    u=("$W"/iso/pool*/main/l/linux*/"$m"-modules-*-di_*_amd64.udeb)
    [[ ${#u[@]} -eq 1 && -s ${u[0]} ]] || die "not exactly one $m-modules udeb in the image's pool: ${u[*]}"
    dpkg-deb -x "${u[0]}" "$W/udeb"
done
while IFS= read -r f; do
    f=${f#"$W/udeb/"}
    args+=("$W/udeb/$f" "usr/${f#usr/}" 644)
done < <(find "$W/udeb" -name '*.ko*' -type f)
umount "$W/iso"
KVER=$(sed -n 's,^usr/lib/modules/\([^/]*\)/kernel/.*/ext4\.ko.*,\1,p' < <(printf '%s\n' "${args[@]}"))
[[ -n $KVER ]] && initrd_read "$W/initrd.gz" | grep "^usr/lib/modules/$KVER/kernel/" >/dev/null ||
    die "the image's ext4 module is for kernel ${KVER:-?}, which its initrd isn't"

{ cat "$W/image-preseed.cfg"; echo; preseed_text "$HOST" "$late" "$MAC"; } >"$W/add/preseed.cfg"
conf_text >"$W/add/conf"
for f in lib early disk late watch; do "${f}_sh" >"$W/add/$f.sh"; args+=("$W/add/$f.sh" "bko/$f.sh" 644); done
result_sh >"$W/add/result"
args+=("$W/add/preseed.cfg" preseed.cfg 644 "$W/add/conf" bko/conf 644 "$W/add/result" usr/lib/finish-install.d/94zbko-result 755)
! grep -rqaF -f "$KEYS/disk-passphrase" "$W/add" || die "the passphrase is in what goes to the installer's initrd"
initrd_append "$W/initrd.gz" "${args[@]}"
CMDLINE=$(installer_cmdline)
echo "the installer's command line: $CMDLINE"
echo "the installer's kernel: $KVER; its logs: the stick's ${OUT_PATH#/}/"

step "loading the installer's kernel (kexec_file_load)"
ld=/sys/kernel/security/lockdown
[[ ! -r $ld ]] || grep -q '\[none\]' "$ld" || die "the kernel is locked down ($(cat "$ld")): Secure Boot is on? kexec_file_load would take only signed kernels it trusts"
[[ $(cat /proc/sys/kernel/kexec_load_disabled 2>/dev/null || echo 0) == 0 ]] || die "kexec is disabled (kernel.kexec_load_disabled)"
kexec load "$W/vmlinuz" "$W/initrd.gz" "$CMDLINE" || die "the kernel didn't take the installer's kernel"
[[ $(cat /sys/kernel/kexec_loaded 2>/dev/null) == 1 ]] || die "/sys/kernel/kexec_loaded isn't 1 after loading"
trap - EXIT
cleanup
if [[ ${LILIDOG_NO_EXEC:-} == 1 ]]; then
    kexec unload || die "couldn't unload it again"
    echo "LILIDOG_NO_EXEC=1: unloaded again; nothing was booted and $DISK is as it was"
    echo BKO-LILIDOG-KEXEC-DRY
    exit 0
fi

step "booting the installer: it installs Lilidog onto $DISK and restarts into it"
sync
mount -o remount,ro "$DRIVE_MNT" 2>/dev/null || echo "(the stick's $DRIVE_MNT stays read-write: something has a file open for writing)"
echo BKO-LILIDOG-KEXEC
# A moment for this output to reach the caller over SSH; if the reboot into
# it fails, the child unloads it, or a later plain reboot of the rescue would
# boot the installer and erase the disk.
setsid bash -c "sleep 3; $(declare -f kexec); kexec exec || kexec unload" </dev/null >/dev/null 2>&1 &
exit 0
