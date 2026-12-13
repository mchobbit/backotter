#!/usr/bin/env bash
# Rehearse kubuntu-bootstrap.sh end to end in QEMU: the rescue stick installs
# Kubuntu 26.04.1 onto a blank NVMe disk the way Kubuntu's Calamares does
# "Erase disk" with "Encrypt system" and btrfs, from the ISO on a fake
# mybig512, then that disk boots shim by the NVRAM entry grub-install made,
# its passphrase typed on the keyboard; then BackShot1's bs1-adopt, whose
# family D (bs1-luks: initramfs-tools' cryptroot, BackShot1's keyscript)
# makes it unlock from that drive.  On a KVM host with a route to the Ubuntu
# archive (the installer's apt-get update, openssh-server), through QEMU's
# user network:
#
#   kubuntu-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO kubuntu-26.04.1-desktop-amd64.iso (in
# /bkoscratch/rebuild-inputs/kubuntu2604/ on Chopin; its sha256 is checked by
# kubuntu-bootstrap.sh).  Everything is written in WORK_DIR: the stick's copy
# (with a fresh key added by stick/add-ssh-key.sh), a 40 GiB NVMe disk
# (serial BKOKUBTEST), a fake mybig512 (USB, GPT, one 12 GiB XFS partition
# labelled mybig512, as the Thinkpad's), OVMF's variables, keys, console
# logs.  The drive is staged over SSH as mybig512 is: the ISO and the script
# in backshot1/kubuntu/, the keys in backshot1/keys/ with a fresh
# disk-passphrase (24 lower-case letters and digits, which QEMU's sendkey
# names as themselves; no final newline, as BackShot1 keeps it).  The
# firmware is OVMF's Secure Boot build with an empty store, so Secure Boot is
# off but supported, as on the Thinkpad.  8 GiB of RAM, as the Thinkpad has.
# Four boots:
#
#   rescue   the stick, the blank disk and the drive: kubuntu-bootstrap.sh;
#            then the teardown: nothing of the disk or /run/bko-kubuntu
#            still mounted, in any process's mount namespace, no LUKS
#            mapping left open, no loop device left on the ISO or its
#            squashfs, an NVRAM entry for \EFI\ubuntu\shimx64.efi, and the
#            drive unmounts
#   kubuntu  the disk and the drive, from NVRAM, the passphrase typed blind
#            (omarchy/type-luks-passphrase.py: initramfs-tools' cryptroot
#            asks behind Plymouth's splash) until root's SSH answers with the
#            fixed host key; then the boot finished with no failed unit, the
#            firmware booted \EFI\ubuntu\shimx64.efi, and the installer's
#            layout: / btrfs subvol=/@, /home @home, /swap @swap holding the
#            swap file in use, all on /dev/mapper/luks-<UUID> (LUKS2, GPT
#            name kubuntu_2604), /boot ext4 kubuntu_boot, the ESP vfat at
#            /boot/efi, /tmp a tmpfs; the mount module's options for an NVMe
#            (no discard, no compress); crypttab's line with none and no
#            options, no /crypto_keyfile.bin, the encrypt_hook; GRUB's
#            command line with cryptdevice= and no GRUB_ENABLE_CRYPTODISK;
#            EFI/ubuntu's shim and GRUB, EFI/BOOT/BOOTX64.EFI GRUB; no
#            installer package, no /cdrom, automirror's ubuntu.sources; the
#            user tester; sshd and avahi enabled; the os-prober drop-in gone.
#            Then BackShot1's scripts staged on the drive as `backshot1
#            stage` does (bs1.conf: kubtest, BKOKUBTEST, mybig512); bs1-adopt
#            (sshd -T lets root in by key; the record family D,
#            initramfs-tools, luks-<UUID>:<UUID>:D, the key on mybig512's
#            XFS; crypttab's line the installer's with BackShot1's keyscript
#            as its only option, the installer's file kept for --luks-off;
#            the keyscript and the initramfs-tools hook; the remade initrd
#            has the keyscript and the record, and its cryptroot/crypttab
#            names the keyscript); bs1-adopt again (nothing changed or
#            remade); the passphrase in neither log
#   kubuntu-drive    the disk and the drive, nothing typed: it answers, and
#                    bs1-verify --unlock says UNLOCK=drive
#   kubuntu-nodrive  the disk alone: the passphrase typed after the
#                    keyscript's 30 s wait, bs1-verify --unlock (from a copy
#                    in /run) says it was typed; the passphrase in no file of
#                    /etc, /root, /var/log or /boot
#
# The drive and nodrive boots check again that the boot finished with no
# failed unit, / on /dev/mapper/luks-<UUID>, and the firmware booted
# \EFI\ubuntu\shimx64.efi.  Keys typed after the volume opened land in
# SDDM's password field (a failed login for tester, logged without the
# text).
#
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR instead: a
# cool disk, as cmp-run.sh's "!" does, where a small host's RAM disk can't
# hold the install.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it
# isn't ../../stick's (a rebuild's fixed copy of testvm/ has no stick/
# beside it).
#
# KUBUNTU_GUEST=NAME, for testvm/make-kubuntu.sh (a rehearsal never sets
# it), installs the test guest NAME: the rescue boot as above, its checks
# made, with the host name NAME, a 32 GiB virtio disk (vda, the same
# serial: the farm's bus, so the installer's two SSD tests read vda's
# rotational flag) and OVMF without Secure Boot (vm-run --no-secure-boot's
# firmware, on the same variable store); then the kubuntu boot alone (the
# disk only, the passphrase typed), its checks made (the fstab and /tmp
# ones as the modules decide for vda), and, in BackShot1's adopt's place,
# the script KUBUNTU_GUEST_SETUP=FILE run as root on it (bash -s, its
# output in WORK_DIR/guest-setup.log), which makes the later boots ask for
# the passphrase on the serial console.  No drive or nodrive boot.  Prints
# INSTALLED in PASS's place; WORK_DIR/keys (id_ed25519, disk-passphrase),
# WORK_DIR/vars.fd and DISK_DIR/internal.qcow2 are then the guest's.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: kubuntu-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-2991}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOKUBTEST HOST=kubtest
GUEST=${KUBUNTU_GUEST:-}        # a guest's install (above)
TDEV=nvme0n1 SIZE=40G           # the target disk
if [[ -n $GUEST ]]; then
    [[ -n ${KUBUNTU_GUEST_SETUP:-} && -s $KUBUNTU_GUEST_SETUP ]] ||
        { echo "kubuntu-bootstrap-qemu: KUBUNTU_GUEST needs KUBUNTU_GUEST_SETUP, the guest's setup script" >&2; exit 2; }
    HOST=$GUEST TDEV=vda SIZE=32G
