#!/usr/bin/env bash
# Rehearse xubuntu-bootstrap.sh end to end in QEMU: the rescue stick installs
# Xubuntu 26.04.1 onto a blank NVMe disk the way Xubuntu's installer
# (ubuntu-desktop-bootstrap: subiquity and curtin) does "Erase disk" with
# "Use LVM and encryption", from the ISO on a fake mybig512, then that disk
# boots shim by the NVRAM entry grub-multi-install made, its passphrase typed
# on the keyboard; then BackShot1's bs1-adopt, whose family S (bs1-luks:
# dracut with its systemd module, the drive's key as crypttab's key file)
# makes it unlock from that drive.  On a KVM host with a route to the Ubuntu
# archive (the installer's apt, unattended-upgrades, openssh-server), through
# QEMU's user network:
#
#   xubuntu-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO xubuntu-26.04.1-desktop-amd64.iso (its sha256 is checked by
# xubuntu-bootstrap.sh).  Everything is written in WORK_DIR: the stick's copy
# (with a fresh key added by stick/add-ssh-key.sh), a 40 GiB NVMe disk
# (serial BKOXUBTEST), a fake mybig512 (USB, GPT, one 12 GiB XFS partition
# labelled mybig512, as the Thinkpad's), OVMF's variables, keys, console
# logs.  The drive is staged over SSH as mybig512 is: the ISO and the script
# in backshot1/xubuntu/, the keys in backshot1/keys/ with a fresh
# disk-passphrase (24 lower-case letters and digits, which QEMU's sendkey
# names as themselves; no final newline, as BackShot1 keeps it).  The
# firmware is OVMF's Secure Boot build with an empty store, so Secure Boot is
# off but supported, as on the Thinkpad.  8 GiB of RAM, as the Thinkpad has
# (so a 4 GiB /swap.img).  Four boots:
#
#   rescue   the stick, the blank disk and the drive: xubuntu-bootstrap.sh;
#            then the teardown: nothing of the disk or /run/bko-xubuntu
#            still mounted, in any process's mount namespace, no
#            dm_crypt-0 nor ubuntu-vg left open, no loop device left on the
#            ISO or its squashfs layers, an NVRAM entry for
#            \EFI\ubuntu\shimx64.efi, and the drive unmounts
#   xubuntu  the disk and the drive, from NVRAM, the passphrase typed blind
#            (omarchy/type-luks-passphrase.py: systemd-cryptsetup in
#            dracut's initramfs asks behind Plymouth's splash) until root's
#            SSH answers with the fixed host key (cloud-init's first boot
#            kept it); then the boot finished with no failed unit, the
#            firmware booted \EFI\ubuntu\shimx64.efi, and the installer's
#            layout: / ext4 on /dev/mapper/ubuntu--vg-ubuntu--lv, the VG's
#            only PV dm_crypt-0 on nvme0n1p3 (LUKS2), the LV the whole VG
#            (sizing ALL), /boot ext4 on p2, the ESP vfat on p1 at /boot/efi,
#            no partition names nor labels, /swap.img the swap (4 GiB);
#            curtin's fstab (dm-uuid-LVM- and by-uuid specs, its comments,
#            the swap line), crypttab "dm_crypt-0 UUID=<UUID> none luks", the
#            running initrd dracut's (systemd, crypttab's dm_crypt-0, lvm);
#            GRUB_CMDLINE_LINUX_DEFAULT="quiet splash"; EFI/ubuntu's shim and
#            GRUB; no installer or live package, cdrom.sources gone,
#            ubuntu.sources kept; the kernels as curtin's purge leaves them
#            (the newest running; when that isn't the image's 7.0.0-30, its
#            signed image purged and linux-image-unsigned-7.0.0-30-generic
#            installed in its place, with its modules, zfs modules, vmlinuz
#            and initrd); cloud-init ran once and is disabled (the
#            locale en_US.UTF-8, the time zone Europe/Paris); the user tester
#            (the installer's groups); the machine-id, keyboard, netplan
#            files; sshd and avahi enabled; the os-prober drop-in gone.  Then
#            BackShot1's scripts staged on the drive as `backshot1 stage`
#            does (bs1.conf: xubtest, BKOXUBTEST, mybig512); bs1-adopt (sshd
#            -T lets root in by key; the record family S, dracut,
#            dm_crypt-0:<UUID>:S, the key on mybig512's XFS; crypttab's line
#            the installer's with the drive's key spec as its key and
#            keyfile-timeout=30s after luks, the installer's file kept for
#            --luks-off; the dracut drop-in 90-backshot1.conf with xfs; the
#            remade initrd's crypttab has the key spec); bs1-adopt again
#            (nothing changed or remade); the passphrase in neither log
#   xubuntu-drive    the disk and the drive, nothing typed: it answers, and
#                    bs1-verify --unlock says UNLOCK=drive
#   xubuntu-nodrive  the disk alone: the passphrase typed after
#                    keyfile-timeout's 30 s, bs1-verify --unlock (from a copy
#                    in /run) says it was typed; the passphrase in no file of
#                    /etc, /root, /var/log or /boot
#
# The drive and nodrive boots check again that the boot finished with no
# failed unit, / on the LV over dm_crypt-0, and the firmware booted
# \EFI\ubuntu\shimx64.efi.  Keys typed after the volume opened land in
# LightDM's password field (a failed login for tester, logged without the
# text).
#
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR instead: a
# cool disk, as cmp-run.sh's "!" does, where a small host's RAM disk can't
# hold the install.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it
# isn't ../../stick's.
#
# Prints PASS and exits 0 if all of that held.  Not run yet (2026-12-11).

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: xubuntu-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-2979}                  # a default no other bootstrap rehearsal uses (2026-12-11)
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOXUBTEST HOST=xubtest
TDEV=nvme0n1 SIZE=40G           # the target disk
MAPNAME=dm_crypt-0              # curtin's mapping of the root volume
LVMAP=/dev/mapper/ubuntu--vg-ubuntu--lv
IMAGE_KREL=7.0.0-30-generic     # the image's kernel (minimal.squashfs), the live one too (casper/vmlinuz)
BIG=mybig512                   # bs1.conf's BACKUP_LABEL, as the Thinkpad's (thinkpad.conf)
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/xubuntu
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "xubuntu-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi"
# The record's fields as the rehearsal prints them (REC_FIELDS, run on the
# guest after sourcing /etc/backshot1/luks-unlock), and what bs1-adopt must
# have written for UUID (want_record): family S, dracut, the key on the
# drive's XFS.
REC_FIELDS='echo "family=$family generator=$generator volumes=$volumes label=$label path=$path fstype=$fstype"'
want_record() { echo "family=S generator=dracut volumes=$MAPNAME:$1:S label=$BIG path=/backshot1/keys/disk-passphrase fstype=xfs"; }
# want_crypttab UUID: crypttab's line after bs1-adopt: the installer's
# "dm_crypt-0 UUID=UUID none luks" with the drive's key spec in the key
# field and keyfile-timeout after its luks, tab-separated as bs1-luks's
# lk_tab_edit writes it.
want_crypttab() { printf '%s\tUUID=%s\t/backshot1/keys/disk-passphrase:LABEL=%s\tluks,keyfile-timeout=30s\n' "$MAPNAME" "$1" "$BIG"; }

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C xubuntu-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@xubuntu-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'xubuntu-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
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
      -o HostKeyAlias=xubuntu-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=xubuntu-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).  --foreground: ssh may
