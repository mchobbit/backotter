#!/usr/bin/env bash
# Build a private test guest of Lilidog 26.12.08 (Debian 13 underneath) or of
# one of its other editions, Beardog, Waydog and Waydog Noctalia, installed by
# the installer in its own image, which is Debian's (docs/design/lilidog.md),
# as someone does who picks "use entire disk and set up encrypted LVM" and
# "all files in one partition" and keeps every other default.
#
# Usage: ./make-lilidog.sh NAME ISO WORK_DIR
#   e.g. ./make-lilidog.sh lilidog \
#            /bkoscratch/rebuild-inputs/lilidog-26.12.08/Lilidog-Trixie-26.12.08-amd64.hybrid.iso \
#            /bkoscratch/lilidog-wt/vms/lilidog
#
# NAME is lilidog, beardog, waydog, waydog-noctalia, or lilidog-debian: Lilidog
# whose os-release says Debian, as older installs' does (the diversion of
# base-files' /usr/lib/os-release undone; the ESP keeps EFI/lilidog).  They are
# private guests, neither registered nor published: HoltTest1 reads one through
# HT_GUEST_DIR=WORK_DIR, whose last part must therefore be NAME.  ISO is the
# edition's image: it is never downloaded here, and its name, size and sha256
# must be edition()'s.
#
# Run it as `cmp-run.sh --reserve 2 5`: the VMs have 4 GiB of RAM (one at a
# time), and TMPDIR gets the installer's initrd (under 200 MiB) and what the
# check boot writes (its --snapshot).  The disk is in WORK_DIR, on the SSD;
# with WORK_DIR in the RAM disk, reserve 12 more.  It has 32 GiB, the farm's
# usual size (sparse): the installer's recipe for this layout wants 10 GB at
# least (partman-auto 177, recipes-amd64-efi/atomic).
#
# The installed packages are the image's own, not updated: the images' pools
# lack apt-mirror-setup, so the installer's "safe-upgrade" sees only the CD
# (read in all four images).  Only openssh-server and
# what it pulls in are of the day it's built: late.sh gets them from Debian's
# mirror, as the pool lacks them, so the install needs the host's network.
#
# How it installs: the image's /install/vmlinuz and /install/initrd.gz (the
# "text" entry of its boot menu), started by QEMU, UEFI without Secure Boot, with
# lilidog/preseed.cfg after the image's own answers and lilidog/late.sh in a
# second cpio on the initrd.  Beyond the defaults, the farm adds:
#   - one password for root and the user "tester", root's SSH key, and
#     openssh-server;
#   - the serial console: "console=tty0 console=ttyS0,115200n8" after the "---"
#     of the installer's command line, which grub-installer puts in
#     GRUB_CMDLINE_LINUX (with GRUB_TERMINAL=serial, as the installer itself
#     ran on a serial console).  cryptroot asks on the last console=: "Please
#     unlock disk vda3_crypt: ", which console-boot.py answers.  No
#     plymouth.enable=0 is needed: the images have no Plymouth, which would ask
#     on the screen (the check boot says so if one came: then add it to KARGS);
#   - no pass of random data over the disk, no tasksel.
# grub-installer 1.212 copies GRUB to EFI/BOOT too when that path is empty.
# That is its default and stays; the guest still boots by its NVRAM entry.
#
# Results, in WORK_DIR:
#   NAME.qcow2            the guest's disk, with a qcow2 snapshot
#                         "fresh-install" taken after the check boot
#   console-passphrase    the LUKS passphrase (mode 600, no final newline)
#   uefi-vars.fd          its OVMF variable store, with grub-install's entry
#   vm-run-options        RUN_OPTIONS, below: ht1.sh and vm-run boot it so
#   root-password         the password of root and of "tester" (mode 600)
#   id_ed25519, .pub      SSH key that logs in as root
#   check-boot.txt        what the installed system is, for the design document
#                         (os-release, partitions, fstab, crypttab, the ESP,
#                         package versions...), then the checks: "ok", "NOTE"
#                         (not as the document expected; the build goes on) and
#                         "FAIL"
#   image-preseed.cfg     the image's own answers to the installer
#   install-serial.log, check-boot-serial.log; lilidog-debian also has
#   debian-id.txt and debian-id-serial.log, of the boot that changed os-release
# On a failure WORK_DIR/failed-<time>/ gets vm-run's logs; the rest stays in
# WORK_DIR.  Move WORK_DIR away to build again.
#
# Needs: qemu-system-x86_64 with KVM, OVMF, qemu-img, xorriso, GNU cpio,
# openssl, python3, ssh.  Runs as an ordinary user in the kvm group.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