fi
BIG=mybig512                   # bs1.conf's BACKUP_LABEL, as the Thinkpad's (thinkpad.conf)
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/kubuntu
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "kubuntu-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi"
# The record's fields as the rehearsal prints them (REC_FIELDS, run on the
# guest after sourcing /etc/backshot1/luks-unlock), and what bs1-adopt must
# have written for UUID (want_record): family D, initramfs-tools, the key on
# the drive's XFS.
REC_FIELDS='echo "family=$family generator=$generator volumes=$volumes label=$label path=$path fstype=$fstype"'
want_record() { echo "family=D generator=initramfs-tools volumes=luks-$1:$1:D label=$BIG path=/backshot1/keys/disk-passphrase fstype=xfs"; }
# want_crypttab UUID: crypttab's line after bs1-adopt: the installer's
# "luks-UUID UUID=UUID none " with BackShot1's keyscript as its only option,
# tab-separated as bs1-luks's lk_tab_edit writes it.
want_crypttab() { printf 'luks-%s\tUUID=%s\tnone\tkeyscript=/usr/local/lib/backshot1/unlock-key\n' "$1" "$1"; }

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -p -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C kubuntu-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@kubuntu-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'kubuntu-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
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
# over SSH (the rescue boot, below).  An earlier version's ext4 drive goes.
rm -rf "$W/drive.d" "$W/drive.raw" "$W/$BIG.raw" "$W/$BIG.part"
truncate -s 12G "$W/$BIG.part"
mkfs.xfs -q -L "$BIG" "$W/$BIG.part"
truncate -s 12290M "$W/$BIG.raw"
sfdisk -q --label gpt "$W/$BIG.raw" <<<"start=2048,size=25165824,type=L"
dd if="$W/$BIG.part" of="$W/$BIG.raw" bs=1M seek=1 conv=notrunc,sparse status=none
rm -f "$W/$BIG.part"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=kubuntu-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=kubuntu-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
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
    # the Thinkpad); a guest's: vm-run --no-secure-boot's.
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    if [[ -n $GUEST ]]; then
        d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "virtio-blk-pci,drive=internal,serial=$SERIAL")
        fw=(-machine q35 -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd")
    fi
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
# shots NAME SECONDS...: one after each (in the background).  Kubuntu's
# kernel and Plymouth say nothing on the serial port.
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
trap 'typer_stop; vm_kill' EXIT

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
# The drive staged as mybig512 is (backshot1/README.md; docs/design/kubuntu.md,
# "Real run"): the script and the ISO in backshot1/kubuntu/, the keys in
# backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/kubuntu-bootstrap.sh" "$P/kubuntu-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/kubuntu-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  kubuntu-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^copy took' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "kubuntu-bootstrap.sh ran to the end" grep -qx BKO-KUBUNTU-INSTALL-OK "$W/bootstrap.log"
check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|/dev/mapper/luks-'"
check "no LUKS mapping is left open" on backotter "! ls /dev/mapper | grep -q '^luks-'"
check "nothing of the bootstrap's /run/bko-kubuntu is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-kubuntu' && ! test -e /run/bko-kubuntu"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-kubuntu /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-kubuntu|filesystem.squashfs\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "grub-install made an NVRAM entry for \\EFI\\ubuntu\\shimx64.efi" grep -qi 'EFI.ubuntu.shimx64.efi' "$W/efibootmgr-rescue.txt"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/systemd/sleep.conf.d/* /root/.ssh/authorized_keys 2>&1'
LUKS_FILES='sha256sum /etc/crypttab /etc/initramfs-tools/hooks/backshot1 /boot/initrd.img-* /etc/backshot1/luks-unlock /etc/backshot1/orig/* /usr/local/lib/backshot1/* 2>&1'
uuid=
# adopt NAME: BackShot1 staged on the drive, as `backshot1 stage` does on
# mybig512 (the keys are there already, from the rescue boot), then
# bs1-adopt twice.  Sets uuid, the root volume's LUKS UUID.
adopt() {
    local n=$1 names=() rc x f0=${#fails[@]}
    uuid=$(on root 'cryptsetup luksUUID /dev/nvme0n1p3' || true)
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
    check "sshd -T: permitrootlogin prohibit-password/without-password (root by key only)" grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/$n-sshd.txt"
    on root ". /etc/backshot1/luks-unlock && $REC_FIELDS" >"$W/luks-record.txt" 2>&1 || true
    cat "$W/luks-record.txt"
    check "the record: $(want_record "$uuid")" grep -qxF "$(want_record "$uuid")" "$W/luks-record.txt"
    on root 'cat /etc/crypttab' >"$W/crypttab.adopted" 2>&1 || true
    check "crypttab: luks-<UUID>'s line, its only one, the installer's with BackShot1's keyscript as its only option" \
        sh -c 'test "$(grep -cv "^#" "$1")" = 1 && grep -qxF "$2" "$1"' sh "$W/crypttab.adopted" "$(want_crypttab "$uuid")"
    check "the installer's crypttab (its comments, luks-<UUID> UUID=<UUID> none and a space) kept for --luks-off" \
        on root "o=/etc/backshot1/orig/%etc%crypttab; grep -v '^#' \$o | grep -qxE 'luks-$uuid +UUID=$uuid +none ' &&
                 test \"\$(grep -c . \$o)\" = \"\$(grep -c . /etc/crypttab)\" && test \"\$(grep '^#' \$o)\" = \"\$(grep '^#' /etc/crypttab)\""
    check "the keyscript is the drive's bs1-unlock-key; the initramfs-tools hook backshot1 adds the drive's modules (xfs)" \
        on root "test -x /usr/local/lib/backshot1/unlock-key && cmp -s /usr/local/lib/backshot1/unlock-key $BS1/bs1-unlock-key &&
                 test -x /etc/initramfs-tools/hooks/backshot1 && grep -q 'manual_add_modules' /etc/initramfs-tools/hooks/backshot1 &&
                 grep -qw xfs /etc/initramfs-tools/hooks/backshot1"
    on root 'lsinitramfs "/boot/initrd.img-$(uname -r)" | sed "s|^\./||"' >"$W/initrd-list.txt" 2>&1 || true
    check "the remade initrd has the keyscript, the record and xfs" \
        sh -c "grep -qx usr/local/lib/backshot1/unlock-key '$W/initrd-list.txt' && grep -qx etc/backshot1/luks-unlock '$W/initrd-list.txt' &&
               grep -qE '/xfs\\.ko(\\.[a-z]+)?\$' '$W/initrd-list.txt'"
    on root 'd=$(mktemp -d /tmp/bko-initrd.XXXXXX) && unmkinitramfs "/boot/initrd.img-$(uname -r)" "$d" &&
             find "$d" -path "*/cryptroot/crypttab" -exec cat {} +; rc=$?; rm -rf "$d"; exit $rc' >"$W/initrd-crypttab.txt" 2>&1 || true
    check "the initrd's cryptroot/crypttab gives luks-<UUID> BackShot1's keyscript" \
        grep -qE "^luks-$uuid[[:space:]].*keyscript=/usr/local/lib/backshot1/unlock-key" "$W/initrd-crypttab.txt"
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
    check "/ is on /dev/mapper/luks-$uuid" on root "findmnt -no SOURCE / | grep -qE '^/dev/mapper/luks-$uuid\\['"
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, \\EFI\\ubuntu\\shimx64.efi" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qi 'EFI.ubuntu.shimx64.efi'"
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    if [[ -n $GUEST ]]; then
        echo "== kubuntu: the guest's disk alone, from NVRAM, the passphrase typed"
        vm kubuntu
    else
        echo "== kubuntu: the disk and $BIG, from NVRAM, the passphrase typed"
        vm kubuntu drive
    fi
    typer kubuntu 30 45 60 80 100 130 160 200 240
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/state.txt" 2>&1 || true
        on root 'systemctl --failed --no-legend --plain' >"$W/failed.txt" 2>&1 || true
        on root 'cat /usr/lib/os-release; hostname; efibootmgr -v | grep -Ev "^ +(dp|data):"; systemctl is-enabled ssh.service avahi-daemon.service;
                 findmnt -R /; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE; swapon --show; cat /etc/fstab /etc/crypttab; ls -la /boot;
                 find /boot/efi -type f | sort; ls -la /etc/default/grub.d; grep -E "^GRUB_" /etc/default/grub; grep -E "^\s*(menuentry|submenu) " /boot/grub/grub.cfg;
                 cat /proc/cmdline; btrfs subvolume list /; mokutil --sb-state; id tester' >"$W/kubuntu-facts.txt" 2>&1 || true
        check "the boot finished: $(cat "$W/state.txt")" grep -qxE 'running|degraded' "$W/state.txt"
        check "no unit failed: $(tr '\n' ' ' <"$W/failed.txt")" test ! -s "$W/failed.txt"
        check "os-release says Ubuntu 26.04" sh -c "grep -qx 'ID=ubuntu' '$W/kubuntu-facts.txt' && grep -qx 'VERSION_ID=\"26.04\"' '$W/kubuntu-facts.txt'"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "sshd and avahi are enabled" on root 'systemctl is-enabled -q ssh.service && systemctl is-enabled -q avahi-daemon.service'
        check "/, /home and /swap are the btrfs subvolumes @, @home and @swap on /dev/mapper/luks-<UUID>" \
            on root 'for m in /:/@ /home:/@home /swap:/@swap; do
                         test "$(findmnt -no FSTYPE ${m%%:*})" = btrfs || exit 1
                         findmnt -no OPTIONS ${m%%:*} | tr , "\n" | grep -qx "subvol=${m#*:}" || exit 1
                         findmnt -no SOURCE ${m%%:*} | grep -qE "^/dev/mapper/luks-[0-9a-f-]{36}\[" || exit 1
                     done'
        check "the LUKS2 volume is GPT kubuntu_2604, the btrfs in it labelled kubuntu_2604" \
            on root 'map=$(findmnt -no SOURCE / | sed "s/\[.*//"); dev=$(cryptsetup status "${map##*/}" | sed -n "s/^ *device: *//p");
                     test -b "$dev" || dev=/dev/$(ls "/sys/block/$(basename "$(readlink -f "$map")")/slaves");
                     test -b "$dev" && test "$(lsblk -dno PARTLABEL "$dev")" = kubuntu_2604 && test "$(cryptsetup luksDump "$dev" | sed -n "s/^Version:\s*//p")" = 2 &&
                     test "$(blkid -s LABEL -o value "$map")" = kubuntu_2604 && test "${map#/dev/mapper/luks-}" = "$(cryptsetup luksUUID "$dev")"'
        if [[ -z $GUEST ]]; then
        check "/boot is ext4 kubuntu_boot (label and GPT name), /boot/efi vfat, /tmp a tmpfs" \
            on root 'b=$(findmnt -no SOURCE /boot); test "$(findmnt -no FSTYPE /boot)" = ext4 &&
                     test "$(lsblk -no LABEL "$b")" = kubuntu_boot && test "$(lsblk -no PARTLABEL "$b")" = kubuntu_boot &&
                     test "$(findmnt -no FSTYPE /boot/efi)" = vfat && test "$(findmnt -no FSTYPE /tmp)" = tmpfs'
        check "fstab has the mount module's options on an NVMe (no discard, no compress=lzo)" \
            on root 'grep -qE "^/dev/mapper/luks-\S+ +/ +btrfs +subvol=/@,defaults,noatime,autodefrag +0 0$" /etc/fstab &&
                     grep -qE "^/dev/mapper/luks-\S+ +/swap +btrfs +subvol=/@swap,defaults +0 0$" /etc/fstab &&
                     grep -qE "^/swap/swapfile +swap +swap +defaults +0 0$" /etc/fstab && ! grep -q discard /etc/fstab'
        else
        # vda: both modules read vda's own flag (no NVMe slip): a hard disk's
        # options and no /tmp line, or an SSD's (discard, compress=lzo; /boot
        # discard) and fstab's /tmp tmpfs line.  /tmp is a tmpfs either way:
        # without the line, Ubuntu 26.04's systemd mounts one (tmp.mount).
        rot=$(on root "cat /sys/block/$TDEV/queue/rotational" || true)
        if [[ $rot == 0 ]]; then gro=defaults,noatime,autodefrag,discard,compress=lzo gbo=discard gtmp=tmpfs
        else gro=defaults,noatime,autodefrag gbo=defaults gtmp=; fi
        check "/boot is ext4 kubuntu_boot (label and GPT name), /boot/efi vfat, /tmp a tmpfs (${gtmp:+fstab's line}${gtmp:-systemd's tmp.mount}; $TDEV rotational $rot)" \
            on root "b=\$(findmnt -no SOURCE /boot); test \"\$(findmnt -no FSTYPE /boot)\" = ext4 &&
                     test \"\$(lsblk -no LABEL \"\$b\")\" = kubuntu_boot && test \"\$(lsblk -no PARTLABEL \"\$b\")\" = kubuntu_boot &&
                     test \"\$(findmnt -no FSTYPE /boot/efi)\" = vfat && test \"\$(findmnt -no FSTYPE /tmp)\" = tmpfs"
        check "fstab has the mount module's options for $TDEV (rotational $rot): btrfs $gro, /boot $gbo" \
            on root "grep -qE '^/dev/mapper/luks-\S+ +/ +btrfs +subvol=/@,$gro +0 0\$' /etc/fstab &&
                     grep -qE '^UUID=\S+ +/boot +ext4 +$gbo +0 2\$' /etc/fstab &&
                     grep -qE '^/dev/mapper/luks-\S+ +/swap +btrfs +subvol=/@swap,defaults +0 0\$' /etc/fstab &&
                     grep -qE '^/swap/swapfile +swap +swap +defaults +0 0\$' /etc/fstab &&
                     test \"\$(grep -c '^tmpfs ' /etc/fstab)\" = $([[ -n $gtmp ]] && echo 1 || echo 0)"
        fi
        check "/swap/swapfile is the swap, 512 MiB, no copy-on-write" \
            on root 'test "$(swapon --show=NAME,TYPE --noheadings --raw)" = "/swap/swapfile file" &&
                     test "$(stat -c %s /swap/swapfile)" = 536870912 && lsattr /swap/swapfile | cut -d" " -f1 | grep -q C'
        check "crypttab: luks-<UUID> UUID=<UUID> none, no options; no /crypto_keyfile.bin; the encrypt_hook" \
            on root 'test "$(grep -cv "^#" /etc/crypttab)" = 1 && grep -v "^#" /etc/crypttab | grep -qE "^luks-([0-9a-f-]{36}) +UUID=\1 +none $" &&
                     test ! -e /crypto_keyfile.bin && test -x /usr/share/initramfs-tools/hooks/encrypt_hook'
        check "GRUB: cryptdevice= on the command line, no GRUB_ENABLE_CRYPTODISK, GRUB_DISTRIBUTOR Kubuntu" \
            on root 'grep -qE "^GRUB_CMDLINE_LINUX_DEFAULT=.quiet cryptdevice=UUID=[0-9a-f-]{36}:luks-[0-9a-f-]{36} root=/dev/mapper/luks-[0-9a-f-]{36} splash.$" /etc/default/grub &&
                     ! grep -q ENABLE_CRYPTODISK /etc/default/grub && grep -qx "GRUB_DISTRIBUTOR=.Kubuntu." /etc/default/grub'
        check "the ESP: EFI/ubuntu's shim, GRUB and grub.cfg; EFI/BOOT/BOOTX64.EFI is GRUB (installEFIFallback)" \
            on root 'e=/boot/efi/EFI; for f in ubuntu/shimx64.efi ubuntu/grubx64.efi ubuntu/grub.cfg; do test -s $e/$f || exit 1; done;
                     f=$(find $e -maxdepth 2 -iname bootx64.efi | head -n 1); test -n "$f" && cmp -s $e/ubuntu/grubx64.efi "$f"'
        check "no installer package, no /cdrom, automirror's ubuntu.sources and no sources.list" \
            on root '! dpkg-query -W -f "\${db:Status-Status} \${Package}\n" calamares calamares-settings-kubuntu kubuntu-installer-prompt cifs-utils 2>/dev/null | grep -q "^installed " &&
                     test ! -e /cdrom && test ! -e /etc/apt/sources.list.d/cdrom.sources && test ! -e /etc/apt/sources.list &&
                     grep -q "Automatically generated by Calamares" /etc/apt/sources.list.d/ubuntu.sources'
        check "the build's os-prober drop-in is gone" on root 'test ! -e /etc/default/grub.d/zz-bko-build-no-os-prober.cfg'
        check "the user tester (sudo, sambashare), its password in /root/tester-password (600)" \
            on root 'id -nG tester | tr " " "\n" | grep -qx sudo && id -nG tester | tr " " "\n" | grep -qx sambashare &&
                     test "$(stat -c %a /root/tester-password)" = 600'
        check "the passphrase is in no file of /etc, /root or /boot" no_leak /etc /root /boot
        cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'")
        check "the firmware booted Boot$cur, \\EFI\\ubuntu\\shimx64.efi" sh -c "grep -E '^Boot$cur' '$W/kubuntu-facts.txt' | grep -qi 'EFI.ubuntu.shimx64.efi'"
        if [[ -n $GUEST ]]; then
            echo "== $GUEST: the guest's setup (guest-setup.log)"
            if ((${#fails[@]} == 0)); then
                set +e
                ON_TIMEOUT=1800 on root 'bash -s' <"$KUBUNTU_GUEST_SETUP" >"$W/guest-setup.log" 2>&1
                rc=$?
                set -e
                check "the guest's setup ran (exit $rc)" test "$rc" = 0
                check "the passphrase is not in guest-setup.log" sh -c "! grep -qaF -f '$PASS' '$W/guest-setup.log'"
            fi
        else
            echo "== kubuntu: BackShot1's bs1-adopt, twice"
            adopt kubuntu
            on root "umount $B" || true
        fi
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        echo "  FAIL  the installed disk never answered on SSH (console-kubuntu.log, typer-kubuntu.log)"
        fails+=(kubuntu-boot)
    fi
    vm_kill
fi
if [[ -n $GUEST ]]; then
    if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
    echo INSTALLED
    exit 0
fi

if ((${#fails[@]} == 0)); then
    echo "== kubuntu-drive: the disk and $BIG, nothing typed"
    t0=$SECONDS
    vm kubuntu-drive drive
    shots kubuntu-drive 20 35 50 80 120
    if wait_ssh root 300; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, nothing typed"
        booted kubuntu-drive
        on root "$MOUNT_BIG && bash $BS1/bs1-verify --unlock" >"$W/unlock-drive.txt" 2>&1 || true
        cat "$W/unlock-drive.txt"
        check "bs1-verify --unlock: UNLOCK=drive, luks-<UUID> drive" sh -c "grep -qx UNLOCK=drive '$W/unlock-drive.txt' && grep -qx '  luks-$uuid drive' '$W/unlock-drive.txt'"
        on root "umount $B" || true
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the disk never answered on SSH with $BIG and nothing typed (screen-kubuntu-drive-*.png)"
        fails+=(kubuntu-drive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)); then
    echo "== kubuntu-nodrive: the disk alone, the passphrase typed after the keyscript's 30 s wait"
    t0=$SECONDS
    vm kubuntu-nodrive
    typer kubuntu-nodrive 60 75 90 110 140 170 210 250
    shots kubuntu-nodrive 20 45 70 100
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed"
        booted kubuntu-nodrive
        on root 'mkdir -p -m 700 /run/bs1-check' || true
        timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/ || true
        on root 'bash /run/bs1-check/bs1-verify --unlock' >"$W/unlock-nodrive.txt" 2>&1 || true
        cat "$W/unlock-nodrive.txt"
        check "bs1-verify --unlock: typed, not the drive (UNLOCK=attended, luks-<UUID> typed)" \
            sh -c "grep -qx UNLOCK=attended '$W/unlock-nodrive.txt' && grep -qx '  luks-$uuid typed' '$W/unlock-nodrive.txt'"
        check "the passphrase is in no file of /etc, /root, /var/log or /boot" no_leak /etc /root /var/log /boot
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        echo "  FAIL  the disk alone never answered on SSH with the passphrase typed (screen-kubuntu-nodrive-*.png, typer-kubuntu-nodrive.log)"
        fails+=(kubuntu-nodrive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
