#!/usr/bin/env bash
# Build a Tiny Hat test guest for BackOtter from the project's own written
# image (docs/design/tinyhat.md, "Guests"): the image gunzipped onto an 8 GiB
# disk, the ESP's grubenv given a serial console, a first boot (tinyhat64:
# UEFI; tinyhat32: SeaBIOS) in which Tiny Hat makes its THDATA partition,
# the farm's SSH key and dropbear put on THDATA offline, a second boot in
# which, over SSH, a package is installed and the marks are made, and check
# boots of the result: tinyhat64 one under UEFI (OVMF) and one under SeaBIOS,
# from the same disk; tinyhat32 one under SeaBIOS.
#
# Usage: ./make-tinyhat.sh [--port N] FLAVOR IMG WORK_DIR
#   e.g. TMPDIR=/mnt/bko-ram ./make-tinyhat.sh tinyhat64 /bkoscratch/rebuild-inputs/tinyhat/1.0.9/tinyhat-x86_64-1.0.9.img.gz vms/tinyhat64
#
# FLAVOR is the guest:
#   tinyhat64  the x86_64 image (tinyhat-x86_64-V.img.gz since 1.0.9, tinyhat64-V
#              before); boots under UEFI and SeaBIOS
#   tinyhat32  the i686 image (tinyhat-i686-V.img.gz since 1.0.9, tinyhat32-V
#              before; docs/design/tinyhat.md, "The i686, aarch64 and
#              rpi4 images", TH9): its kernel has CONFIG_EFI=n and its ESP
#              holds BOOTIA32.EFI only, so every boot of it is SeaBIOS (a
#              64-bit KVM runs the 32-bit kernel)
#
# IMG is FLAVOR's tinyhat-x86_64-1.0.9.img.gz or tinyhat-i686-1.0.9.img.gz
# (in rebuild-inputs/tinyhat/1.0.9/, beside that release's SHA256SUMS),
# checked against the SHA-256 pinned below (and against the SHA256SUMS beside
# it, if there is one; that file's SHA256SUMS.asc was checked once, when it
# was fetched, with the signer's key from Arch Linux's keyring:
# docs/design/tinyhat.md, "What TH1 found" and "The 1.0.9 re-pin").  Nothing is downloaded here but
# what the guest's pacman fetches from its mirrors itself (pacman -Sy and one
# small package: Arch's for tinyhat64, archlinux32's for tinyhat32).
#
# --port N: the SSH port on 127.0.0.1 (default: the first free one from the
# 41st of this host's slot range, testvm/hosts.json).
#
# The steps:
#   1. IMG gunzipped into a sparse raw disk in a scratch directory (TMPDIR:
#      /mnt/bko-ram under rebuild-one.sh), grown to 8 GiB.  Its MBR id must
#      be 0x7417a700 with two partitions, p1 FAT at 2048.
#   2. p1's tinyhat/grubenv gets th_cmdline=console=ttyS0,115200 (mtools and
#      the host's grub-editenv); grub.cfg appends th_cmdline to every Linux
#      entry, so no other file of the image changes.
#   3. Boot 1, UEFI (OVMF, Secure Boot off; tinyhat32: SeaBIOS): Tiny Hat's initramfs appends p3
#      on the free space, makes THDATA on it and puts this boot's upper there
#      (tinyhat-persist.service then copies the bind-mounted directories
#      in; it would make THDATA itself if the initramfs hadn't); at the
#      serial login prompt, an ACPI
#      power-off (QEMU's system_powerdown; logind's HandlePowerKey=poweroff),
#      else "doas poweroff" typed into tty1's autologin shell.
#   4. Offline (sudo: losetup, mount): on THDATA, the key in
#      home/tinyhat/.ssh/authorized_keys and state/firewall-ports with
#      22/tcp; through an overlay of the image's squashfs and
#      THDATA/root-<squashfs time>/{upper,work} (the initramfs's own layers),
#      /root/.ssh/authorized_keys, dropbear enabled (a
#      multi-user.target.wants link) and /etc/systemd/system/
#      dropbear.service.d/tinyhat.conf, which replaces the image's drop-in of
#      that name and so drops its -w (no root login).
#   5. Boot 2, UEFI (tinyhat32: SeaBIOS): over SSH as root (as tinyhat with doas if root has no
#      login), pacman -Sy and the package tree, the whiteout (rm of
#      /usr/share/licenses/dropbear/LICENSE), the opaque directory
#      (/usr/share/licenses/zlib removed and made again, holding bko-opaque),
#      /home/tinyhat/bko-home, /etc/bko-mark; probes (tinyhat/probe.sh).
#   6. The raw disk converted into WORK_DIR/FLAVOR.qcow2.  The check boots of
#      an overlay of it (vm-run --ram): UEFI, then SeaBIOS (tinyhat32: SeaBIOS
#      only); each checks the marks and records what THDATA changed in that
#      boot.
#   7. The qcow2 snapshot "fresh-install".
#
# Results, in WORK_DIR:
#   FLAVOR.qcow2         the guest's 8 GiB disk (sparse), snapshot "fresh-install"
#   id_ed25519, .pub     SSH key that logs in as root and as tinyhat
#   vm-run-options       tinyhat64: "--uefi --no-secure-boot --memory 2048"; the
#                        disk boots under SeaBIOS too (vm-run without --uefi);
#                        tinyhat32: "--memory 2048" (SeaBIOS)
#   boot1-serial.log, boot2-serial.log, check-uefi-serial.log (tinyhat64),
#   check-bios-serial.log   the serial consoles
#   offline.txt          THDATA before and after the offline step
#   pacman.log           pacman's output in boot 2
#   build.txt            what the build did and saw, with probe.sh's output
#                        after each stage
#   first-boot.txt       the check boots' probes and the build's time
#
# The guest: host name tinyhat, user tinyhat (password tinyhat, the image's;
# doas without a password through wheel), root locked as in the image (key
# only), dropbear, 2 GB RAM.  Secure Boot off: the image's shim would need
# its own certificate enrolled through MokManager.
#
# Needs: qemu-system-x86_64 with KVM, OVMF (tinyhat64), qemu-img, gzip, mtools,
# grub-editenv, sfdisk, python3, ssh, ssh-keygen, and sudo without a
# password (losetup, mount: the offline step).  Runs as an ordinary user in
# the kvm group.