# read a terminal on stdin.
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
vm() {      # vm NAME [rescue|drive]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "nvme,drive=internal,serial=$SERIAL")
    local big=(-drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512")
    # Secure Boot's firmware with an empty store (off, but supported, as on
    # the Thinkpad).
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    case ${2:-} in
    rescue) d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1" "${big[@]}") ;;
    drive) d+=("${big[@]}") ;;
    esac
    # The monitor, for the keyboard (type-luks-passphrase.py), and QMP, for
    # screendumps.
    rm -f "$W/monitor-$1.sock" "$W/qmp-$1.sock"
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none \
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
vm_off() {      # vm_off USER CMD: CMD powers it off; then waits, and kills only this QEMU
    ON_TIMEOUT=60 on "$1" "$2" >/dev/null 2>&1 || true
    for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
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
# shots NAME SECONDS...: one after each (in the background).  Xubuntu's
# kernel ("quiet splash") and Plymouth say nothing on the serial port.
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
# root_on_lv: / is the LV, whose VG's only PV is dm_crypt-0 (on the guest).
ROOT_ON_LV="test \"\$(findmnt -no SOURCE /)\" = $LVMAP && test \"\$(pvs --noheadings -o pv_name,vg_name | awk '{ print \$1, \$2 }')\" = '/dev/mapper/$MAPNAME ubuntu-vg'"
trap 'typer_stop; vm_kill' EXIT

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
# The drive staged as mybig512 is (backshot1/README.md; docs/design/xubuntu.md,
# "Real run"): the script and the ISO in backshot1/xubuntu/, the keys in
# backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/xubuntu-bootstrap.sh" "$P/xubuntu-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/xubuntu-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  xubuntu-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^copy took|^swap file:|^language packs:' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "xubuntu-bootstrap.sh ran to the end" grep -qx BKO-XUBUNTU-INSTALL-OK "$W/bootstrap.log"
check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|/dev/mapper/($MAPNAME|ubuntu--vg)'"
check "no $MAPNAME nor ubuntu-vg mapping is left open" on backotter "! ls /dev/mapper | grep -qE '^($MAPNAME|ubuntu--vg-)'"
check "nothing of the bootstrap's /run/bko-xubuntu is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-xubuntu' && ! test -e /run/bko-xubuntu"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-xubuntu /proc/[0-9]*/mountinfo'"
# Only this run's own layers: the stick is itself casper, its root on loops
# of casper/ubuntu-server-minimal{,.backotter}.squashfs, which must not match.
check "no loop device is left on the ISO or its squashfs layers" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-xubuntu|/minimal(\\.standard)?(\\.live)?\\.squashfs\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "grub-multi-install made an NVRAM entry for \\EFI\\ubuntu\\shimx64.efi" grep -qi 'EFI.ubuntu.shimx64.efi' "$W/efibootmgr-rescue.txt"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/systemd/sleep.conf.d/* /root/.ssh/authorized_keys 2>&1'
LUKS_FILES='sha256sum /etc/crypttab /etc/dracut.conf.d/* /boot/initrd.img-* /etc/backshot1/luks-unlock /etc/backshot1/orig/* 2>&1'
uuid=
# adopt NAME: BackShot1 staged on the drive, as `backshot1 stage` does on
# mybig512 (the keys are there already, from the rescue boot), then
# bs1-adopt twice.  Sets uuid, the root volume's LUKS UUID.
adopt() {
    local n=$1 names=() rc x f0=${#fails[@]}
    uuid=$(on root "cryptsetup luksUUID /dev/${TDEV}p3" || true)
    check "the drive mounts on the installed system" on root "$MOUNT_BIG && mkdir -p $BS1/bin $BS1/runs"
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
    check "bs1-adopt passes" test "$rc" = 0
    on root 'sshd -T | grep -i "^permitrootlogin"' >"$W/$n-sshd.txt" 2>&1 || true
    check "sshd -T: permitrootlogin prohibit-password/without-password (root by key only)" grep -qxE 'permitrootlogin (prohibit-password|without-password)' "$W/$n-sshd.txt"
    on root ". /etc/backshot1/luks-unlock && $REC_FIELDS" >"$W/luks-record.txt" 2>&1 || true
    cat "$W/luks-record.txt"
    check "the record: $(want_record "$uuid")" grep -qxF "$(want_record "$uuid")" "$W/luks-record.txt"
    on root 'cat /etc/crypttab' >"$W/crypttab.adopted" 2>&1 || true
    check "crypttab: $MAPNAME's line, its only one, the installer's with the drive's key and keyfile-timeout=30s" \
        sh -c 'test "$(grep -cv "^#" "$1")" = 1 && grep -qxF "$2" "$1"' sh "$W/crypttab.adopted" "$(want_crypttab "$uuid")"
    check "the installer's crypttab (dm_crypt-0 UUID=<UUID> none luks) kept for --luks-off" \
        on root "test \"\$(cat /etc/backshot1/orig/%etc%crypttab)\" = '$MAPNAME UUID=$uuid none luks'"
    check "dracut's drop-in 90-backshot1.conf adds the drive's file system (xfs)" \
        on root "grep -qE '^filesystems\\+=\" xfs \"' /etc/dracut.conf.d/90-backshot1.conf"
    on root 'lsinitrd -f etc/crypttab "/boot/initrd.img-$(uname -r)"' >"$W/initrd-crypttab.txt" 2>&1 || true
    check "the remade initrd's crypttab gives $MAPNAME the drive's key" \
        grep -qE "^${MAPNAME}[[:space:]]+(UUID=|/dev/disk/by-uuid/)${uuid}[[:space:]]+/backshot1/keys/disk-passphrase:LABEL=${BIG}[[:space:]]+(.*,)?keyfile-timeout=30s(,|\$)" "$W/initrd-crypttab.txt"
    on root 'lsinitrd "/boot/initrd.img-$(uname -r)"' >"$W/initrd-list.txt" 2>&1 || true
    check "the remade initrd has xfs" grep -qE '/xfs\.ko(\.[a-z]+)?$' "$W/initrd-list.txt"
    on root "$ADOPT_FILES; $LUKS_FILES" >"$W/adopt-files.txt" || true
    set +e
    on root "sh $BS1/bs1-adopt" >"$W/adopt-2.log" 2>&1
    rc=$?
    set -e
    on root "$ADOPT_FILES; $LUKS_FILES" >"$W/adopt-files-2.txt" || true
    check "a second bs1-adopt changes nothing and remakes nothing" \
        sh -c "test $rc = 0 && grep -q \"unchanged; the initramfs isn't remade\" '$W/adopt-2.log' && cmp -s '$W/adopt-files.txt' '$W/adopt-files-2.txt'"
    check "the passphrase is in neither adopt log" sh -c "! grep -qaF -f '$PASS' '$W/adopt.log' '$W/adopt-2.log'"
}

# booted NAME: a later boot's checks (facts in WORK_DIR/NAME-facts.txt).
booted() {
    local n=$1 cur
    ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/$n-state.txt" 2>&1 || true
    on root 'systemctl --failed --no-legend --plain' >"$W/$n-failed.txt" 2>&1 || true
    on root 'efibootmgr -v | grep -Ev "^ +(dp|data):"; findmnt -R /; cat /etc/crypttab /proc/cmdline' >"$W/$n-facts.txt" 2>&1 || true
    check "the boot finished: $(cat "$W/$n-state.txt")" grep -qxE 'running|degraded' "$W/$n-state.txt"
    check "no unit failed: $(tr '\n' ' ' <"$W/$n-failed.txt")" test ! -s "$W/$n-failed.txt"
    check "/ is the LV ubuntu-lv over $MAPNAME" on root "$ROOT_ON_LV"
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, \\EFI\\ubuntu\\shimx64.efi" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qi 'EFI.ubuntu.shimx64.efi'"
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    echo "== xubuntu: the disk and $BIG, from NVRAM, the passphrase typed"
    vm xubuntu drive
    typer xubuntu 30 45 60 80 100 130 160 200 240
    shots xubuntu 30 60 120 240
    if wait_ssh root 600; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        ON_TIMEOUT=400 on root 'cloud-init status --wait >/dev/null 2>&1; systemctl is-system-running --wait' >"$W/state.txt" 2>&1 || true
        on root 'systemctl --failed --no-legend --plain' >"$W/failed.txt" 2>&1 || true
        on root 'cat /usr/lib/os-release; hostname; efibootmgr -v | grep -Ev "^ +(dp|data):"; systemctl is-enabled ssh.service avahi-daemon.service;
                 findmnt -R /; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE; pvs; vgs; lvs; swapon --show; cat /etc/fstab /etc/crypttab; ls -la /boot;
                 find /boot/efi -type f | sort; ls -la /etc/default/grub.d /etc/dracut.conf.d /etc/cloud/cloud.cfg.d; grep -E "^GRUB_" /etc/default/grub;
                 grep -E "^\s*(menuentry|submenu) " /boot/grub/grub.cfg; cat /proc/cmdline; mokutil --sb-state; id tester; cloud-init status --long;
                 localectl; timedatectl; ls /etc/apt/sources.list.d;
                 dpkg-query -W -f "\${db:Status-Abbrev} \${Package} \${Version}\n" "linux-image-*" "linux-modules-*" "linux-main-modules-*"' >"$W/xubuntu-facts.txt" 2>&1 || true
        check "the boot finished: $(cat "$W/state.txt")" grep -qxE 'running|degraded' "$W/state.txt"
        check "no unit failed: $(tr '\n' ' ' <"$W/failed.txt")" test ! -s "$W/failed.txt"
        check "os-release says Ubuntu 26.04" sh -c "grep -qx 'ID=ubuntu' '$W/xubuntu-facts.txt' && grep -qx 'VERSION_ID=\"26.04\"' '$W/xubuntu-facts.txt'"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "sshd and avahi are enabled; cloud-init told to keep the host keys (ssh_deletekeys: false)" \
            on root 'systemctl is-enabled -q ssh.service && systemctl is-enabled -q avahi-daemon.service && grep -qx "ssh_deletekeys: false" /etc/cloud/cloud.cfg.d/90-backshot1.cfg'
        check "/ is ext4 on the LV ubuntu-lv, the VG's only PV $MAPNAME, on ${TDEV}p3 (LUKS2)" \
            on root "$ROOT_ON_LV"' && test "$(findmnt -no FSTYPE /)" = ext4 &&
                     dev=$(cryptsetup status '"$MAPNAME"' | sed -n "s/^ *device: *//p"); test "$dev" = /dev/'"${TDEV}"'p3 &&
                     test "$(cryptsetup luksDump "$dev" | sed -n "s/^Version:\s*//p")" = 2'
        check "the LV is the whole VG (sizing ALL); no partition names, no file system labels" \
            on root 'test "$(vgs --noheadings -o vg_free --units b ubuntu-vg | tr -d " ")" = 0B &&
                     test -z "$(lsblk -nro PARTLABEL /dev/'"$TDEV"' | tr -d "\n")" && test -z "$(lsblk -nro LABEL /dev/'"$TDEV"' | tr -d "\n")"'
        check "the partitions: p1 the ESP, 1075 MiB at 1 MiB, vfat at /boot/efi; p2 2048 MiB ext4 at /boot" \
            on root 'test "$(findmnt -no SOURCE /boot/efi)" = /dev/'"$TDEV"'p1 && test "$(findmnt -no FSTYPE /boot/efi)" = vfat &&
                     test "$(findmnt -no SOURCE /boot)" = /dev/'"$TDEV"'p2 && test "$(findmnt -no FSTYPE /boot)" = ext4 &&
                     test "$(cat /sys/class/block/'"$TDEV"'p1/start) $(cat /sys/class/block/'"$TDEV"'p1/size)" = "2048 2201600" &&
                     test "$(cat /sys/class/block/'"$TDEV"'p2/size)" = 4194304 &&
                     test "$(lsblk -no PARTTYPE /dev/'"$TDEV"'p1)" = c12a7328-f81f-11d2-ba4b-00a0c93ec93b'
        check "curtin's fstab: dm-uuid-LVM- for /, by-uuid for /boot and the ESP, its comments, the swap line" \
            on root 'grep -qE "^/dev/disk/by-id/dm-uuid-LVM-[A-Za-z0-9]+ / ext4 defaults 0 1$" /etc/fstab &&
                     grep -qE "^/dev/disk/by-uuid/[0-9a-f-]+ /boot ext4 defaults 0 1$" /etc/fstab &&
                     grep -qE "^/dev/disk/by-uuid/[0-9A-F-]+ /boot/efi vfat defaults 0 1$" /etc/fstab &&
                     grep -qx "# / was on /dev/ubuntu-vg/ubuntu-lv during curtin installation" /etc/fstab &&
                     grep -qxP "/swap.img\tnone\tswap\tsw\t0\t0" /etc/fstab'
        check "/swap.img is the swap, 4 GiB, mode 600" \
            on root 'test "$(swapon --show=NAME,TYPE --noheadings --raw)" = "/swap.img file" &&
                     test "$(stat -c %s /swap.img)" = 4294967296 && test "$(stat -c %a /swap.img)" = 600'
        check "crypttab: dm_crypt-0 UUID=<UUID> none luks, its only line" \
            on root 'test "$(cat /etc/crypttab)" = "'"$MAPNAME"' UUID=$(cryptsetup luksUUID /dev/'"$TDEV"'p3) none luks"'
        check "the running initrd is dracut's, host-only: systemd, lvm, crypttab's $MAPNAME" \
            on root 'i=/boot/initrd.img-$(uname -r); m=$(lsinitrd -m $i); echo "$m" | grep -qx systemd && echo "$m" | grep -qx lvm &&
                     lsinitrd -f etc/crypttab $i | grep -q "^'"$MAPNAME"'[[:space:]]"'
        check "GRUB: GRUB_CMDLINE_LINUX_DEFAULT=\"quiet splash\", no GRUB_ENABLE_CRYPTODISK" \
            on root 'grep -qx "GRUB_CMDLINE_LINUX_DEFAULT=\"quiet splash\"" /etc/default/grub && ! grep -q ENABLE_CRYPTODISK /etc/default/grub'
        check "the ESP: EFI/ubuntu's shim, GRUB and grub.cfg" \
            on root 'e=/boot/efi/EFI; for f in ubuntu/shimx64.efi ubuntu/grubx64.efi ubuntu/grub.cfg; do test -s $e/$f || exit 1; done'
        check "the packages curtin adds; no live or installer package; no cdrom.sources; ubuntu.sources kept; update-initramfs not diverted" \
            on root 'test "$(dpkg-query -W -f "\${db:Status-Status}\n" cryptsetup lvm2 efibootmgr grub-efi-amd64 grub-efi-amd64-signed shim-signed linux-generic | sort -u)" = installed &&
                     ! dpkg-query -W -f "\${db:Status-Status} \${Package}\n" casper initramfs-tools cryptsetup-initramfs ubiquity 2>/dev/null | grep -q "^installed " &&
                     test ! -e /etc/apt/sources.list.d/cdrom.sources && test -s /etc/apt/sources.list.d/ubuntu.sources &&
                     test -z "$(dpkg-divert --list /usr/sbin/update-initramfs)" && ! mountpoint -q /cdrom'
        # curtin's ensure_one_kernel purges the image's kernel when linux-generic
        # brings a newer one, and apt installs linux-image-unsigned-<old> for
        # linux-main-modules-zfs-<old>'s "linux-image-<old> |
        # linux-image-unsigned-<old>": the old kernel stays, unsigned.
        check "the kernels as curtin's purge leaves them: the newest runs; unless it is $IMAGE_KREL, linux-image-$IMAGE_KREL purged and linux-image-unsigned-$IMAGE_KREL, its modules and zfs modules installed, its vmlinuz and initrd in /boot" \
            on root 'k='"$IMAGE_KREL"'; r=$(uname -r); st() { dpkg-query -W -f "\${db:Status-Status}" "$1" 2>/dev/null; }
                     test "$(st linux-image-$r)" = installed && test "$(ls -v /boot/vmlinuz-* | tail -n 1)" = /boot/vmlinuz-$r || exit 1
                     if [ "$r" = "$k" ]; then test "$(st linux-image-unsigned-$k)" != installed; exit; fi
                     s=$(st linux-image-$k); test "$s" != installed && test "$s" != config-files || exit 1
                     for p in linux-image-unsigned-$k linux-modules-$k linux-main-modules-zfs-$k; do test "$(st $p)" = installed || exit 1; done
                     test -s /boot/vmlinuz-$k && test -s /boot/initrd.img-$k'
        # The marker file makes cloud-init status say "disabled" (status.py's
        # get_bootstatus), never "done": that it ran once, with no error, is
        # boot-finished and result.json.
        check "cloud-init ran once (boot-finished, no error) and is disabled; apt sources guarded; locale en_US.UTF-8, time zone Europe/Paris" \
            on root 'cloud-init status | grep -qx "status: disabled" && test -s /etc/cloud/cloud-init.disabled &&
                     test -e /var/lib/cloud/instance/boot-finished &&
                     python3 -c "import json, sys; sys.exit(1 if json.load(open(\"/run/cloud-init/result.json\"))[\"v1\"][\"errors\"] else 0)" &&
                     grep -qx "  preserve_sources_list: true" /etc/cloud/cloud.cfg.d/curtin-preserve-sources.cfg &&
                     grep -qx "LANG=en_US.UTF-8" /etc/default/locale && test "$(readlink -f /etc/localtime)" = /usr/share/zoneinfo/Europe/Paris'
        check "the installer's files: machine-id 444, keyboard us, netplan 600, cloud-init's 99-installer.cfg 600, hosts" \
            on root 'test "$(stat -c %a /etc/machine-id)" = 444 && grep -qx "XKBLAYOUT=\"us\"" /etc/default/keyboard &&
                     test "$(stat -c %a /etc/netplan/00-installer-config.yaml)" = 600 && test "$(stat -c %a /etc/cloud/cloud.cfg.d/99-installer.cfg)" = 600 &&
                     grep -qx "127.0.1.1 '"$HOST"'" /etc/hosts && test -x /etc/cloud/clean.d/99-installer'
        check "the build's os-prober drop-in and policy-rc.d are gone" on root 'test ! -e /etc/default/grub.d/zz-bko-build-no-os-prober.cfg && test ! -e /usr/sbin/policy-rc.d'
        check "the user tester (adm, sudo, lpadmin, plugdev), its password in /root/tester-password (600)" \
            on root 'g=$(id -nG tester | tr " " "\n"); for x in adm sudo lpadmin plugdev; do echo "$g" | grep -qx $x || exit 1; done;
                     test "$(stat -c %a /root/tester-password)" = 600'
        check "the passphrase is in no file of /etc, /root or /boot" no_leak /etc /root /boot
        cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'")
        check "the firmware booted Boot$cur, \\EFI\\ubuntu\\shimx64.efi" sh -c "grep -E '^Boot$cur' '$W/xubuntu-facts.txt' | grep -qi 'EFI.ubuntu.shimx64.efi'"
        echo "== xubuntu: BackShot1's bs1-adopt, twice"
        adopt xubuntu
        on root "umount $B" || true
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        echo "  FAIL  the installed disk never answered on SSH (console-xubuntu.log, typer-xubuntu.log, screen-xubuntu-*.png)"
        fails+=(xubuntu-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)); then
    echo "== xubuntu-drive: the disk and $BIG, nothing typed"
    t0=$SECONDS
    vm xubuntu-drive drive
    shots xubuntu-drive 20 35 50 80 120
    if wait_ssh root 300; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, nothing typed"
        booted xubuntu-drive
        on root "$MOUNT_BIG && bash $BS1/bs1-verify --unlock" >"$W/unlock-drive.txt" 2>&1 || true
        cat "$W/unlock-drive.txt"
        check "bs1-verify --unlock: UNLOCK=drive, $MAPNAME drive" sh -c "grep -qx UNLOCK=drive '$W/unlock-drive.txt' && grep -qx '  $MAPNAME drive' '$W/unlock-drive.txt'"
        on root "umount $B" || true
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the disk never answered on SSH with $BIG and nothing typed (screen-xubuntu-drive-*.png)"
        fails+=(xubuntu-drive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)); then
    echo "== xubuntu-nodrive: the disk alone, the passphrase typed after keyfile-timeout's 30 s"
    t0=$SECONDS
    vm xubuntu-nodrive
    typer xubuntu-nodrive 60 75 90 110 140 170 210 250
    shots xubuntu-nodrive 20 45 70 100
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed"
        booted xubuntu-nodrive
        on root 'mkdir -p -m 700 /run/bs1-check' || true
        timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/ || true
        on root 'bash /run/bs1-check/bs1-verify --unlock' >"$W/unlock-nodrive.txt" 2>&1 || true
        cat "$W/unlock-nodrive.txt"
        check "bs1-verify --unlock: typed, not the drive (UNLOCK=attended, $MAPNAME typed)" \
            sh -c "grep -qx UNLOCK=attended '$W/unlock-nodrive.txt' && grep -qx '  $MAPNAME typed' '$W/unlock-nodrive.txt'"
        check "the passphrase is in no file of /etc, /root, /var/log or /boot" no_leak /etc /root /var/log /boot
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        echo "  FAIL  the disk alone never answered on SSH with the passphrase typed (screen-xubuntu-nodrive-*.png, typer-xubuntu-nodrive.log)"
        fails+=(xubuntu-nodrive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