DISK_SIZE=32G
INSTALL_TIMEOUT=3600
BOOT_TIMEOUT=900
KARGS="console=tty0 console=ttyS0,115200n8"
# --guest-vars: grub-install's NVRAM entry, as a testbed boots it.
# --disk-serials: the disk keeps the serial it was installed with.
RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOLILITEST --memory 4096"

here=$(dirname "$(realpath "$0")")
die() { echo "make-lilidog: $*" >&2; exit 1; }

# edition NAME: the image's name, size and sha256, the guest's host name, its
# os-release's ID and NAME, and the directory expected on the ESP (NAME's first
# word, in lower case).  The host names occur nowhere else in the systems.
# PENDING: a sum not known yet; nothing is built from such an image.
edition() {
    local lili="Lilidog-Trixie-26.12.08-amd64.hybrid.iso 2174648320" lili_sum=c8a00c425f493a726182c98d5680b6f3671a43e09d493976b75655bf638b6d95
    case $1 in
        lilidog)         echo "$lili $lili_sum lilitest Lilidog lilidog Lilidog GNU/Linux" ;;
        lilidog-debian)  echo "$lili $lili_sum lilidebtest debian lilidog Debian GNU/Linux" ;;
        beardog)         echo "Beardog-Trixie-26.12.08-amd64.hybrid.iso 1884717056 7686f021384734f577aa91c12fd136032868fa05977817f00db4211b97058ff5 beartest Beardog beardog Beardog GNU/Linux" ;;
        waydog)          echo "Waydog-Trixie-26.12.08-amd64.hybrid.iso 1942355968 1f90d92aa87f7ac53d545a873fbdc446b7dc7cd41b20f042fb8a5fc1c437edd3 waytest waydog waydog Waydog GNU/Linux" ;;
        waydog-noctalia) echo "Waydog-Trixie-Noctalia-26.12.08-amd64.hybrid.iso 1962934272 ae3c37961d6226bb0ea60a44257b433598036f863eb9b3044ec29e91d1b48c8f nocttest waydog waydog Waydog Noctalia GNU/Linux" ;;
        *) return 1 ;;
    esac
}

# debian_id_script: lilidog-debian's change, run as root by bash -s: the
# image's local diversion undone, so that base-files' own file is back, then
# grub.cfg written again, as the next kernel update would.  GRUB isn't
# installed again.
debian_id_script() {
    cat <<'SH'
set -euo pipefail
f=/usr/lib/os-release
[ "$(dpkg-divert --truename $f)" = $f.debian ] || { echo "$f isn't diverted to $f.debian"; exit 1; }
rm $f
dpkg-divert --remove --rename $f
[ "$(dpkg-divert --truename $f)" = $f ] && [ ! -e $f.debian ] || { echo "the diversion is still there"; exit 1; }
cat /etc/os-release
grep -qx ID=debian /etc/os-release || { echo "/etc/os-release doesn't say debian"; exit 1; }
update-grub 2>&1
SH
}