set -euo pipefail

# The release (tinyhat-update --check reads VERSION_ID= here and each flavor's
# IMG_NAME= in the flavor table below); both images are of it.
VERSION_ID=1.0.9
DISK_ID=0x7417a700
DISK_SIZE=8G
MEMORY=2048
PACKAGE=tree                   # one small package from Arch's (archlinux32's) extra, in no IgnorePkg
WHITEOUT=/usr/share/licenses/dropbear/LICENSE
OPAQUE=/usr/share/licenses/zlib
FIRST_BOOT_TIMEOUT=900
BOOT_TIMEOUT=600
SEC=/usr/sbin:/sbin

here=$(dirname "$(realpath "$0")")
die() { echo "make-tinyhat: $*" >&2; exit 1; }

port=""
while [[ $# -gt 0 ]]; do
    case $1 in
        --port) port=$2; shift 2 ;;
        -*) die "unknown option $1" ;;
        *) break ;;
    esac
done
[[ $# -eq 3 ]] || die "usage: $0 [--port N] FLAVOR IMG WORK_DIR"
flavor=$1
# The flavor table: the image, the firmware of the build's boots (vm-run's
# options and a name) and the check boots ("NAME LABEL" with that firmware).
case $flavor in
tinyhat64)
    IMG_NAME=tinyhat-x86_64-1.0.9.img.gz
    IMG_SHA256=08cdf6e9c03c32d3d27085204002d2c881578f4bb6ba41c517e9b2ad05e787df
    IMG_BYTES=801112064        # gunzipped
    FIRMWARE=(--uefi --no-secure-boot) FW_NAME=UEFI
    CHECKS=(uefi bios) ;;
tinyhat32)
    IMG_NAME=tinyhat-i686-1.0.9.img.gz
    IMG_SHA256=b1cb93c5a5286daf08d9ddcd4d39a08e226290a55b40374fe6ef4661e453f493
    IMG_BYTES=653262848        # gunzipped
    FIRMWARE=() FW_NAME=SeaBIOS
    CHECKS=(bios) ;;
