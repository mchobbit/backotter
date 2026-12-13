#!/usr/bin/env bash
# Rehearse alma-bootstrap.sh end to end in QEMU: the rescue system, booted
# from a fake mybig512 (the rescue image's partitions 1-3 and an XFS
# partition 4 labelled mybig512 at 16 GiB, as the Thinkpad's drive is since
# 2026-12-06, so its disk reads as ISO 9660 as a whole), kexecs AlmaLinux
# 10.3's Anaconda with the kickstart, which installs onto a blank NVMe disk
# from the DVD ISO on that drive; the disk then boots from NVRAM, its
# passphrase typed; then bs1-qemu.py runs BackShot1 on it (adopt, family S,
# the drive's key, backup, restore, verify).  On a KVM host, as an ordinary
# user (no network needed past QEMU's user network: the DVD has it all):
#
#   alma-bootstrap-qemu.sh TEST_IMG ISO TOOLS_DIR WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO AlmaLinux-10.3-x86_64-dvd.iso (/bkoscratch/rebuild-inputs/
# alma10/; its sha256 is checked by alma-bootstrap.sh); TOOLS_DIR bko-holt
# and rustic-bko, for bs1-qemu.py.  WORK_DIR gets the keys (a fresh
# disk-passphrase: 24 lower-case letters and digits, which QEMU's sendkey
# names as themselves, no final newline), OVMF's variables, console and
# installer logs, screendumps.  DISK_DIR=DIR (default WORK_DIR) gets the big
# files: the NVMe disk (80 GiB sparse, serial BKOALMATEST: past the 50 GiB
# Anaconda's automatic partitioning wants before it makes /home), the fake
# mybig512 (32 GiB sparse, serial BKOMYBIG512; ~12 GiB written: the ISO) and
# bs1-qemu.py's WORK_DIR (bs1/).  The firmware is OVMF's Secure Boot build
# with an empty store, so Secure Boot is off but supported, as on the
# Thinkpad.  8 GiB of RAM, as the Thinkpad has.  Three boots, then
# bs1-qemu.py:
#
#   rescue  the fake mybig512 (booted) and the blank disk: the drive mounted
#           and staged over SSH as mybig512 is (the script and the ISO in
#           backshot1/alma/, the keys in backshot1/keys/); a wrong serial
#           and the drive's own serial refused; ALMA_NO_EXEC=1 (loads the
#           installer's kernel and unloads it: BKO-ALMA-KEXEC-DRY, the disk
#           still blank); then the real run (BKO-ALMA-KEXEC), and the
#           installer, watched through Anaconda's virtio log port
#           (anaconda-rescue.log), until it reboots (QEMU -no-reboot: QEMU
#           exits).  The real run has ALMA_INSTALLER_SSHD=1 (the
#           installer's sshd, reachable only through QEMU's forward on
#           127.0.0.1; never on the Thinkpad): on a timeout, the installer's
#           /tmp logs over it (root, the client key) into installer-*.txt.
#   alma    the disk and the drive, from NVRAM, the passphrase typed on
#           the keyboard (Plymouth) until root's SSH answers with the fixed
#           host key; then: the boot finished with no failed unit (but
#           mcelog.service on an AuthenticAMD CPU: EL's mcelog refuses AMD
#           family 0x17 and later, and -cpu host passes the host's CPU);
#           AlmaLinux 10.3; the host name; SELinux enforcing and no AVC,
#           USER_AVC or SELINUX_ERR this boot; Anaconda's layout (p1 vfat
#           600 MiB /boot/efi, p2 xfs 2 GiB /boot, p3 LUKS2 holding VG
#           almalinux_HOST (autopart's name: the product, then the host
#           name) with root, home and swap, xfs / and /home, the swap in
#           use); crypttab's one line luks-<UUID> UUID=<UUID> none ...; BLS
#           entries and rd.luks.uuid=luks-<UUID>, rd.lvm.lv=VG/root,
#           rd.lvm.lv=VG/swap and resume=UUID=<the swap's> on the command
#           line; dracut's systemd, crypt and lvm modules in
#           the running initramfs; the ESP's EFI/almalinux shim, GRUB and
#           grub.cfg and EFI/BOOT/BOOTX64.EFI; the firmware booted
#           \EFI\almalinux\shimx64.efi; graphical.target and gdm; sshd,
#           avahi-daemon and firewalld (ssh and mdns) running; tester in
#           wheel, /root/tester-password 600; no /root/original-ks.cfg; the
#           passphrase in no file of /etc, /root, /boot or /var/log; the
#           drive's install-*/RESULT BKO-ALMA-INSTALL-OK, the %post's
#           BKO-ALMA-POST-OK in its logs, the passphrase not in them.
#   bs1     bs1-qemu.py --luks-typed --luks-monitor on the installed disk
#           (GUEST_DIR bs1-guest/: the disk, the client key, this NVRAM,
#           console-passphrase, vm-run-options --uefi --no-secure-boot);
#           its own checks must pass, and its adopt must say family S.
#
# TARGET_BUS=virtio puts the internal disk on virtio-blk (serial BKOALMATEST
# still, /dev/vda: partitions vda1 to vda3) instead of NVMe; the install is
# the same.
#
# GUEST_OUT=DIR (TARGET_BUS virtio, its default then; TOOLS_DIR unused, "-"
# will do) builds HoltTest1's guest instead: DIR is
# ~/backotter-work/vms/alma on the one host that has it (the user's OS-branch
# exception, 2026-12-12: not in the vm-store, docs/design/alma.md "HoltTest
# guest").  On virtio because EL's dracut is host-only: an NVMe install's
# images have no virtio_blk, and ht1.sh's boots are virtio.  The firmware is
# vm-run --uefi --no-secure-boot's (OVMF_CODE_4M.fd on a plain q35, no SMM),
# so Anaconda's NVRAM entry is made in the variable store that ht1.sh boots
# the guest on.  The boots: rescue as above; alma without the drive, with the
# guest's 4 GiB (vm-run-options' --memory: GNOME, and kdump's reservation),
# the passphrase typed, with the rehearsal's checks but the drive's (its
# install-*/RESULT; the %post's --erroronfail stops the install without
# BKO-ALMA-POST-OK anyway); no bs1-qemu.py (BackShot1 changes the system,
# and HoltTest restores the installer's).  Then the store read back (the
# "AlmaLinux" entry for \EFI\almalinux\shimx64.efi, ht1.sh's GV_ENTRY) and
# a clean power-off, and DIR gets, as ht1.sh reads a guest's folder (DIR's
# name is the guest's):
#   NAME.qcow2       the installed disk, after that one boot
#   uefi-vars.fd     OVMF's variables, with "AlmaLinux" (EFI/BOOT/BOOTX64.EFI,
#                    shim's fallback, is on the ESP too)
#   vm-run-options   --uefi --no-secure-boot --memory 4096
#   id_ed25519{,.pub}  root's login key (the kickstart's authorized_keys)
#   luks-passphrase  the volume's passphrase, as typed (no final newline)
# DIR must not exist; it is made as DIR.part and renamed at the end.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: alma-bootstrap-qemu.sh TEST_IMG ISO TOOLS_DIR WORK_DIR [PORT]}
ISO=${2:?}
TOOLS=${3:?}
W=${4:?}
PORT=${5:-2993}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOALMATEST HOST=almatest
VG=almalinux_$HOST              # autopart's VG: blivet's suggest_container_name, product_hostname
SIZE=80G                        # the target disk
BIG=mybig512 BIG_SERIAL=BKOMYBIG512 BIG_GIB=16
INSTALL_TIMEOUT=${INSTALL_TIMEOUT:-5400}
B=/mnt/bs1-backup               # where the rescue has the drive, as backshot1's $DRIVE
P=$B/backshot1/alma
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "alma-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
GUEST_OUT=${GUEST_OUT:-}
TARGET_BUS=${TARGET_BUS:-$([[ -n $GUEST_OUT ]] && echo virtio || echo nvme)}
GUEST_MEM=4096                  # the guest's memory under vm-run (vm-run-options' --memory), in MiB
# target_dev BUS: "TDEV PP" for the internal disk on BUS: its name, and its
# partitions' prefix (PP1 the ESP, PP3 the LUKS volume), as the rescue, the
# installer and the installed system all name it (the drive is USB).
target_dev() {
    case $1 in
    nvme) echo "nvme0n1 /dev/nvme0n1p" ;;
    virtio) echo "vda /dev/vda" ;;
    *) return 1 ;;
    esac
}
# guest_out_ok DIR: DIR can be made a guest's folder: a plain guest name,
# and neither DIR nor DIR.part there yet.
guest_out_ok() {
    [[ $(basename "$1") =~ ^[a-z0-9][a-z0-9._-]*$ ]] || { echo "GUEST_OUT $1: its name isn't a plain guest name" >&2; return 1; }
    [[ ! -e $1 && ! -L $1 ]] || { echo "GUEST_OUT $1 exists already: move it away first" >&2; return 1; }
    [[ ! -e $1.part && ! -L $1.part ]] || { echo "GUEST_OUT: $1.part is left from an earlier run: remove it first" >&2; return 1; }
}
# guest_dir DISK VARS KEYS PASS DIR: ht1.sh's guest folder DIR (NAME, DIR's
# name): NAME.qcow2 from DISK, uefi-vars.fd from VARS, vm-run-options, root's
# key KEYS/id_ed25519{,.pub}, luks-passphrase from PASS; made in DIR.part,
# then renamed.
guest_dir() {
    local disk=$1 vars=$2 keys=$3 pass=$4 out=$5 tmp name
    name=$(basename "$out") tmp=$out.part
    guest_out_ok "$out" || return 1
    mkdir -p "$(dirname "$out")" && mkdir -m 755 "$tmp" || return 1
    qemu-img convert -O qcow2 "$disk" "$tmp/$name.qcow2" &&
        install -m 644 "$vars" "$tmp/uefi-vars.fd" &&
        echo "--uefi --no-secure-boot --memory $GUEST_MEM" >"$tmp/vm-run-options" &&
        install -m 600 "$keys/id_ed25519" "$tmp/id_ed25519" &&
        install -m 644 "$keys/id_ed25519.pub" "$tmp/id_ed25519.pub" &&
        install -m 600 "$pass" "$tmp/luks-passphrase" &&
        mv "$tmp" "$out"
}
tdev=$(target_dev "$TARGET_BUS") || die "TARGET_BUS=$TARGET_BUS: nvme or virtio"
read -r TDEV PP <<<"$tdev"
LUKSP=${PP}3                    # the LUKS2 volume, autopart's third partition
if [[ -n $GUEST_OUT ]]; then
    [[ $TARGET_BUS == virtio ]] || die "GUEST_OUT needs TARGET_BUS=virtio: EL's dracut is host-only, so an NVMe install boots on NVMe only"
    [[ $GUEST_OUT == /* ]] || GUEST_OUT=$PWD/$GUEST_OUT
    guest_out_ok "$GUEST_OUT" || exit 1
fi

mkdir -p "$W"
W=$(cd "$W" && pwd)
D=${DISK_DIR:-$W}
mkdir -p "$D"
D=$(cd "$D" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
# (bs1-qemu.py's; the guest's build runs no BackShot1.)
[[ -n $GUEST_OUT || ( -x $TOOLS/bko-holt && -x $TOOLS/rustic-bko ) ]] || die "no $TOOLS/bko-holt or $TOOLS/rustic-bko"
for t in qemu-system-x86_64 qemu-img sgdisk mkfs.xfs ssh-keygen openssl python3; do command -v $t >/dev/null || die "no $t"; done
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C alma-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@alma-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'alma-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
PASS=$K/disk-passphrase
(umask 077; openssl rand -base64 64 | tr -dc 'a-z0-9' | head -c 24 >"$PASS")
[[ $(wc -c <"$PASS") -eq 24 ]] || die "a short passphrase came out of openssl; run again"

# The fake mybig512: the rescue image (its key added) at the start, then, as
# docs/design/rescue-disk.md R4 made the real one, GPT's backup header moved
# to the end, partition 4 from 16 GiB (bko-backups) and new GUIDs in one
# sgdisk call, the image's hybrid MBR put back, and an XFS labelled mybig512
# in partition 4 (made apart and copied in: mkfs.xfs has no offset).
BIGRAW=$D/$BIG.raw
rm -f "$BIGRAW" "$D/$BIG.part" "$W/sector0"
cp --sparse=always "$IMG" "$BIGRAW"
"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}" --host-key "$K/ssh_host_ed25519_key" "$BIGRAW" "$K/id_ed25519.pub" >/dev/null
(( $(stat -c %s "$BIGRAW") < BIG_GIB * 1073741824 )) || die "$IMG is bigger than $BIG_GIB GiB"
truncate -s $((BIG_GIB * 2))G "$BIGRAW"
dd if="$BIGRAW" of="$W/sector0" bs=512 count=1 status=none
sgdisk -e -a 2048 -n 4:$((BIG_GIB * 2097152)):0 -t 4:8300 -c 4:bko-backups -G "$BIGRAW" >/dev/null
dd if="$W/sector0" of="$BIGRAW" bs=512 count=1 conv=notrunc status=none
truncate -s $((BIG_GIB * 1024 - 1))M "$D/$BIG.part"
mkfs.xfs -q -L "$BIG" "$D/$BIG.part"
dd if="$D/$BIG.part" of="$BIGRAW" bs=1M seek=$((BIG_GIB * 1024)) conv=notrunc,sparse status=none
rm -f "$D/$BIG.part"
INTERNAL=$D/internal.qcow2
rm -f "$INTERNAL"
qemu-img create -q -f qcow2 "$INTERNAL" "$SIZE"
cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=alma-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
# The installer's sshd has a host key of its own, made at its boot.
IOPTS=(-o BatchMode=yes -o ConnectTimeout=10 -i "$K/id_ed25519" -o IdentitiesOnly=yes
       -o UserKnownHostsFile=/dev/null -o StrictHostKeyChecking=no -o LogLevel=ERROR -p "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the rescue at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
vm() {      # vm NAME [rescue|drive]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL")
    case $TARGET_BUS in
    nvme) d+=(-device "nvme,drive=internal,serial=$SERIAL") ;;
    virtio) d+=(-device "virtio-blk-pci,drive=internal,serial=$SERIAL") ;;
    esac
    local big=(-drive "if=none,id=big,format=raw,file=$BIGRAW" -device "usb-storage,bus=usb.0,drive=big,serial=$BIG_SERIAL")
    local more=() mem=8192
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    # The guest's: vm-run --uefi --no-secure-boot's firmware, whose store
    # uefi-vars.fd is (OVMF_CODE_4M.fd: no SMM, so no secure flash), and,
    # but for the rescue's (the installer's) boot, the guest's memory.
    if [[ -n $GUEST_OUT ]]; then
        fw=(-machine q35 -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd")
        [[ ${2:-} == rescue ]] || mem=$GUEST_MEM
    fi
    case ${2:-} in
    # The rescue boots from the drive; the installer's log port; its reboot
    # at the end ends QEMU.
    rescue) d+=(-drive "if=none,id=big,format=raw,file=$BIGRAW" -device "usb-storage,bus=usb.0,drive=big,serial=$BIG_SERIAL,bootindex=1")
            more=(-no-reboot -device virtio-serial-pci -chardev "file,id=alog,path=$W/anaconda-$1.log"
                  -device "virtserialport,chardev=alog,name=org.fedoraproject.anaconda.log.0") ;;
    drive) d+=("${big[@]}") ;;
    esac
    rm -f "$W/monitor-$1.sock" "$W/qmp-$1.sock"
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m "$mem" -display none \
        -monitor "unix:$W/monitor-$1.sock,server,nowait" -qmp "unix:$W/qmp-$1.sock,server,nowait" \
        "${fw[@]}" -drive "if=pflash,format=raw,unit=1,file=$W/vars.fd" \
        -device qemu-xhci,id=usb -device virtio-rng-pci "${d[@]}" "${more[@]}" \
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
off_clean=0
vm_off() {      # vm_off USER CMD: CMD powers it off; then waits, and kills only this QEMU (off_clean=1: it went by itself)
    ON_TIMEOUT=60 on "$1" "$2" >/dev/null 2>&1 || true
    off_clean=0
    for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || { off_clean=1; break; }; sleep 1; done
    vm_kill
}
# vm_kill: this QEMU surely gone (TERM, then KILL) and reaped, its
# screendumps stopped; only then is qemu_pid cleared.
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
# typer NAME DELAY...: the passphrase and Enter typed after each DELAY s
# (Plymouth asks on the screen); typer_stop ends it.
typer_pid=
typer() {
    python3 "$HERE/../omarchy/type-luks-passphrase.py" "$W/monitor-$1.sock" "$PASS" "${@:2}" >"$W/typer-$1.log" 2>&1 &
    typer_pid=$!
}
typer_stop() { [[ -z $typer_pid ]] || kill "$typer_pid" 2>/dev/null || true; typer_pid=; }
# shot NAME TAG: the screen as WORK_DIR/screen-NAME-TAG.png, through QMP.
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
shots() {       # shots NAME SECONDS...: one screendump after each, in the background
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
# no_leak DIR...: the passphrase (on ssh's stdin, never a command line) in
# no file under the installed system's DIRs.
no_leak() {
    local out
    out=$(on root "grep -rlaF -f /dev/stdin $* 2>/dev/null" <"$PASS" || true)
    [[ -z $out ]] || echo "        in: $out"
    [[ -z $out ]]
}
trap 'typer_stop; vm_kill' EXIT

echo "== rescue: the fake $BIG (booted) and a blank $SERIAL ($TARGET_BUS, $TDEV)"
vm rescue rescue
wait_ssh backotter 400 || die "the rescue never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue system"
check "the drive's disk reads as ISO 9660 as a whole (as mybig512 does)" \
    on backotter "test \"\$(sudo -n blkid -p -s TYPE -o value \$(lsblk -dnrpo NAME,SERIAL | awk '\$2 == \"$BIG_SERIAL\" { print \$1 }'))\" = iso9660"
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG's partition 4 on the rescue"
t0=$SECONDS
put "$HERE/alma-bootstrap.sh" "$P/alma-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
RUN="cd / && bash $P/alma-bootstrap.sh"
# Each env assignment goes right before bash: `ALMA_NO_EXEC=1 $RUN` would bind
# it to the cd alone, and the "dry" run would kexec the installer.
DRY_RUN="cd / && ALMA_NO_EXEC=1 bash $P/alma-bootstrap.sh"
# The installer's sshd: this rehearsal's opt-in (slirp: 127.0.0.1 only).
SSHD_RUN="cd / && ALMA_INSTALLER_SSHD=1 bash $P/alma-bootstrap.sh"
ARGS="$P/$(basename "$ISO") $KD $HOST"
set +e
out=$(on backotter "sudo -n bash -c '$RUN NOSUCHSERIAL $ARGS'" 2>&1)
check "a serial no disk has is refused: $(tail -n 1 <<<"$out")" grep -q 'not exactly one disk has serial NOSUCHSERIAL' <<<"$out"
out=$(on backotter "sudo -n bash -c '$RUN $BIG_SERIAL $ARGS'" 2>&1)
check "the drive's own serial is refused: $(tail -n 1 <<<"$out")" grep -q 'is a USB disk' <<<"$out"
ON_TIMEOUT=1800 on backotter "sudo -n bash -c '$DRY_RUN $SERIAL $ARGS'" >"$W/bootstrap-dry.log" 2>&1
rc=$?
set -e
echo "  ALMA_NO_EXEC=1: exit $rc (bootstrap-dry.log)"
check "ALMA_NO_EXEC=1 loads the installer and unloads it" grep -qx BKO-ALMA-KEXEC-DRY "$W/bootstrap-dry.log"
check "the disk is still blank after it, nothing loaded, /run/bko-alma gone" \
    on backotter "d=\$(lsblk -dnrpo NAME,SERIAL | awk '\$2 == \"$SERIAL\" { print \$1 }'); test -n \"\$d\" &&
                  test \"\$(lsblk -nro TYPE \$d | grep -c part)\" = 0 && ! test -e /run/bko-alma && test \"\$(cat /sys/kernel/kexec_loaded)\" = 0"
((${#fails[@]} == 0)) || { echo "FAILED: ${fails[*]}"; exit 1; }

t0=$SECONDS
set +e
ON_TIMEOUT=1800 on backotter "sudo -n bash -c '$SSHD_RUN $SERIAL $ARGS'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  alma-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
tail -n 4 "$W/bootstrap.log"
check "alma-bootstrap.sh hands over to the installer" grep -qx BKO-ALMA-KEXEC "$W/bootstrap.log"
echo "  the installer: waiting up to $INSTALL_TIMEOUT s for it to finish and reboot (anaconda-rescue.log)"
shots rescue 120 600 1200
t0=$SECONDS next=$((SECONDS + 300)) done=no
while ((SECONDS - t0 < INSTALL_TIMEOUT)); do
    if ! kill -0 "$qemu_pid" 2>/dev/null; then done=yes; break; fi
    if ((SECONDS >= next)); then
        echo "    $((SECONDS - t0)) s: $(grep -aE 'INFO (anaconda|program)' "$W/anaconda-rescue.log" 2>/dev/null | tail -n 1 | cut -c 1-150)"
        next=$((SECONDS + 300))
    fi
    sleep 10
done
if [[ $done == no ]]; then
    echo "  the installer hasn't finished: its logs over its sshd (installer-*.txt)"
    for f in anaconda program storage packaging; do
        timeout 60 ssh "${IOPTS[@]}" root@127.0.0.1 "tail -n 200 /tmp/$f.log" >"$W/installer-$f.txt" 2>&1 || true
    done
    shot rescue timeout
    vm_kill
fi
qemu_pid=
check "the installer finished and rebooted within $INSTALL_TIMEOUT s (took $((SECONDS - t0)) s)" test "$done" = yes
check "the passphrase is in none of the rescue's and the installer's logs" \
    sh -c "! grep -qaF -f '$PASS' '$W/bootstrap-dry.log' '$W/bootstrap.log' '$W/console-rescue.log' '$W/anaconda-rescue.log'"
check "no traceback in the installer's log" sh -c "! grep -qa 'Traceback' '$W/anaconda-rescue.log'"

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    if [[ -n $GUEST_OUT ]]; then
        echo "== alma: the disk alone (HoltTest's guest), from NVRAM, the passphrase typed"
        vm alma
    else
        echo "== alma: the disk and $BIG, from NVRAM, the passphrase typed"
        vm alma drive
    fi
    typer alma 30 45 60 80 100 130 160 200 240
    shots alma 20 40 70
    if wait_ssh root 600; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/state.txt" 2>&1 || true
        on root 'systemctl --failed --no-legend --plain' >"$W/failed.txt" 2>&1 || true
        on root 'cat /etc/os-release; hostname; efibootmgr -v | grep -Ev "^ +(dp|data):"; getenforce; findmnt -R /;
                 lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE,MOUNTPOINTS; swapon --show; lvs; cat /etc/fstab /etc/crypttab;
                 ls -la /boot /boot/loader/entries; cat /boot/loader/entries/*.conf; find /boot/efi -type f | sort; cat /proc/cmdline;
                 systemctl get-default; firewall-cmd --list-all; id tester; ls -la /root;
                 grep -m 1 "^vendor_id" /proc/cpuinfo; journalctl -b -u mcelog.service --no-pager | tail -n 5' >"$W/alma-facts.txt" 2>&1 || true
        on root 'ausearch -m AVC,USER_AVC,SELINUX_ERR -ts boot 2>&1' >"$W/alma-avc.txt" || true
        check "the boot finished: $(cat "$W/state.txt")" grep -qxE 'running|degraded' "$W/state.txt"
        # EL's mcelog refuses AMD family 0x17 and later (it points to
        # edac_mce_amd) and its unit fails at every boot; -cpu host passes
        # the host's CPU, so on an AuthenticAMD host that one unit is
        # excused, and only it.
        vendor=$(on root "sed -n 's/^vendor_id[[:space:]]*:[[:space:]]*//p' /proc/cpuinfo | head -n 1" 2>/dev/null || true)
        failed=$W/failed.txt excused=
        if [[ $vendor == AuthenticAMD ]] && grep -q '^mcelog\.service ' "$W/failed.txt"; then
            grep -v '^mcelog\.service ' "$W/failed.txt" >"$W/failed-unexcused.txt" || true
            failed=$W/failed-unexcused.txt
            excused=" (mcelog.service excused: the CPU is AuthenticAMD, which EL's mcelog refuses)"
        fi
        check "no unit failed: $(tr '\n' ' ' <"$failed")$excused" test ! -s "$failed"
        check "os-release says AlmaLinux 10.3" sh -c "grep -qxE 'ID=\"?almalinux\"?' '$W/alma-facts.txt' && grep -qxE 'VERSION_ID=\"?10.3\"?' '$W/alma-facts.txt'"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "SELinux is enforcing" test "$(on root getenforce)" = Enforcing
        check "no AVC, USER_AVC or SELINUX_ERR this boot ($(head -c 200 "$W/alma-avc.txt" | tr '\n' ' '))" grep -q '<no matches>' "$W/alma-avc.txt"
        check "Anaconda's layout: p1 vfat 600 MiB /boot/efi, p2 xfs 2 GiB /boot, p3 LUKS2" \
            on root "p=$PP; "'test "$(lsblk -bdno SIZE,FSTYPE ${p}1 | tr -s " ")" = "629145600 vfat" &&
                     test "$(lsblk -bdno SIZE,FSTYPE ${p}2 | tr -s " ")" = "2147483648 xfs" &&
                     test "$(lsblk -dno FSTYPE ${p}3)" = crypto_LUKS && test "$(cryptsetup luksDump ${p}3 | sed -n "s/^Version:\s*//p")" = 2 &&
                     test "$(findmnt -no SOURCE /boot/efi)" = ${p}1 && test "$(findmnt -no SOURCE /boot)" = ${p}2'
        check "VG $VG on /dev/mapper/luks-<UUID>: xfs root at /, xfs home at /home, swap in use" \
            on root "v=$VG; "'u=$(cryptsetup luksUUID '"$LUKSP"'); test "$(pvs --noheadings -o pv_name,vg_name | tr -s " " | sed "s/^ //; s/ $//")" = "/dev/mapper/luks-$u $v" &&
                     test "$(lvs --noheadings -o lv_name "$v" | tr -d " " | sort | paste -sd " ")" = "home root swap" &&
                     test "$(findmnt -no FSTYPE /)" = xfs && test "$(readlink -f "$(findmnt -no SOURCE /)")" = "$(readlink -f "/dev/$v/root")" &&
                     test "$(findmnt -no FSTYPE /home)" = xfs && test "$(readlink -f "$(findmnt -no SOURCE /home)")" = "$(readlink -f "/dev/$v/home")" &&
                     test "$(readlink -f "$(swapon --show=NAME --noheadings | head -n 1)")" = "$(readlink -f "/dev/$v/swap")"'
        check "crypttab: one line, luks-<UUID> UUID=<UUID> none ($(on root 'grep -v "^#" /etc/crypttab' | tr -s ' '))" \
            on root 'u=$(cryptsetup luksUUID '"$LUKSP"'); test "$(grep -cv "^#" /etc/crypttab)" = 1 && grep -qE "^luks-$u UUID=$u none( |\$)" /etc/crypttab'
        check "BLS entries; rd.luks.uuid=luks-<UUID>, rd.lvm.lv=$VG/root and $VG/swap, resume=UUID=<the swap's> on the command line" \
            on root "v=$VG; "'u=$(cryptsetup luksUUID '"$LUKSP"'); s=$(blkid -s UUID -o value "/dev/$v/swap"); test -n "$s" &&
                     ls /boot/loader/entries/*.conf >/dev/null && grep -qw "rd.luks.uuid=luks-$u" /proc/cmdline &&
                     grep -qw "rd.lvm.lv=$v/root" /proc/cmdline && grep -qw "rd.lvm.lv=$v/swap" /proc/cmdline && grep -qw "resume=UUID=$s" /proc/cmdline'
        check "the running initramfs has dracut's systemd, crypt and lvm modules, and crypttab" \
            on root 'i=/boot/initramfs-$(uname -r).img; m=$(lsinitrd -m $i); for x in systemd crypt lvm; do grep -qx $x <<<"$m" || exit 1; done;
                     lsinitrd -f etc/crypttab $i | grep -q "^luks-"'
        check "the ESP: EFI/almalinux's shim, GRUB and grub.cfg, EFI/BOOT/BOOTX64.EFI" \
            on root 'for f in almalinux/shimx64.efi almalinux/grubx64.efi almalinux/grub.cfg BOOT/BOOTX64.EFI; do test -s /boot/efi/EFI/$f || exit 1; done'
        cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
        check "the firmware booted Boot$cur, \\EFI\\almalinux\\shimx64.efi" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/alma-facts.txt' | grep -qi 'EFI.almalinux.shimx64.efi'"
        check "graphical.target, gdm enabled" on root 'test "$(systemctl get-default)" = graphical.target && systemctl is-enabled -q gdm.service'
        check "sshd, avahi-daemon and firewalld running; firewalld lets ssh and mdns in" \
            on root 'systemctl is-active -q sshd.service avahi-daemon.service firewalld.service &&
                     s=" $(firewall-cmd --list-services) "; [[ $s == *" ssh "* && $s == *" mdns "* ]]'
        check "sshd -T: permitrootlogin prohibit-password (root by key only)" \
            on root 'sshd -T | grep -qixE "permitrootlogin (prohibit-password|without-password)"'
        check "tester in wheel, /root/tester-password 600; no /root/original-ks.cfg; /root/anaconda-ks.cfg" \
            on root 'id -nG tester | tr " " "\n" | grep -qx wheel && test "$(stat -c %a /root/tester-password)" = 600 &&
                     test ! -e /root/original-ks.cfg && test -s /root/anaconda-ks.cfg'
        check "the passphrase is in no file of /etc, /root, /boot or /var/log" no_leak /etc /root /boot /var/log
        if [[ -z $GUEST_OUT ]]; then
            on root "mkdir -p $B && mount LABEL=$BIG $B && ls -d $P/install-*" >"$W/drive-install.txt" 2>&1 || true
            idir=$(tail -n 1 "$W/drive-install.txt")
            check "the drive's ${idir#"$B"/}/RESULT: BKO-ALMA-INSTALL-OK; the %post's BKO-ALMA-POST-OK in its logs" \
                on root "test \"\$(cat $idir/RESULT)\" = BKO-ALMA-INSTALL-OK && grep -q BKO-ALMA-POST-OK $idir/ks-script-*.log"
            check "the passphrase isn't in the drive's install logs" no_leak "$idir"
            on root "umount $B" || true
        fi
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        echo "  FAIL  the installed disk never answered on SSH (screen-alma-*.png, typer-alma.log)"
        fails+=(alma-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)) && [[ -n $GUEST_OUT ]]; then
    # HoltTest's guest: the disk as that boot left it (powered off by
    # systemd), and the store it booted from.
    echo "== guest: $GUEST_OUT"
    check "the installed system powered itself off (a clean disk to copy)" test "$off_clean" = 1
    if command -v virt-fw-vars >/dev/null; then
        check "the store has \"AlmaLinux\" for \\EFI\\almalinux\\shimx64.efi on a partition (ht1.sh's GV_ENTRY)" \
            sh -c "virt-fw-vars -i '$W/vars.fd' --print 2>/dev/null | grep -E '^Boot[0-9A-F]{4} ' | grep -F 'title=\"AlmaLinux\"' | grep -qi 'devpath=Partition(.*EFI.almalinux.shimx64.efi'"
    else
        echo "  note  no virt-fw-vars here: the store's entry not read back (the boot above came through it)"
    fi
    ((${#fails[@]})) ||
        check "the guest's folder is made (NAME.qcow2, uefi-vars.fd, vm-run-options, id_ed25519, luks-passphrase)" \
            guest_dir "$INTERNAL" "$W/vars.fd" "$K" "$PASS" "$GUEST_OUT"
fi

if ((${#fails[@]} == 0)) && [[ -z $GUEST_OUT ]]; then
    echo "== bs1: bs1-qemu.py on the installed disk (bs1-qemu.log)"
    G=$W/bs1-guest
    rm -rf "$G"; mkdir -m 700 "$G"
    ln -s "$INTERNAL" "$G/alma10.qcow2"
    cp "$K/id_ed25519" "$G/id_ed25519"
    cp "$W/vars.fd" "$G/uefi-vars.fd"
    cp "$PASS" "$G/console-passphrase"
    echo "--uefi --no-secure-boot" >"$G/vm-run-options"
    rm -rf "$D/bs1"
    set +e
    python3 "$HERE/backshot1/bs1-qemu.py" "$IMG" "$G" "$TOOLS" "$D/bs1" --port $((PORT + 1)) --luks-typed --luks-monitor >"$W/bs1-qemu.log" 2>&1
    rc=$?
    set -e
    grep -E '^(==|  FAIL|  \(LUKS|PASS|FAILED)' "$W/bs1-qemu.log" | tail -n 40
    check "bs1-qemu.py passes (exit $rc; bs1-qemu.log)" test "$rc" = 0
    check "bs1-adopt chose family S (dracut with systemd)" grep -qx '  (LUKS: S)' "$W/bs1-qemu.log"
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