# check_script: the check boot's facts and checks, run as root by bash -s.  t
# is a check that fails the build, n one that is only noted: the design
# document guessed it.  All in one function, so that bash has read its whole
# input before anything in it could.
check_script() {
    printf 'HOST=%q ID=%q OSNAME=%q DIR=%q KARGS=%q\n' "$host" "$id" "$osname" "$dir" "$KARGS"
    cat <<'SH'
fail=0
t() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }
n() { if eval "$2"; then echo "ok    $1"; else echo "NOTE  not so: $1"; fi; }
show() { echo; echo "== $*"; "$@"; }
os() { (. /etc/os-release; eval "echo \"\$$1\""); }
hash_of() { getent shadow "$1" | cut -d: -f2; }
checks() {
    root=$(findmnt -no SOURCE /)
    part=$(lsblk -nrso PATH,TYPE "$root" | awk '$2 == "part" { print $1; exit }')
    U=$(cryptsetup luksUUID "$part")
    state=$(systemctl is-system-running --wait)
    current=$(efibootmgr | sed -n 's/^BootCurrent: //p')
    entry=$(efibootmgr -v | grep "^Boot$current")
    esp=$(find /boot/efi -type f | sort)
    echo "state: $state"
    show uname -r; show cat /proc/cmdline; show ls -l /etc/os-release /usr/lib/os-release; show cat /etc/os-release
    show lsblk -o NAME,SIZE,TYPE,FSTYPE,FSVER,LABEL,PARTLABEL,MOUNTPOINTS; show sfdisk -d /dev/vda; show findmnt -R /
    show cat /etc/fstab; show cat /etc/crypttab; show swapon --show; show vgs --units m; show lvs --units m
    show df -B1 / /boot /boot/efi; show efibootmgr -v; echo; echo "== /boot/efi"; echo "$esp"
    show grep -v '^#' /etc/default/grub; show ls -l /etc/resolv.conf; show cat /etc/hosts; show dpkg-divert --list
    show dpkg-query -W 'linux-image-*' systemd initramfs-tools 'cryptsetup*' 'grub*' 'shim*' efibootmgr lvm2 base-files \
        os-prober openssh-server network-manager 'live-*' dracut-core plymouth
    show systemctl --failed --no-legend --plain
    echo; echo "== checks"
    t "os-release: ID $ID, NAME $OSNAME, VERSION_ID 13" '[ "$(os ID)" = "$ID" ] && [ "$(os NAME)" = "$OSNAME" ] && [ "$(os VERSION_ID)" = 13 ]'
    t "host name $HOST" '[ "$(hostname)" = "$HOST" ]'
    t "/ is ext4 on LVM on LUKS2 on a partition" \
        '[ "$(findmnt -no FSTYPE /)" = ext4 ] && [ "$(lsblk -nrso TYPE "$root" | xargs)" = "lvm crypt part disk" ] &&
         cryptsetup luksDump "$part" | grep -qE "^Version:[[:space:]]+2\$"'
    t "crypttab: one line, that partition by UUID, no key file" \
        '[ "$(grep -v "^#" /etc/crypttab | awk "NF { print \$2, \$3 }")" = "UUID=$U none" ]'
    t "the firmware booted the first entry of BootOrder, on the disk's ESP" \
        '[ -n "$current" ] && efibootmgr | grep -qE "^BootOrder: $current(,|\$)" && echo "$entry" | grep -q "HD("'
    t "the serial console is on the command line" 'grep -q -- "$KARGS" /proc/cmdline'
    t "sshd is enabled; root and tester have one password" \
        'systemctl is-enabled -q ssh.service && case $(hash_of root) in "\$6\$"*) true ;; *) false ;; esac && [ "$(hash_of root)" = "$(hash_of tester)" ]'
    n "the ESP has EFI/$DIR with shimx64.efi and grubx64.efi" \
        'echo "$esp" | grep -qx "/boot/efi/EFI/$DIR/shimx64.efi" && echo "$esp" | grep -qx "/boot/efi/EFI/$DIR/grubx64.efi"'
    n "the ESP has no EFI/debian" '! echo "$esp" | grep -qi "/EFI/debian/"'
    n "the ESP has the fallback EFI/BOOT/BOOTX64.EFI" 'echo "$esp" | grep -qi "/EFI/BOOT/BOOTX64.EFI\$"'
    n "the NVRAM entry starts EFI/$DIR's shim" 'echo "$entry" | grep -qi "EFI.$DIR.shimx64.efi"'
    n "/boot is an ext4 partition of its own" '[ "$(findmnt -no FSTYPE /boot)" = ext4 ]'
    n "crypttab's options are luks,discard,x-initrd.attach" '[ "$(grep -v "^#" /etc/crypttab | awk "NF { print \$4 }")" = luks,discard,x-initrd.attach ]'
    n "update-initramfs isn't diverted" '! dpkg-divert --list | grep -q update-initramfs'
    n "no live-boot or live-config is left" '! dpkg-query -W -f "\${db:Status-Abbrev}\n" live-boot live-config 2>/dev/null | grep -q "^ii"'
    n "no Plymouth" '! dpkg-query -W -f "\${db:Status-Abbrev}\n" plymouth 2>/dev/null | grep -q "^ii"'
    n "the boot finished, no unit failed" '[ "$state" = running ]'
}
checks </dev/null 2>&1; exit $fail
SH
}