*) die "FLAVOR is tinyhat64 or tinyhat32, not '$flavor'" ;;
esac
img=$(realpath "$2")
[[ -f $img ]] || die "no $img"
[[ ${img##*/} == "$IMG_NAME" ]] || die "IMG is $IMG_NAME, not ${img##*/}"
GUEST_NAME=$flavor
DISK=$GUEST_NAME.qcow2
mkdir -p "$3"
cd "$3"
[[ -e $DISK ]] && die "$3/$DISK already exists; move it away to rebuild"
export PATH=$PATH:$SEC
for t in qemu-system-x86_64 qemu-img gzip mcopy mtype grub-editenv sfdisk python3 ssh ssh-keygen sudo; do
    command -v $t >/dev/null || die "needs $t"
done
[[ ${FIRMWARE[*]} != *--uefi* ]] ||
    for f in /usr/share/OVMF/OVMF_CODE_4M.fd /usr/share/OVMF/OVMF_VARS_4M.fd; do [[ -f $f ]] || die "no $f"; done
sudo -n true 2>/dev/null || die "needs sudo without a password (losetup and mount, for the offline step)"
t_start=$(date +%s)

# --- The image -------------------------------------------------------------------------
echo "Checking $IMG_NAME's SHA-256"
[[ $(sha256sum <"$img" | cut -d' ' -f1) == "$IMG_SHA256" ]] || die "$img's SHA-256 isn't the pinned $IMG_SHA256"
sums=$(dirname "$img")/SHA256SUMS
if [[ -f $sums ]]; then
    grep -q "^$IMG_SHA256 [ *]$IMG_NAME\$" "$sums" || die "$sums doesn't give the pinned SHA-256 for $IMG_NAME"
fi

if [[ -z $port ]]; then
    range=$(python3 -I -B "$here/test2/t2lib/hosts.py" get "$(hostname -s)" slot_range 2>/dev/null) ||
        die "this host isn't in testvm/hosts.json; give --port"
    lo=${range%-*}
    for p in $(seq $((lo + 40)) $((lo + 79))); do
        ss -ltnH "sport = :$p" | grep -q . || { port=$p; break; }
    done
    [[ -n $port ]] || die "no free port in $((lo + 40))-$((lo + 79))"
fi
ss -ltnH "sport = :$port" | grep -q . && die "port $port is taken"

work=$(mktemp -d)
raw=$work/disk.raw
vm_pid="" loop="" mounts=()
cleanup() {
    [[ -n $vm_pid ]] && kill "$vm_pid" 2>/dev/null
    local i
    for ((i = ${#mounts[@]} - 1; i >= 0; i--)); do sudo -n umount "${mounts[i]}" 2>/dev/null || sudo -n umount -l "${mounts[i]}" 2>/dev/null; done
    [[ -n $loop ]] && sudo -n losetup -d "$loop" 2>/dev/null
    rm -rf "$work"
}
trap cleanup EXIT

[[ -e id_ed25519 ]] || ssh-keygen -q -t ed25519 -N '' -C "root@$GUEST_NAME test guest" -f id_ed25519
rm -f build.txt first-boot.txt offline.txt pacman.log boot1-serial.log boot2-serial.log check-*-serial.log
note() { echo "$*"; echo "== $*" >>build.txt; }
note "build of $GUEST_NAME from $IMG_NAME on $(hostname -s), $(date -u +%FT%TZ), SSH port $port, scratch $work"

echo "Unpacking $IMG_NAME"
gzip -dc "$img" | dd of="$raw" bs=1M conv=sparse status=none
[[ $(stat -c %s "$raw") == "$IMG_BYTES" ]] || die "the image is $(stat -c %s "$raw") bytes, not $IMG_BYTES"
truncate -s "$DISK_SIZE" "$raw"
id=$(sfdisk --disk-id "$raw")
[[ $id == "$DISK_ID" ]] || die "the image's MBR id is $id, not $DISK_ID"
parts=$(sfdisk -d "$raw" | grep -c '^/')
[[ $parts == 2 ]] || die "the image has $parts partitions, not 2"
p1_start=$(sfdisk -d "$raw" | awk -F'[=,]' '/^[^ ]*1 :/ { gsub(/ /, "", $2); print $2 }')
[[ $p1_start == 2048 ]] || die "p1 starts at $p1_start, not 2048"
note "image: $(sfdisk -d "$raw" | tr '\n' ';')"

# --- The serial console in grubenv -----------------------------------------------------
esp="$raw@@$((p1_start * 512))"
export MTOOLS_SKIP_CHECK=1
mcopy -n -i "$esp" ::tinyhat/grubenv "$work/grubenv" || die "no tinyhat/grubenv on p1"
grub-editenv "$work/grubenv" set "th_cmdline=console=ttyS0,115200"
[[ $(stat -c %s "$work/grubenv") == 1024 ]] || die "grub-editenv made a grubenv of $(stat -c %s "$work/grubenv") bytes"
mcopy -o -i "$esp" "$work/grubenv" ::tinyhat/grubenv || die "could not write tinyhat/grubenv back"
mtype -i "$esp" ::tinyhat/grubenv | grep -qx 'th_cmdline=console=ttyS0,115200' || die "grubenv doesn't hold th_cmdline"
note "grubenv: $(mtype -i "$esp" ::tinyhat/grubenv | tr -d '#' | tr -s '\n' ' ')"

# part_sha N: the SHA-256 of the raw disk's partition N (sfdisk -d's start and size)
part_sha() {
    local start size
    read -r start size < <(sfdisk -d "$raw" | awk -v p="$1" -F'[=,]' '$1 ~ ("[^0-9]" p " *: *start") { gsub(/ /, ""); print $2, $4 }')
    dd if="$raw" bs=1M iflag=skip_bytes,count_bytes skip=$((start * 512)) count=$((size * 512)) status=none | sha256sum | cut -c1-64
}
p1_sha0=$(part_sha 1) p2_sha0=$(part_sha 2)
note "before boot 1: p1 (grubenv set) sha256 $p1_sha0, p2 sha256 $p2_sha0"

gssh=(ssh -q -i id_ed25519 -p "$port" -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null
    -o ConnectTimeout=5 -o ServerAliveInterval=30 -o ServerAliveCountMax=6)
user=root
g() { timeout "${T:-600}" "${gssh[@]}" "$user@127.0.0.1" "$@" <"${IN:-/dev/null}"; }    # IN: its stdin
q() { local s=$1 sq="'" rep="'\\''"; printf "'%s'" "${s//$sq/$rep}"; }    # one word in single quotes (bash's and fish's)
# r COMMAND: one command line run as root: root's own login (bash), or
# tinyhat's (fish) with doas sh -c (root locked: dropbear may refuse it).
r() { if [[ $user == root ]]; then g "$1"; else g "doas sh -c $(q "$1")"; fi; }
# boot_vm LOG IMAGE [VM-RUN OPTIONS...]: vm-run in the background (vm_pid), with a monitor socket
boot_vm() {
    local log=$1 image=$2; shift 2
    rm -f "$work/monitor"
    SSH_PORT=$port "$here/vm-run" --memory "$MEMORY" --discard --serial-log "$log" "$@" "$image" \
        -- -monitor "unix:$work/monitor,server,nowait" </dev/null >>"$work/vm-run.out" 2>&1 &
    vm_pid=$!
}
monitor() {  # COMMAND: one HMP command on the monitor socket
    python3 -I - "$work/monitor" "$1" <<'EOF'
import socket, sys, time
s = socket.socket(socket.AF_UNIX)
s.connect(sys.argv[1])
time.sleep(0.3)
s.sendall(sys.argv[2].encode() + b"\n")
time.sleep(0.5)
s.close()
EOF
}
type_keys() {  # TEXT: typed on the VGA console's keyboard (sendkey), then Enter
    local c k
    for ((i = 0; i < ${#1}; i++)); do
        c=${1:i:1}
        case $c in " ") k=spc ;; "-") k=minus ;; ".") k=dot ;; "/") k=slash ;; *) k=$c ;; esac
        monitor "sendkey $k"
    done
    monitor "sendkey ret"
}
wait_gone() {  # SECONDS: until QEMU (vm-run) has exited
    local _
    for _ in $(seq "$1"); do kill -0 "$vm_pid" 2>/dev/null || { wait "$vm_pid" 2>/dev/null || true; vm_pid=""; return 0; }; sleep 1; done
    return 1
}
wait_prompt() {  # LOG SECONDS: the serial getty's login prompt in LOG
    local end=$((SECONDS + $2))
    while ((SECONDS < end)); do
        kill -0 "$vm_pid" 2>/dev/null || return 1
        [[ -f $1 ]] && tr -d '\r' <"$1" | grep -aq 'login: *$' && return 0
        sleep 5
    done
    return 1
}
wait_ssh() {  # SECONDS: SSH answers, as root or (root refused) as tinyhat
    local end=$((SECONDS + $1))
    while ((SECONDS < end)); do
        kill -0 "$vm_pid" 2>/dev/null || return 1
        if timeout 20 "${gssh[@]}" root@127.0.0.1 true </dev/null 2>/dev/null; then user=root; return 0; fi
        if [[ -f $2 ]] && tr -d '\r' <"$2" | grep -aq 'login: *$' &&
            timeout 20 "${gssh[@]}" tinyhat@127.0.0.1 true </dev/null 2>/dev/null; then user=tinyhat; return 0; fi
        sleep 5
    done
    return 1
}
stop_vm() {
    T=60 r 'sync; systemctl poweroff' 2>/dev/null || true
    wait_gone 180 || { kill "$vm_pid"; die "the guest did not power off"; }
}
probe() {  # STAGE
    { echo "=== probe: $1 ($user)"; IN=$here/tinyhat/probe.sh T=300 r "bash -s $1" 2>&1; } >"$work/$1.txt" || true
    cat "$work/$1.txt" >>build.txt
}
val() { sed -n "s/^BKO $2=//p" "$work/$1.txt" | head -1; }   # STAGE KEY

# --- Boot 1: THDATA ---------------------------------------------------------------------
echo "Boot 1 ($FW_NAME): Tiny Hat makes THDATA; the console in $PWD/boot1-serial.log"
boot_vm boot1-serial.log "$raw" "${FIRMWARE[@]}"
wait_prompt boot1-serial.log "$FIRST_BOOT_TIMEOUT" || die "boot 1: no login prompt on the serial console after $FIRST_BOOT_TIMEOUT s; see boot1-serial.log"
t_boot1=$(date +%s)
note "boot 1: serial login prompt after $((t_boot1 - t_start)) s"
sleep 20
monitor system_powerdown
if wait_gone 120; then
    note "boot 1: powered off by ACPI (system_powerdown)"
else
    note "boot 1: no power-off by ACPI in 120 s; typing doas poweroff on tty1"
    type_keys "doas poweroff"
    wait_gone 120 || { kill "$vm_pid"; die "boot 1: the guest did not power off"; }
    note "boot 1: powered off by doas poweroff on tty1"
fi
note "boot 1: Tiny Hat's lines: $(tr -d '\r' <boot1-serial.log | grep -a 'Tiny Hat' | tr '\n' ';')"
note "after boot 1: $(sfdisk -d "$raw" | grep '^/' | tr '\n' ';')"

# --- Offline: the key, dropbear, the firewall -----------------------------------------------
loop=$(sudo -n losetup -f --show -P "$raw")
# A loop device made read-only by a BLKROSET (blockdev --setro) stays so through detach and
# attach: Chopin's loop0 and loop1 were (TH9), and XFS then can't replay THDATA's log.  Ours
# is attached read-write (losetup without -r), so the stale flag is cleared.
if [[ $(sudo -n blockdev --getro "$loop") == 1 ]]; then
    sudo -n blockdev --setrw "$loop"
    note "offline: $loop was read-only when attached (an earlier blockdev --setro, not this build's); set read-write"
fi
for _ in $(seq 20); do [[ -b ${loop}p3 ]] && break; sleep 0.5; done
[[ -b ${loop}p3 ]] || die "no p3 after boot 1 (Tiny Hat made no THDATA); see boot1-serial.log"
label=$(sudo -n blkid -p -o value -s LABEL "${loop}p3")
[[ $label == THDATA ]] || die "p3 is labelled '$label', not THDATA"
[[ $(sudo -n blockdev --getro "${loop}p3") == 0 ]] || die "${loop}p3 is read-only"
mkdir -p "$work/boot" "$work/lower" "$work/data" "$work/merged"
sudo -n mount -o ro "${loop}p2" "$work/boot" || die "could not mount p2"
mounts+=("$work/boot")
sudo -n mount -o ro,loop "$work/boot/tinyhat/root.sfs" "$work/lower" || die "could not mount p2's tinyhat/root.sfs"
mounts+=("$work/lower")
sudo -n mount -o noatime "${loop}p3" "$work/data" || die "could not mount THDATA (p3)"
mounts+=("$work/data")
root=root-$(od -An -tu4 -j 8 -N 4 "$work/boot/tinyhat/root.sfs" | tr -d ' ')
D=$work/data
{ echo "=== THDATA after boot 1 (squashfs time names $root)"; sudo -n find "$D" -xdev -printf '%M %u:%g %s %p\n' | sed "s|$D|THDATA|" | sort -k4; } >offline.txt
if sudo -n test -d "$D/$root/upper"; then
    note "offline: THDATA has $root/upper already (the initramfs put boot 1's upper on it)"
else
    note "offline: no $root on THDATA after boot 1 (boot 1's upper was in RAM); making $root/{upper,work} as the initramfs does (0755)"
    sudo -n install -d -m 755 "$D/$root/upper" "$D/$root/work"
fi
# THDATA's own: tinyhat's key, the firewall's open port (tinyhat-firewall's format: PORT/PROTO lines).
own=$(sudo -n stat -c %u:%g "$D/home/tinyhat") || die "no home/tinyhat on THDATA"
sudo -n install -d -m 700 -o "${own%:*}" -g "${own#*:}" "$D/home/tinyhat/.ssh"
sudo -n install -m 600 -o "${own%:*}" -g "${own#*:}" id_ed25519.pub "$D/home/tinyhat/.ssh/authorized_keys"
sudo -n install -d -m 755 "$D/state"
sudo -n grep -qx 22/tcp "$D/state/firewall-ports" 2>/dev/null || echo 22/tcp | sudo -n tee -a "$D/state/firewall-ports" >/dev/null
# The upper's, through the overlay the initramfs mounts (lower: the squashfs), so copy-up makes the directories.
M=$work/merged
sudo -n mount -t overlay overlay -o "lowerdir=$work/lower,upperdir=$D/$root/upper,workdir=$D/$root/work" "$M" ||
    die "could not mount the overlay of root.sfs and THDATA's $root"
mounts+=("$M")
sudo -n install -d -m 700 "$M/root/.ssh"
sudo -n install -m 600 id_ed25519.pub "$M/root/.ssh/authorized_keys"
sudo -n ln -sfn /usr/lib/systemd/system/dropbear.service "$M/etc/systemd/system/multi-user.target.wants/dropbear.service"
sudo -n install -d -m 755 "$M/etc/systemd/system/dropbear.service.d"
printf '%s\n' '# BackOtter test guest (testvm/make-tinyhat.sh): dropbear without -w, so root logs in with its key' \
    '[Service]' 'ExecStart=' 'ExecStart=/usr/bin/dropbear -F -P /run/dropbear.pid -R' |
    sudo -n tee "$M/etc/systemd/system/dropbear.service.d/tinyhat.conf" >/dev/null
sudo -n umount "$M"; unset 'mounts[-1]'
{ echo; echo "=== THDATA after the offline step"; sudo -n find "$D" -xdev -printf '%M %u:%g %s %p\n' | sed "s|$D|THDATA|" | sort -k4
  echo; echo "=== the upper's xattrs"; sudo -n getfattr -R -h -d -m - -e hex "$D/$root/upper" 2>&1 | sed "s|$D|THDATA|"; } >>offline.txt
for ((i = ${#mounts[@]} - 1; i >= 0; i--)); do sudo -n umount "${mounts[i]}"; done
mounts=()
sudo -n losetup -d "$loop"; loop=""
note "offline: key for tinyhat and root, dropbear enabled without -w, 22/tcp open (offline.txt)"

# --- Boot 2: the package and the marks ---------------------------------------------------
echo "Boot 2 ($FW_NAME); the console in $PWD/boot2-serial.log"
boot_vm boot2-serial.log "$raw" "${FIRMWARE[@]}"
wait_ssh "$BOOT_TIMEOUT" boot2-serial.log || die "boot 2: no SSH after $BOOT_TIMEOUT s; see boot2-serial.log"
note "boot 2: SSH answers as $user$([[ $user == root ]] || echo ' (dropbear refused root: doas from here on)')"
probe boot2
[[ $(val boot2 version_id) == "$VERSION_ID" ]] || die "boot 2: VERSION_ID is $(val boot2 version_id), not $VERSION_ID"
[[ $(val boot2 persistroot) == "$root" ]] || die "boot 2: /run/tinyhat/persistroot is '$(val boot2 persistroot)', not $root"
T=1800 r "pacman -Sy --noconfirm 2>&1; echo BKO-SY-EXIT \$?; pacman -S --noconfirm --needed $PACKAGE 2>&1; echo BKO-S-EXIT \$?" >pacman.log 2>&1 || true
if ! grep -q '^BKO-S-EXIT 0$' pacman.log; then
    note "pacman -S $PACKAGE failed; pacman-key --init and --populate, then again"
    T=1800 r "pacman-key --init 2>&1; pacman-key --populate 2>&1; pacman -Sy --noconfirm 2>&1; echo BKO-SY-EXIT \$?; pacman -S --noconfirm --needed $PACKAGE 2>&1; echo BKO-S-EXIT \$?" >>pacman.log 2>&1 || true
fi
grep -q '^BKO-S-EXIT 0$' pacman.log || { tail -n 20 pacman.log >&2; die "pacman -S $PACKAGE failed; see pacman.log"; }
note "pacman: $(T=60 r "pacman -Q $PACKAGE")"
stamp=$(date -u +%FT%TZ)
T=120 r "rm '$WHITEOUT' && rm -r '$OPAQUE' && mkdir -m 755 '$OPAQUE' && echo 'bko opaque $stamp' >'$OPAQUE/bko-opaque' &&
    echo '$GUEST_NAME $stamp' >/etc/bko-mark && echo 'bko home $stamp' >/home/tinyhat/bko-home &&
    chown tinyhat:tinyhat /home/tinyhat/bko-home && sync" || die "could not make the marks"
note "marks: whiteout $WHITEOUT, opaque $OPAQUE, /home/tinyhat/bko-home, /etc/bko-mark ($stamp)"
probe marked
T=120 r "fstrim -av" >>build.txt 2>&1 || true
stop_vm
note "boot 2: powered off"

p1_sha2=$(part_sha 1) p2_sha2=$(part_sha 2)
note "after boot 2: p1 sha256 $p1_sha2 ($([[ $p1_sha2 == "$p1_sha0" ]] && echo unchanged || echo changed: save_env of th_mode by GRUB, and the system mounts p1 rw at /media/vda1)), p2 sha256 $p2_sha2 ($([[ $p2_sha2 == "$p2_sha0" ]] && echo unchanged || echo CHANGED))"
mcopy -n -i "$esp" ::tinyhat/grubenv "$work/grubenv2" && note "grubenv after boot 2: $(tr -d '#' <"$work/grubenv2" | tr -s '\n' ' ')"

# --- The guest's disk; the check boots --------------------------------------------------
qemu-img convert -q -f raw -O qcow2 "$raw" "$DISK"
rm -f "$raw"
t_build=$(date +%s)
check() {  # NAME LABEL [VM-RUN OPTIONS...]
    local n=$1 what=$2; shift 2
    boot_vm "check-$n-serial.log" "$PWD/$DISK" --ram "$@"
    wait_ssh "$BOOT_TIMEOUT" "check-$n-serial.log" || die "check boot ($what): no SSH; see check-$n-serial.log"
    sleep 60    # the timers and services a test boot would meet (timesync, journal)
    probe "check-$n"
    cat "$work/check-$n.txt" >>first-boot.txt
    [[ $(val "check-$n" firmware) == "$n" ]] || die "check boot ($what): booted $(val "check-$n" firmware)"
    [[ $(val "check-$n" mark) == "$GUEST_NAME $stamp" ]] || die "check boot ($what): /etc/bko-mark is '$(val "check-$n" mark)'"
    [[ $(val "check-$n" home_mark) == "bko home $stamp" && $(val "check-$n" home_mark_owner) == tinyhat:tinyhat ]] ||
        die "check boot ($what): /home/tinyhat/bko-home is wrong"
    [[ $(val "check-$n" whiteout_gone) == yes ]] || die "check boot ($what): $WHITEOUT is back"
    [[ $(val "check-$n" opaque_dir) == bko-opaque ]] || die "check boot ($what): $OPAQUE holds '$(val "check-$n" opaque_dir)'"
    [[ $(val "check-$n" package) == "$PACKAGE "* ]] || die "check boot ($what): $PACKAGE isn't installed"
    [[ $(val "check-$n" roots) == "$root" ]] || die "check boot ($what): THDATA's roots are '$(val "check-$n" roots)', not $root alone"
    [[ $(val "check-$n" persistroot) == "$root" ]] || die "check boot ($what): persistroot is '$(val "check-$n" persistroot)'"
    stop_vm
    note "check boot ($what): SSH as $user, the marks, the whiteout, the opaque directory, $PACKAGE, $root alone"
}
for c in "${CHECKS[@]}"; do
    case $c in
    uefi) check uefi "UEFI, OVMF" --uefi --no-secure-boot ;;
    bios) check bios "SeaBIOS" ;;
    esac
done
qemu-img snapshot -c fresh-install "$DISK"
echo "${FIRMWARE[*]}${FIRMWARE[*]:+ }--memory $MEMORY" >vm-run-options
t_end=$(date +%s)
{ echo "=== build: $((t_end - t_start)) s (to the end of boot 2 $((t_build - t_start)) s, check boots $((t_end - t_build)) s)"
  echo "=== $DISK: $(du -h "$DISK" | cut -f1) on disk, $(qemu-img info --output=json "$DISK" | python3 -c 'import json, sys; print(json.load(sys.stdin)["virtual-size"])') bytes virtual"; } | tee -a build.txt >>first-boot.txt
echo "BACKOTTER-INSTALL-OK $GUEST_NAME"
echo "Done: $PWD/$DISK ($(du -h "$DISK" | cut -f1) on disk), snapshot \"fresh-install\""