[[ $# -eq 3 ]] || die "usage: $0 NAME ISO WORK_DIR"
name=$1
row=$(edition "$name") || die "NAME is lilidog, lilidog-debian, beardog, waydog or waydog-noctalia, not '$name'"
read -r iso_name iso_size iso_sum host id dir osname <<<"$row"
[[ $(basename "$3") == "$name" ]] || die "WORK_DIR's last part must be $name (ht1.sh's HT_GUEST_DIR), not $(basename "$3")"
[[ -f $2 ]] || die "no such ISO: $2"
[[ ${2##*/} == "$iso_name" ]] || die "$name's ISO is $iso_name, not ${2##*/}"
[[ $iso_sum != PENDING ]] || die "$iso_name's sha256 isn't in edition() yet (PENDING): fill it in first"
iso=$(realpath "$2")
size=$(wc -c <"$iso")
((size == iso_size)) || die "$iso_name has $((size)) bytes, not $iso_size"
for c in qemu-system-x86_64 qemu-img xorriso cpio openssl python3 ssh ssh-keygen sha256sum setsid timeout; do
    command -v $c >/dev/null || die "needs $c"
done
DISK=$name.qcow2
[[ ! -e $3/$DISK ]] || die "$3/$DISK already exists; move $3 away to rebuild"
[[ $(sha256sum <"$iso" | cut -d' ' -f1) == "$iso_sum" ]] || die "$iso_name's sha256 isn't $iso_sum"
mkdir -p "$3"
cd "$3"
wdir=$(pwd)

work=$(mktemp -d)
vm_pid=""
cleanup() {
    local rc=$? d
    # (|| :, for set -e: a VM that is gone fails the kill, which would end
    # this trap here.  TERM goes on to vm-run and QEMU.)
    if [[ -n $vm_pid ]]; then kill "$vm_pid" 2>/dev/null || :; wait "$vm_pid" 2>/dev/null || :; fi
    if ((rc != 0)); then
        d=$wdir/failed-$(date +%Y%m%dT%H%M%S)
        mkdir -p "$d" && cp -p "$work"/*.log "$d/" 2>/dev/null || :
        echo "make-lilidog: failed; vm-run's logs are in $d, the rest in $wdir" >&2
    fi
    rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 143' TERM
trap 'exit 130' INT

free_port() { python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'; }

# boot WHAT OPTIONS...: the guest as vm-run-options says, plus OPTIONS, its
# console in WHAT-serial.log, the passphrase typed there by console-boot.py;
# returns once root answers on SSH (ssh_root), else dies.
boot() {
    local what=$1 port opts end=$((SECONDS + BOOT_TIMEOUT)) t0=$SECONDS; shift
    port=$(free_port)
    ssh_root=(ssh -q -i id_ed25519 -p "$port" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null
        -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=30 root@127.0.0.1)
    read -ra opts <vm-run-options
    SSH_PORT=$port setsid python3 "$here/console-boot.py" "$what-serial.log" console-passphrase -- \
        "$here/vm-run" "${opts[@]}" "$@" "$DISK" </dev/null >"$work/$what-vm-run.log" 2>&1 &
    vm_pid=$!
    while ((SECONDS < end)) && kill -0 "$vm_pid" 2>/dev/null; do
        if timeout 30 "${ssh_root[@]}" true </dev/null 2>/dev/null; then
            echo "$what: root's SSH answered $((SECONDS - t0)) s after power-on"
            return 0
        fi
        sleep 5
    done
    cat "$work/$what-vm-run.log" >&2
    die "$what: the guest never answered on SSH; see $wdir/$what-serial.log"
}
# halt: the guest powers itself off.
halt() {
    timeout 60 "${ssh_root[@]}" 'sync; systemctl poweroff' </dev/null 2>/dev/null || :
    for _ in $(seq 90); do kill -0 "$vm_pid" 2>/dev/null || break; sleep 2; done
    ! kill -0 "$vm_pid" 2>/dev/null || die "the guest did not power off"
    wait "$vm_pid" 2>/dev/null || :
    vm_pid=""
}

# --- The installer's kernel and initrd, with the answers added -------------------------
umask 077
password=$(openssl rand -base64 18)
printf '%s\n' "$password" >root-password
hash=$(printf '%s' "$password" | openssl passwd -6 -stdin)
passphrase=$(openssl rand -hex 12)
printf '%s' "$passphrase" >console-passphrase
[[ -e id_ed25519 ]] || ssh-keygen -q -t ed25519 -N '' -C "root@$name test guest" -f id_ed25519
echo "$RUN_OPTIONS" >vm-run-options
chmod 644 vm-run-options id_ed25519.pub
mkdir "$work/image" "$work/add"
xorriso -osirrox on -indev "$iso" -extract /install/vmlinuz "$work/vmlinuz" \
    -extract /install/initrd.gz "$work/initrd.gz" 2>/dev/null || die "$iso_name lacks /install/vmlinuz or /install/initrd.gz"
chmod u+w "$work/vmlinuz" "$work/initrd.gz"
# The image's own answers, which a new /preseed.cfg would hide.
gzip -dc "$work/initrd.gz" >"$work/initrd.cpio"
(cd "$work/image" && cpio -i --quiet preseed.cfg <"$work/initrd.cpio")
rm "$work/initrd.cpio"
[[ -s $work/image/preseed.cfg ]] || die "no /preseed.cfg in $iso_name's initrd: the installer's own answers have changed"
install -m 644 "$work/image/preseed.cfg" image-preseed.cfg
late=$(sed -n 's/^d-i preseed\/late_command string //p' image-preseed.cfg)
[[ -n $late && $late != *$'\n'* && $late != *\\ ]] || die "image-preseed.cfg hasn't one late_command on one line"
# fill FILE: FILE with its @WORDS@ filled in, and none left.
fill() {
    local text
    text=$(<"$1")
    text=${text//@HOSTNAME@/"$host"} text=${text//@PASSWORD_HASH@/"$hash"}
    text=${text//@PASSPHRASE@/"$passphrase"} text=${text//@IMAGE_LATE@/"$late"}
    [[ ! $text =~ @[A-Z_]+@ ]] || die "${1##*/}: ${BASH_REMATCH[0]} left unfilled"
    printf '%s\n' "$text"
}
{ cat image-preseed.cfg; echo; fill "$here/lilidog/preseed.cfg"; } >"$work/add/preseed.cfg"
fill "$here/lilidog/late.sh" >"$work/add/bko-late.sh"
cp id_ed25519.pub "$work/add/bko-authorized_keys"
umask 022
# A second gzipped cpio archive on the initrd is unpacked over the first; d-i
# reads /preseed.cfg by itself.
(cd "$work/add" && printf '%s\n' preseed.cfg bko-late.sh bko-authorized_keys |
    cpio -o -H newc --quiet | gzip -9) >>"$work/initrd.gz"

# --- Install -------------------------------------------------------------------------
qemu-img create -q -f qcow2 "$DISK" "$DISK_SIZE"
echo "Installing; the installer's console goes to $wdir/install-serial.log"
t0=$SECONDS rc=0
# As the image's "Automated install" (auto=true priority=critical), but in plain
# text on the serial port.  The words after "---" stay on the installed system's
# command line.  --uefi-vars: a new store, which grub-install writes to.
read -ra opts <<<"${RUN_OPTIONS/--guest-vars/--uefi-vars}"
SSH_PORT=$(free_port) timeout -k 60 "$INSTALL_TIMEOUT" "$here/vm-run" "${opts[@]}" --serial-log install-serial.log \
    --cdrom "$iso" "$DISK" -- -kernel "$work/vmlinuz" -initrd "$work/initrd.gz" \
    -append "auto=true priority=critical DEBIAN_FRONTEND=text console=ttyS0,115200n8 --- quiet $KARGS" -no-reboot \
    </dev/null >"$work/install-vm-run.log" 2>&1 &
vm_pid=$!
wait "$vm_pid" || rc=$?
vm_pid=""
echo "The install took $((SECONDS - t0)) s (exit $rc)"
[[ $rc == 0 ]] || { cat "$work/install-vm-run.log" >&2; die "the install failed or timed out; see $wdir/install-serial.log"; }
grep -aq BKO-LATE-OK install-serial.log || die "the installer powered off before its end (no BKO-LATE-OK); see $wdir/install-serial.log"

# --- lilidog-debian: os-release as older installs have it --------------------------------
if [[ $name == lilidog-debian ]]; then
    boot debian-id          # (written: no --snapshot)
    debian_id_script | timeout 600 "${ssh_root[@]}" 'bash -s' >debian-id.txt 2>&1 ||
        { cat debian-id.txt >&2; die "os-release couldn't be changed; see debian-id.txt"; }
    halt
fi

# --- The check boot --------------------------------------------------------------------
boot check-boot --snapshot
check_script | timeout 900 "${ssh_root[@]}" 'bash -s' >check-boot.txt ||
    { grep '^FAIL' check-boot.txt >&2 || :; die "the check boot isn't right; see $wdir/check-boot.txt"; }
grep -E '^(ok|NOTE)  ' check-boot.txt
halt
n=$({ grep -aoE 'Please unlock disk [^ :]+' check-boot-serial.log || :; } | wc -l)
((n > 0)) || die "the initramfs's passphrase prompt never showed on the serial console; see $wdir/check-boot-serial.log"
((n == 1)) || echo "NOTE  the initramfs asked $((n)) times (check-boot-serial.log)"
! grep -aqi 'enter passphrase for' check-boot-serial.log || echo "NOTE  GRUB asked for a passphrase too (check-boot-serial.log)"
grep -aqE "(^|[^[:alnum:]])$host login:" check-boot-serial.log || echo "NOTE  no login prompt on ttyS0 (check-boot-serial.log)"
# The passphrase in no log kept here (read by path, never a command line).
leaks=$(grep -laF -f console-passphrase ./*.log ./*.txt || :)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"

qemu-img snapshot -c fresh-install "$DISK"
echo "Done: $wdir/$DISK ($(du -h "$DISK" | cut -f1) on disk), snapshot \"fresh-install\""
